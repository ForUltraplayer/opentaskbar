#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]
use crate::wireless_battery::vendors::*;

/// XInput kaba seviyesi -> 0.25 / 0.5 / 0.75 / 1.0 (uydurulmuş yüzde yok).
pub fn xinput_level_01(level: u8) -> Option<f32> {
    match level {
        0 => Some(0.05),
        1 => Some(0.20),
        2 => Some(0.60),
        3 => Some(1.00),
        _ => None,
    }
}

/// Maps a raw usage value onto `0..=100` across the descriptor's logical range using
/// widened (`i64`) arithmetic. Returns `-1` for an inverted range or an out-of-range value;
/// a value equal to `logical_min` is a genuine `0%`.
pub fn normalize_logical_to_percent(raw: i64, logical_min: i32, logical_max: i32) -> i32 {
    let (min, max) = (i64::from(logical_min), i64::from(logical_max));
    if max <= min || !(min..=max).contains(&raw) {
        return -1;
    }
    let span = max - min;
    (((raw - min) * 100 + span / 2) / span) as i32
}

/// `HidP_GetUsageValue` returns the raw report bits; a signed logical range needs the
/// field sign-extended from its `BitSize` before range checks.
pub fn signed_usage_value(raw: u32, cap: &BatteryValueCap) -> i64 {
    if cap.logical_min < 0 && (1..=32).contains(&cap.bit_size) {
        if cap.bit_size == 32 {
            i64::from(raw as i32)
        } else {
            let shift = 32 - u32::from(cap.bit_size);
            i64::from(((raw << shift) as i32) >> shift)
        }
    } else {
        i64::from(raw)
    }
}

/// Descriptor-driven value decode only: no positional byte guessing when extraction fails.
pub fn direct_byte_report(raw: u32, cap: &BatteryValueCap) -> Option<(i32, bool)> {
    let percent = normalize_logical_to_percent(
        signed_usage_value(raw, cap),
        cap.logical_min,
        cap.logical_max,
    );
    (percent >= 0).then_some((percent, false))
}

pub fn is_capacity_cap(cap: &BatteryValueCap) -> bool {
    (cap.usage_page == 0x0006 && cap.usage == 0x0020)
        || (cap.usage_page == 0x0085 && matches!(cap.usage, 0x0064 | 0x0065))
}

pub fn is_charging_cap(cap: &BatteryValueCap) -> bool {
    (cap.usage_page == 0x0085 && cap.usage == 0x0044)
        || (cap.usage_page == 0x0084 && cap.usage == 0x00D0)
}

// -- Logitech HID++ ---------------------------------------------------------

#[repr(C)]
#[derive(Default)]

pub struct XInputGamepad {
    pub(crate) buttons: u16,
    pub(crate) left_trigger: u8,
    pub(crate) right_trigger: u8,
    pub(crate) thumb_lx: i16,
    pub(crate) thumb_ly: i16,
    pub(crate) thumb_rx: i16,
    pub(crate) thumb_ry: i16,
}

#[repr(C)]
#[derive(Default)]
pub struct XInputState {
    pub(crate) packet_number: u32,
    pub(crate) gamepad: XInputGamepad,
}

#[repr(C)]
#[derive(Default)]
pub struct XInputBatteryInformation {
    pub(crate) battery_type: u8,
    pub(crate) battery_level: u8,
}

pub type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;
pub type XInputGetBatteryFn =
    unsafe extern "system" fn(u32, u8, *mut XInputBatteryInformation) -> u32;

pub fn get_proc(module: Handle, name: &str) -> Option<*const c_void> {
    let symbol = ascii_z(name);
    let address = unsafe { GetProcAddressWb(module, symbol.as_ptr()) };
    if address.is_null() {
        None
    } else {
        Some(address)
    }
}

pub fn probe_xinput(cancel: &AtomicBool) -> Vec<WirelessReading> {
    // LOAD_LIBRARY_SEARCH_SYSTEM32 (0x800): bare system DLL names only, so a
    // planted xinput*.dll beside the exe can never be picked up instead.
    let mut module =
        unsafe { LoadLibraryExW(wide("xinput1_4.dll").as_ptr(), std::ptr::null_mut(), 0x800) };
    if invalid(module) {
        module =
            unsafe { LoadLibraryExW(wide("xinput1_3.dll").as_ptr(), std::ptr::null_mut(), 0x800) };
    }
    if invalid(module) {
        return Vec::new();
    }
    let (Some(state_proc), Some(battery_proc)) = (
        get_proc(module, "XInputGetState"),
        get_proc(module, "XInputGetBatteryInformation"),
    ) else {
        unsafe { FreeLibrary(module) };
        return Vec::new();
    };
    let get_state: XInputGetStateFn = unsafe { std::mem::transmute_copy(&state_proc) };
    let get_battery: XInputGetBatteryFn = unsafe { std::mem::transmute_copy(&battery_proc) };
    let mut result = Vec::new();
    for slot in 0..4u32 {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut state = XInputState::default();
        if unsafe { get_state(slot, &mut state) } != 0 {
            continue;
        }
        let mut info = XInputBatteryInformation::default();
        if unsafe { get_battery(slot, 0, &mut info) } != 0 {
            continue;
        }
        // 0x02 = alkaline, 0x03 = NiMH; kablü (0x01) ve bilinmeyen (0xFF) atlanır.
        if !matches!(info.battery_type, 0x02 | 0x03) {
            continue;
        }
        let Some(level) = xinput_level_01(info.battery_level) else {
            continue;
        };
        result.push(reading(
            format!("xinput:slot:{slot}"),
            format!("Xbox Wireless Controller ({})", slot + 1),
            level,
            true,
            false,
            BatterySource::XInput,
        ));
    }
    unsafe { FreeLibrary(module) };
    result
}

// ---------------------------------------------------------------------------
// Sağlayıcı 2: standart HID pil capacity (yalnızca okuma)
// ---------------------------------------------------------------------------

pub struct RegKey(pub Handle);

impl RegKey {
    pub(crate) fn open(root: Handle, path: &str) -> Option<Self> {
        let mut key: Handle = 0;
        let status = unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &mut key) };
        if status == 0 && !invalid(key) {
            Some(Self(key))
        } else {
            None
        }
    }

    pub(crate) fn raw(&self) -> Handle {
        self.0
    }
}

impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

pub fn reg_query_raw(key: Handle, name: &str, buffer: &mut [u8]) -> Option<(u32, usize)> {
    let mut size = buffer.len() as u32;
    let mut kind = 0u32;
    // SAFETY: owned buffer outlives the call; name is NUL-terminated.
    let status = unsafe {
        RegQueryValueExW(
            key,
            wide(name).as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            buffer.as_mut_ptr(),
            &mut size,
        )
    };
    (status == 0).then_some((kind, (size as usize).min(buffer.len())))
}

pub fn reg_string(key: Handle, name: &str) -> Option<String> {
    let mut buffer = [0u8; 1024];
    let (kind, size) = reg_query_raw(key, name, &mut buffer)?;
    if kind != REG_SZ {
        return None;
    }
    let text = utf16_from_bytes(&buffer[..size]);
    (!text.is_empty()).then_some(text)
}

pub fn reg_subkeys(key: Handle) -> Vec<String> {
    let mut names = Vec::new();
    for index in 0..128u32 {
        let mut buffer = vec![0u16; 256];
        let mut size = buffer.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                buffer.as_mut_ptr(),
                &mut size,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != 0 {
            break;
        }
        let end = (size as usize).min(buffer.len());
        names.push(String::from_utf16_lossy(&buffer[..end]));
    }
    names
}

/// Last-known value from the Bluetooth registry cache. The value is a snapshot written by
/// the stack at some unknown earlier time, so it is always provenance `stale` and never
/// claims a live connection.
pub fn ble_registry_reading(key: Handle, id_hint: &str) -> Option<WirelessReading> {
    let percent = [
        "BatteryLevel",
        "BatteryPercent",
        "BatteryPercentage",
        "Percentage",
    ]
    .iter()
    .find_map(|name| reg_percent(key, name))?;
    let name = ["FriendlyName", "Name", "DisplayName"]
        .iter()
        .find_map(|name| reg_string(key, name))
        .unwrap_or_else(|| format!("BLE Device ({id_hint})"));
    if is_ignored_wired_device(&name) {
        return None;
    }
    // BTHPORT device sub-keys are the 12-hex-digit Bluetooth address.
    let id = u64::from_str_radix(id_hint.trim(), 16)
        .ok()
        .filter(|_| id_hint.trim().len() == 12)
        .map(bt_physical_id)
        .unwrap_or_else(|| format!("ble:{:08X}", fnv1a_u32(id_hint.as_bytes())));
    let mut item = reading(
        id,
        name,
        percent_01(percent),
        false,
        false,
        BatterySource::BluetoothGatt,
    );
    item.stale = true;
    Some(item)
}

/// Stable physical Bluetooth identity shared by the GATT and PnP providers.
pub fn bt_physical_id(address: u64) -> String {
    format!("bt:{:012X}", address & 0xFFFF_FFFF_FFFF)
}

/// Extracts canonical `bt:<MAC12_UPPER>` from a PnP Bluetooth instance id when a 48-bit
/// address is embedded (`DEV_<12 hex>` or `...&<12 hex>_...`).
pub fn bt_id_from_instance(instance: &str) -> Option<String> {
    bt_address_from_instance(instance).map(bt_physical_id)
}

/// Parses a 48-bit Bluetooth address formatted as 12 hex digits (`AABBCCDDEEFF`) or
/// colon/hyphen-separated octets (`AA:BB:CC:DD:EE:FF` / `AA-BB-CC-DD-EE-FF`).
pub fn parse_bt_address_str(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    if trimmed.len() == 12 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return u64::from_str_radix(trimmed, 16).ok().filter(|&a| a != 0);
    }
    if trimmed.len() == 17 {
        let sep = trimmed.as_bytes()[2];
        if matches!(sep, b':' | b'-') {
            let mut hex = String::with_capacity(12);
            for (idx, part) in trimmed.split(sep as char).enumerate() {
                if idx >= 6 || part.len() != 2 || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                hex.push_str(part);
            }
            if hex.len() == 12 {
                return u64::from_str_radix(&hex, 16).ok().filter(|&a| a != 0);
            }
        }
    }
    None
}

/// Extracts the 48-bit Bluetooth address embedded in a PnP instance id or AEP id
/// (`BTHLE\DEV_A0B1C2D3E4F5\...`, `BTHENUM\{...}_LOCALMFG&005D\7&..&0&A0B1C2D3E4F5_C00000000`,
/// `BTHLEDEVICE\{0000180F-...}_DEV_VID&0236A7_PID&A856_REV&0001_A0B1C2D3E4F5\8&...`,
/// `BluetoothLE#BluetoothLE001122334455-a0:b1:c2:d3:e4:f5`).
pub fn bt_address_from_instance(instance: &str) -> Option<u64> {
    let upper = instance.to_ascii_uppercase();
    let parse12 = |text: &str| -> Option<u64> {
        let hex = text.get(..12)?;
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        if text.len() > 12 && text.as_bytes()[12].is_ascii_hexdigit() {
            return None;
        }
        u64::from_str_radix(hex, 16).ok().filter(|&a| a != 0)
    };
    if let Some(at) = upper.find("DEV_")
        && let Some(address) = parse12(&upper[at + 4..])
    {
        return Some(address);
    }
    // Association Endpoint ids embed `<local>-<remote_mac>` after `#`.
    if (upper.starts_with("BLUETOOTH#") || upper.starts_with("BLUETOOTHLE#"))
        && let Some((_, after_dash)) = upper.rsplit_once('-')
        && let Some(address) = parse_bt_address_str(after_dash)
    {
        return Some(address);
    }
    let last = upper.rsplit('\\').next()?;
    let tail = last.rsplit('&').next()?;
    if let Some(address) = parse12(tail.split('_').next()?) {
        return Some(address);
    }
    // BLE service / HID child nodes carry the remote MAC as an underscore-delimited 12-hex
    // token in the middle segment, strictly after any service GUID brace `}`.
    if let Some(middle) = upper.split('\\').nth(1) {
        let after_guid = middle.rsplit_once('}').map_or(middle, |(_, rest)| rest);
        for token in after_guid.rsplit('_') {
            if token.len() == 12
                && let Some(address) = parse12(token)
            {
                return Some(address);
            }
        }
    }
    None
}

/// Extracts `(vid, pid)` from a PnP instance id when standard `VID_xxxx&PID_yyyy` or
/// BLE PnP `VID&02xxxx_PID&yyyy` tokens are present.
pub fn parse_vid_pid_from_instance(instance: &str) -> Option<(u16, u16)> {
    let upper = instance.to_ascii_uppercase();
    let parse_hex_tail4 = |after: &str| -> Option<u16> {
        let hex: String = after
            .chars()
            .take_while(|c| c.is_ascii_hexdigit())
            .collect();
        if hex.len() < 4 {
            return None;
        }
        u16::from_str_radix(&hex[hex.len() - 4..], 16)
            .ok()
            .filter(|&v| v != 0)
    };
    let vid = upper
        .find("VID_")
        .and_then(|i| parse_hex_tail4(&upper[i + 4..]))
        .or_else(|| {
            upper
                .find("VID&")
                .and_then(|i| parse_hex_tail4(&upper[i + 4..]))
        })?;
    let pid = upper
        .find("PID_")
        .and_then(|i| parse_hex_tail4(&upper[i + 4..]))
        .or_else(|| {
            upper
                .find("PID&")
                .and_then(|i| parse_hex_tail4(&upper[i + 4..]))
        })?;
    Some((vid, pid))
}

/// Bounded wait for a WinRT async operation without blocking indefinitely: polls `Status()`
/// and cancels the operation on timeout or provider cancellation. Must be used inside a
/// closure returning `windows::core::Result`.

#[derive(Clone, Debug)]
pub struct BatteryReading {
    pub id: String,
    pub name: String,
    pub level: i32,
    pub connected: bool,
    pub charging: bool,
    pub stale: bool,
    pub source: BatterySource,
    pub sampled_at: Instant,
    pub(crate) sampled_unix: Option<u64>,
    pub voltage_mv: Option<u32>,
    pub secondary_level: Option<i32>,
    pub level_override: Option<String>,
    pub device_kind: WirelessDeviceKind,
}

impl BatteryReading {
    pub fn new(id: &str, name: &str, level: u32, charging: bool, source: BatterySource) -> Self {
        let trimmed = name.trim();
        let device_kind =
            crate::wireless_vendors_ext::classify_wireless_device_kind(0, 0, trimmed, source, id);
        Self {
            id: id.to_owned(),
            name: trimmed.to_owned(),
            level: level.min(100) as i32,
            connected: true,
            charging,
            stale: false,
            source,
            sampled_at: Instant::now(),
            sampled_unix: None,
            voltage_mv: None,
            secondary_level: None,
            level_override: None,
            device_kind,
        }
    }

    /// Age of the sample. The persisted Unix sample time is authoritative (it survives
    /// reloads and the per-poll aggregator rebuild); the monotonic instant is the fallback.
    pub(crate) fn age_secs(&self, now: Instant, wall_now: u64) -> u64 {
        match self.sampled_unix {
            Some(sampled) => wall_now.saturating_sub(sampled),
            None => now.saturating_duration_since(self.sampled_at).as_secs(),
        }
    }

    /// `true` for a verified live, connected sample (not last-known provenance).
    pub(crate) fn is_live(&self) -> bool {
        self.connected && !self.stale
    }
}

/// HID interface descriptor (populated by the transport layer).
#[derive(Clone, Debug, Default)]
pub struct HidInterfaceDescriptor {
    pub vendor_id: u16,
    pub product_id: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub input_report_length: u16,
    pub output_report_length: u16,
    pub feature_report_length: u16,
    pub product_name: String,
    pub path: String,
}

// ---------------------------------------------------------------------------------------------
// 1. ASUS ROG (VID 0x0B05, usage pages 0xFF00/0xFF01, command 0x12/0x07, 64/65-byte reports)
// ---------------------------------------------------------------------------------------------

pub const OUTLIER_DROP_THRESHOLD: i32 = 25;
pub const OUTLIER_FLOOR: i32 = 25;
pub const MAX_CACHE_BYTES: usize = 65_536;
pub const WRAITH_VID: u16 = 0x2E3C;
pub const WRAITH_W75_PID: u16 = 0xC368;

pub fn is_ignored_wired(vendor: u16, product: u16, name: &str) -> bool {
    (vendor == WRAITH_VID && matches!(product, WRAITH_W75_PID | 0))
        || name.to_ascii_lowercase().contains("wraith w75")
}

/// Privacy-safe HID diagnostic summary: only numeric IDs, usages and report lengths.
pub fn privacy_diagnostic_summary(descriptors: &[HidInterfaceDescriptor]) -> String {
    let mut lines: Vec<String> = descriptors
        .iter()
        .filter(|d| !is_ignored_wired(d.vendor_id, d.product_id, ""))
        .map(|d| {
            format!(
                "VID:{:04X} PID:{:04X} UsagePage:0x{:04X} Usage:0x{:04X} In:{} Out:{} Feat:{}",
                d.vendor_id,
                d.product_id,
                d.usage_page,
                d.usage,
                d.input_report_length,
                d.output_report_length,
                d.feature_report_length
            )
        })
        .collect();
    lines.sort();
    lines.dedup();
    if lines.is_empty() {
        "HID Interfaces: 0".to_owned()
    } else {
        lines.join("\n")
    }
}

/// Dedup by physical identity ([`physical_key`]), never by display name: two identical-name
/// peripherals at different levels stay two rows.
pub fn deduplicate(readings: Vec<BatteryReading>) -> Vec<BatteryReading> {
    let mut by_key: HashMap<String, BatteryReading> = HashMap::new();
    for r in readings {
        let key = physical_key(&r.id);
        match by_key.get_mut(&key) {
            Some(existing) if ws_g_prefer(&r, existing) => {
                let mut preferred = r;
                merge_metadata(&mut preferred, existing);
                *existing = preferred;
            }
            Some(existing) => merge_metadata(existing, &r),
            None => {
                by_key.insert(key, r);
            }
        }
    }
    by_key.into_values().collect()
}

/// Ranking for two samples of the same physical battery: verified live connection first,
/// then a known level, then non-stale provenance, then measurement provenance
/// ([`BatterySource::priority`]) — so a live uncached GATT 42% beats a PnP 80%.
pub fn ws_g_prefer(candidate: &BatteryReading, existing: &BatteryReading) -> bool {
    if candidate.is_live() != existing.is_live() {
        return candidate.is_live();
    }
    if candidate.connected != existing.connected {
        return candidate.connected;
    }
    let c_valid = candidate.level >= 0 || candidate.level_override.is_some();
    let e_valid = existing.level >= 0 || existing.level_override.is_some();
    if c_valid != e_valid {
        return c_valid;
    }
    if candidate.stale != existing.stale {
        return !candidate.stale;
    }
    candidate.source.priority() < existing.source.priority()
}

pub fn merge_metadata(primary: &mut BatteryReading, secondary: &BatteryReading) {
    if primary.voltage_mv.is_none() {
        primary.voltage_mv = secondary.voltage_mv;
    }
    if primary.secondary_level.is_none() {
        primary.secondary_level = secondary.secondary_level;
    }
    if primary.device_kind == WirelessDeviceKind::Other
        && secondary.device_kind != WirelessDeviceKind::Other
    {
        primary.device_kind = secondary.device_kind;
    }
}

#[derive(Clone, Default)]
pub struct OutlierGuard {
    pub(crate) pending: HashMap<String, i32>,
}

/// The guard is process-wide: a fresh aggregator is built on every poll, but
/// the "one poll of doubt" state must survive between those polls or the
/// >=25-point drop protection is silently bypassed on every second sample.
pub static PERSISTENT_GUARD: OnceLock<Mutex<OutlierGuard>> = OnceLock::new();

/// Access to the live outlier guard (also used by tests to verify persistence).
pub fn persistent_guard() -> MutexGuard<'static, OutlierGuard> {
    PERSISTENT_GUARD
        .get_or_init(|| Mutex::new(OutlierGuard::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl OutlierGuard {
    /// Returns `(accepted_level, was_guarded)`. A single implausible >=25-point drop from a
    /// trusted >25% reading is held for one poll; two consecutive drops are accepted.
    pub fn check(&mut self, key: &str, prev: i32, fresh: i32) -> (i32, bool) {
        if prev > OUTLIER_FLOOR && prev - fresh >= OUTLIER_DROP_THRESHOLD {
            if self
                .pending
                .get(key)
                .is_some_and(|p| prev - *p >= OUTLIER_DROP_THRESHOLD)
            {
                self.pending.remove(key);
                (fresh, false)
            } else {
                self.pending.insert(key.to_owned(), fresh);
                (prev, true)
            }
        } else {
            self.pending.remove(key);
            (fresh, false)
        }
    }
}

/// Routes one raw HID report to the right vendor parser based on its descriptor.
pub fn probe_report(descriptor: &HidInterfaceDescriptor, report: &[u8]) -> Option<BatteryReading> {
    let id = format!(
        "hid:{:04X}:{:04X}",
        descriptor.vendor_id, descriptor.product_id
    );
    let name = descriptor.product_name.as_str();
    if is_asus_interface(descriptor) {
        return parse_asus_rog(report, &id, name);
    }
    if is_corsair_interface(descriptor) {
        if descriptor.usage_page == BRAGI_USAGE_PAGE {
            let level = parse_corsair_bragi_level(report)?;
            let charging = parse_corsair_bragi_charging(report).unwrap_or(false);
            let mut r = BatteryReading::new(&id, name, level, charging, BatterySource::CorsairHid);
            r.level = level as i32;
            return Some(r);
        }
        return parse_corsair_legacy(report, &id, name);
    }
    if let Some(family) = hyperx_family(descriptor.usage_page, descriptor.vendor_id) {
        return parse_hyperx(family, report, &id, name);
    }
    if is_compx_vendor(descriptor.vendor_id) {
        return parse_compx_nordic(report, &id, name).or_else(|| parse_compx17(report, &id, name));
    }
    if is_keyboard_24g(descriptor.vendor_id, descriptor.product_id) {
        return parse_keyboard_24g(report, descriptor.input_report_length as usize, &id, name);
    }
    if matches!(descriptor.vendor_id, 0x054C | 0x057E) {
        return parse_gamepad(
            descriptor.vendor_id,
            descriptor.product_id,
            report,
            &id,
            name,
        );
    }
    if descriptor.vendor_id == 0x1038 {
        return parse_steelseries_hid(report, &id, name);
    }
    None
}
