use crate::telemetry::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BluetoothDeviceKind {
    Generic,
    Headphones,
    Mouse,
    Keyboard,
    Speaker,
    Watch,
    Phone,
    Gamepad,
}

impl BluetoothDeviceKind {
    /// Native Windows 11 `Segoe Fluent Icons` glyph matching each Bluetooth device category.
    pub const fn fluent_glyph(self) -> &'static str {
        match self {
            Self::Headphones => "\u{E7F6}",
            Self::Mouse => "\u{E962}",
            Self::Keyboard => "\u{E765}",
            Self::Speaker => "\u{E7F5}",
            Self::Watch => "\u{E916}",
            Self::Phone => "\u{E8EA}",
            Self::Gamepad => "\u{E7FC}",
            Self::Generic => "\u{E702}",
        }
    }

    /// UTF-16 code point matching [`Self::fluent_glyph`] for `FlyoutBlock::GlyphActionRow`.
    pub const fn fluent_glyph_u16(self) -> u16 {
        match self {
            Self::Headphones => 0xE7F6,
            Self::Mouse => 0xE962,
            Self::Keyboard => 0xE765,
            Self::Speaker => 0xE7F5,
            Self::Watch => 0xE916,
            Self::Phone => 0xE8EA,
            Self::Gamepad => 0xE7FC,
            Self::Generic => 0xE702,
        }
    }
}

/// Parses one kind-override value (`"mouse"`, `"headset"`, `"headphones"`, etc.).
/// `"auto"` or unknown values return `None` (meaning use automatic classification).
pub fn parse_bluetooth_kind_token(raw: &str) -> Option<BluetoothDeviceKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mouse" | "fare" => Some(BluetoothDeviceKind::Mouse),
        "headset" | "headphones" | "headphone" | "audio" | "kulaklık" | "kulaklik" => {
            Some(BluetoothDeviceKind::Headphones)
        }
        "keyboard" | "klavye" => Some(BluetoothDeviceKind::Keyboard),
        "gamepad" | "controller" => Some(BluetoothDeviceKind::Gamepad),
        "speaker" => Some(BluetoothDeviceKind::Speaker),
        "watch" => Some(BluetoothDeviceKind::Watch),
        "phone" => Some(BluetoothDeviceKind::Phone),
        _ => None,
    }
}

/// Cycles a device's kind override: `Auto (None) -> Mouse -> Headset -> Auto (None)`.
pub const fn next_bluetooth_kind_override(
    current: Option<BluetoothDeviceKind>,
) -> Option<BluetoothDeviceKind> {
    match current {
        None => Some(BluetoothDeviceKind::Mouse),
        Some(BluetoothDeviceKind::Mouse) => Some(BluetoothDeviceKind::Headphones),
        Some(_) => None,
    }
}

/// Concise UI badge label for a device's kind override (`Auto` / `Mouse` / `Headset`).
pub fn bluetooth_kind_override_label(current: Option<BluetoothDeviceKind>) -> String {
    match current {
        None | Some(BluetoothDeviceKind::Generic) => loc::t(loc::Key::Automatic),
        Some(BluetoothDeviceKind::Mouse) => loc::t(loc::Key::LauncherMouse),
        Some(BluetoothDeviceKind::Headphones) => loc::t(loc::Key::WidgetDeviceHeadset),
        Some(BluetoothDeviceKind::Keyboard) => loc::t(loc::Key::DynamicIslandShortKeyboard),
        Some(BluetoothDeviceKind::Gamepad) => loc::t(loc::Key::WidgetDeviceGamepad),
        Some(BluetoothDeviceKind::Speaker) => loc::t(loc::Key::WidgetDeviceSpeaker),
        Some(BluetoothDeviceKind::Watch) => loc::t(loc::Key::WidgetDeviceWatch),
        Some(BluetoothDeviceKind::Phone) => loc::t(loc::Key::WidgetDevicePhone),
    }
    .to_owned()
}

/// Localized display label for a resolved Bluetooth device kind.
pub fn bluetooth_kind_label(kind: BluetoothDeviceKind) -> String {
    match kind {
        BluetoothDeviceKind::Generic => loc::t(loc::Key::WidgetDetailDevice).to_owned(),
        other => bluetooth_kind_override_label(Some(other)),
    }
}

/// Parses `settings.extra["WirelessBatteryKindOverrides"]` in either JSON object form
/// (`{ "<id_or_name>": "mouse" | "headset" }`) or semicolon-separated string form
/// (`"name=mouse;name2=headset"`). Keys are normalized to lowercase for matching.
pub fn parse_bluetooth_kind_overrides(
    value: Option<&serde_json::Value>,
) -> HashMap<String, BluetoothDeviceKind> {
    let mut out = HashMap::new();
    let Some(value) = value else {
        return out;
    };
    if let Some(map) = value.as_object() {
        for (k, v) in map {
            let key = k.trim();
            if key.is_empty() {
                continue;
            }
            if let Some(token) = v.as_str()
                && let Some(kind) = parse_bluetooth_kind_token(token)
            {
                out.insert(key.to_ascii_lowercase(), kind);
            }
        }
    } else if let Some(raw) = value.as_str() {
        for entry in raw.split([';', ',', '\n']) {
            let Some((k, v)) = entry.split_once('=') else {
                continue;
            };
            let key = k.trim();
            if key.is_empty() {
                continue;
            }
            if let Some(kind) = parse_bluetooth_kind_token(v) {
                out.insert(key.to_ascii_lowercase(), kind);
            }
        }
    }
    out
}

/// Looks up an explicit user kind override for `device` (by stable `id`, canonical BT MAC id,
/// or fallback `name`).
pub fn lookup_bluetooth_kind_override<S: std::hash::BuildHasher>(
    device: &BluetoothBatteryDevice,
    overrides: &HashMap<String, BluetoothDeviceKind, S>,
) -> Option<BluetoothDeviceKind> {
    if overrides.is_empty() {
        return None;
    }
    let id_key = device.id.trim().to_ascii_lowercase();
    if let Some(&kind) = overrides.get(&id_key) {
        return Some(kind);
    }
    if let Some(canon) = canonical_bt_id(&device.id)
        && let Some(&kind) = overrides.get(&canon.to_ascii_lowercase())
    {
        return Some(kind);
    }
    let name_key = device.name.trim().to_ascii_lowercase();
    overrides.get(&name_key).copied()
}

/// Resolves the effective [`BluetoothDeviceKind`] for `device`, honoring any manual override
/// in `WirelessBatteryKindOverrides` before falling back to automatic classification.
pub fn resolve_bluetooth_device_kind<S: std::hash::BuildHasher>(
    device: &BluetoothBatteryDevice,
    overrides: &HashMap<String, BluetoothDeviceKind, S>,
) -> BluetoothDeviceKind {
    lookup_bluetooth_kind_override(device, overrides).unwrap_or(device.kind)
}

pub fn classify_bluetooth_device(name: &str, instance_id: &str) -> BluetoothDeviceKind {
    let lower = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if has(&[
        "hands-free",
        "headset",
        "headphone",
        "earbud",
        "airpods",
        "buds",
        "stereo",
        "audio gateway",
        "kraken",
        "kulaklık",
        "kulaklik",
    ]) {
        return BluetoothDeviceKind::Headphones;
    }
    if has(&[
        "mouse",
        "trackball",
        "fare",
        // ASUS ROG gaming mice (Harpe, Pugio, Gladius, etc.)
        "harpe",
        "aim lab",
        "gladius",
        "pugio",
        "keris",
        "spatha",
        // Razer mice
        "viper",
        "deathadder",
        "basilisk",
        "naga",
        "mamba",
        // Logitech/G-series mice
        "superlight",
        "g pro",
        "g502",
        "g305",
        "g304",
        "mx master",
        "mx anywhere",
        // SteelSeries mice
        "rival",
        "sensei",
        "aerox",
        "steelseries prime",
        // Generic cues
        "gaming mouse",
        "optical mouse",
        "wireless mouse",
    ]) {
        return BluetoothDeviceKind::Mouse;
    }
    if has(&["keyboard", "keypad", "klavye"]) {
        return BluetoothDeviceKind::Keyboard;
    }
    if has(&[
        "gamepad",
        "controller",
        "joystick",
        "xbox",
        "dualsense",
        "dualshock",
    ]) {
        return BluetoothDeviceKind::Gamepad;
    }
    if has(&["speaker", "soundbar", "hoparlör", "hoparlor"]) {
        return BluetoothDeviceKind::Speaker;
    }
    if has(&["watch", "band"]) {
        return BluetoothDeviceKind::Watch;
    }
    if has(&["phone", "iphone", "galaxy", "pixel"]) {
        return BluetoothDeviceKind::Phone;
    }
    let id_lower = instance_id.to_ascii_lowercase();
    if ["0000111e", "0000110b", "0000110d"]
        .iter()
        .any(|u| id_lower.contains(u))
    {
        return BluetoothDeviceKind::Headphones;
    }
    BluetoothDeviceKind::Generic
}

/// One wireless battery row. Every field describing the *same* sample lives here, so the
/// level, spare battery, sample time, staleness and link state can never be torn apart by a
/// concurrent refresh (they are replaced together under the cache lock).
#[derive(Clone, Debug)]
pub struct BluetoothBatteryDevice {
    /// Stable physical identity (Bluetooth address / container / VID:PID:serial[:slot]).
    /// Selection, rename aliases and ignore actions bind to this, never to the name or the
    /// row index.
    pub id: String,
    pub name: String,
    pub percent: u32,
    pub kind: BluetoothDeviceKind,
    /// `WirelessDeviceReading.GetSourceLabel()` equivalent (HID++, BLE GATT, XInput, ...).
    pub source_label: String,
    pub charging: bool,
    /// Last-known value (device disconnected / not re-verified this poll).
    pub stale: bool,
    /// Verified live link at sample time.
    pub connected: bool,
    pub sampled_at: Option<Instant>,
    /// Spare / dock battery (Arctis Nova Pro, Arctis Pro) of the same sample.
    pub secondary_level: Option<u8>,
}

impl BluetoothBatteryDevice {
    pub fn new(id: String, name: String, percent: u32, kind: BluetoothDeviceKind) -> Self {
        Self {
            id,
            name,
            percent,
            kind,
            source_label: loc::t(loc::Key::Bluetooth).to_owned(),
            charging: false,
            stale: false,
            connected: true,
            sampled_at: Some(Instant::now()),
            secondary_level: None,
        }
    }

    /// `true` when the row is a verified live reading (low-battery alerts only fire for these).
    pub fn is_live(&self) -> bool {
        self.connected && !self.stale
    }

    /// `true` when the row carries a fresh spare/dock battery reading (even if the primary
    /// headset is switched off).
    pub fn has_live_spare(&self) -> bool {
        !self.stale && self.secondary_level.is_some()
    }

    /// Whether this row matches an `IgnoredWirelessDevices` entry (stable id first; plain
    /// names are still honoured for lists written by older builds).
    pub fn matches_ignore_entry(&self, entry: &str) -> bool {
        let entry = entry.trim();
        if entry.is_empty() {
            return false;
        }
        if entry.eq_ignore_ascii_case(&self.id) || entry.eq_ignore_ascii_case(&self.name) {
            return true;
        }
        // Match canonical `bt:<MAC12>` against legacy `bt-pnp:...` entries carrying the same MAC.
        if let Some(entry_bt) = canonical_bt_id(entry)
            && let Some(self_bt) = canonical_bt_id(&self.id)
        {
            return entry_bt.eq_ignore_ascii_case(&self_bt);
        }
        false
    }
}

/// Extracts canonical `bt:<MAC12_UPPER>` from either an existing `bt:<MAC12>` id or a PnP
/// instance id containing a 48-bit Bluetooth MAC (`DEV_<12 hex>` or `...&<12 hex>_...`).
pub fn canonical_bt_id(raw: &str) -> Option<String> {
    let upper = raw.trim().to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix("BT:") {
        let mac = rest.split('#').next().unwrap_or(rest);
        if mac.len() == 12 && mac.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!("bt:{mac}"));
        }
        return None;
    }
    let instance = upper.strip_prefix("BT-PNP:").unwrap_or(&upper);
    opentaskbar_platform::wireless_battery::bt_id_from_instance(instance)
}

#[derive(Clone, Default)]
pub struct BluetoothBatteryCache {
    pub devices: Vec<BluetoothBatteryDevice>,
    pub last_fetch: Option<Instant>,
    pub loading: bool,
    /// Generation of the refresh whose result `devices` holds. A late, older refresh (e.g. a
    /// slow PnP fallback) can never replace a newer snapshot.
    pub generation: u64,
    /// Hash of the summary-relevant device fields (`id`, `name`, `percent`, live flags).
    /// `sampled_at` is deliberately excluded so back-to-back refreshes with identical
    /// readings don't invalidate consumers that cache rendered rows by revision.
    pub revision: u64,
}

/// FNV-1a over the fields `wireless_battery_summary_pairs` renders. Equal readings across
/// refreshes hash equally, so the revision only moves on a real user-visible change.
pub(crate) fn bluetooth_summary_revision(devices: &[BluetoothBatteryDevice]) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x1000_0000_01b3;
    let mut hash = FNV_OFFSET;
    for dev in devices {
        for text in [&dev.id, &dev.name] {
            for byte in text.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(FNV_PRIME);
            }
            hash ^= FNV_PRIME;
        }
        for flag in [
            u64::from(dev.percent),
            u64::from(dev.stale),
            u64::from(dev.connected),
            u64::from(dev.charging),
            dev.secondary_level.map_or(0x100, u64::from),
        ] {
            hash ^= flag;
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    hash
}

/// Applies a refresh result tagged with `generation`. Returns `false` (and leaves the cache
/// untouched) when a newer generation has already been applied.
pub fn apply_bluetooth_snapshot(
    cache: &mut BluetoothBatteryCache,
    generation: u64,
    devices: Vec<BluetoothBatteryDevice>,
) -> bool {
    if generation < cache.generation {
        return false;
    }
    cache.devices = devices;
    cache.generation = generation;
    cache.revision = bluetooth_summary_revision(&cache.devices);
    cache.last_fetch = Some(Instant::now());
    true
}

/// Marks cached rows stale on a refresh error unless a newer generation has already been
/// applied. Returns `true` when the error applied to `cache`.
pub fn apply_bluetooth_error(cache: &mut BluetoothBatteryCache, generation: u64) -> bool {
    if generation < cache.generation {
        return false;
    }
    for device in &mut cache.devices {
        device.stale = true;
        device.connected = false;
        device.charging = false;
    }
    cache.revision = bluetooth_summary_revision(&cache.devices);
    true
}

/// Reads the Bluetooth setup class on the caller's worker thread through the
/// container-aware PnP path: a battery node whose own `DEVPKEY_Device_IsConnected` is
/// false still yields a reading when a sibling function in the same `ContainerId` (or
/// a WinRT `ConnectionStatus` cross-check) verifies the physical link, so dual-mode /
/// falsely-disconnected devices no longer drop out. Only verified-live rows are
/// returned (the Wireless Battery widget never lingers last-known values), and
/// readings with an unknown level are dropped (never `0%`). Enumeration failures
/// surface as an empty snapshot.
pub fn query_bluetooth_battery_pnp() -> std::io::Result<Vec<BluetoothBatteryDevice>> {
    let cancel = AtomicBool::new(false);
    Ok(
        opentaskbar_platform::wireless_battery::bluetooth_pnp_readings(&cancel)
            .into_iter()
            .filter_map(wireless_reading_to_battery_row)
            .filter(BluetoothBatteryDevice::is_live)
            .collect(),
    )
}

/// Maps a platform wireless device kind onto the Bluetooth picker glyph kind.
fn wireless_kind_to_bluetooth_kind(
    kind: opentaskbar_platform::wireless_battery::WirelessDeviceKind,
) -> BluetoothDeviceKind {
    use opentaskbar_platform::wireless_battery::WirelessDeviceKind;
    match kind {
        WirelessDeviceKind::Mouse => BluetoothDeviceKind::Mouse,
        WirelessDeviceKind::Keyboard => BluetoothDeviceKind::Keyboard,
        WirelessDeviceKind::Headphones => BluetoothDeviceKind::Headphones,
        WirelessDeviceKind::Gamepad => BluetoothDeviceKind::Gamepad,
        WirelessDeviceKind::Other => BluetoothDeviceKind::Generic,
    }
}

/// Converts one platform reading into a widget row. `None` when the level is unknown
/// unless a live base station reports a fresh spare battery while the primary headset is
/// off (`!is_connected && !stale && secondary_level.is_some()`).
fn wireless_reading_to_battery_row(
    reading: opentaskbar_platform::wireless_battery::WirelessReading,
) -> Option<BluetoothBatteryDevice> {
    let secondary_level = reading
        .secondary_level
        .map(|spare| (spare * 100.0).round().clamp(0.0, 100.0) as u8);
    let percent = match reading.level_percent_opt() {
        Some(level) => u32::from(level),
        None if !reading.is_connected && !reading.stale && secondary_level.is_some() => 0,
        None => return None,
    };
    Some(BluetoothBatteryDevice {
        id: reading.id,
        name: reading.name,
        percent,
        kind: wireless_kind_to_bluetooth_kind(reading.device_kind),
        source_label: reading.source.label().to_owned(),
        charging: reading.is_charging && reading.is_connected && !reading.stale,
        stale: reading.stale,
        connected: reading.is_connected && !reading.stale,
        sampled_at: Some(reading.sampled_at),
        secondary_level,
    })
}

/// Per-component merge key: canonical `bt:<MAC12>` (plus any `#<component>` suffix such as
/// `#2` / `#3` so multi-cell earbuds and charging cases stay separate), else the trimmed id.
fn bluetooth_merge_key(id: &str) -> String {
    let trimmed = id.trim();
    let (base, component) = match trimmed.split_once('#') {
        Some((base, suffix)) if !suffix.trim().is_empty() => {
            (base, Some(suffix.trim().to_ascii_lowercase()))
        }
        _ => (trimmed, None),
    };
    let base_key = canonical_bt_id(base)
        .map(|bt| bt.to_ascii_lowercase())
        .unwrap_or_else(|| base.to_ascii_lowercase());
    match component {
        Some(suffix) => format!("{base_key}#{suffix}"),
        None => base_key,
    }
}

/// Unified Bluetooth battery snapshot for the Quick Settings flyout worker. Runs on a
/// background worker only (WinRT + SetupAPI I/O, never the UI thread):
///
/// * `live_cache` — the rows the Wireless Battery widget already filled (`bt_battery`),
///   authoritative when present;
/// * the last aggregate poll snapshot (`cached_aggregate_outcome`, covering HID++,
///   Razer, SteelSeries, vendor HID and GATT) so a warm widget still answers instantly;
/// * a fresh container-aware PnP pass (`bluetooth_pnp_readings`);
/// * a bounded over-the-air BLE GATT read of Battery Service `0x180F` / Battery Level
///   `0x2A19` (`ble_gatt_readings`), so BLE devices show a battery even when the
///   Wireless Battery widget is off and every cache is cold. The stale registry
///   fallback is only consulted when WinRT itself is unavailable.
///
/// The result is deduplicated per physical device, preferring live readings over
/// stale ones (then lower measurement-priority ranks). Stale rows stay in the list for
/// glyph/kind matching, but consumers must not present them as a live battery.
#[must_use]
pub fn query_bluetooth_battery_unified(
    cancel: &AtomicBool,
    live_cache: &[BluetoothBatteryDevice],
) -> Vec<BluetoothBatteryDevice> {
    let aggregate = opentaskbar_platform::wireless_battery::cached_aggregate_outcome()
        .map(|outcome| outcome.readings)
        .unwrap_or_default();
    let pnp = opentaskbar_platform::wireless_battery::bluetooth_pnp_readings(cancel);
    // `ble_gatt_readings` takes a plain `&dyn Fn`, so the collected rows go through a
    // mutex instead of a mutable capture.
    let gatt_rows: Mutex<Vec<opentaskbar_platform::wireless_battery::WirelessReading>> =
        Mutex::new(Vec::new());
    if opentaskbar_platform::wireless_battery::ble_gatt_readings(cancel, &|reading| {
        if let Ok(mut rows) = gatt_rows.lock() {
            rows.push(reading);
        }
    })
    .is_none()
    {
        let fallback = opentaskbar_platform::wireless_battery::probe_ble_gatt(cancel, &|_| {});
        let mut rows = gatt_rows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rows.extend(fallback);
    }
    let gatt = gatt_rows
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    merge_bluetooth_battery_sources(live_cache, &aggregate, &pnp, &gatt)
}

/// Pure merge behind [`query_bluetooth_battery_unified`]: rows for the same physical
/// device collapse to one, live readings beat stale ones, then lower source-priority
/// ranks (over-the-air vendor protocols before stack-cached PnP) win; equal ranks keep
/// the earlier list (`live_cache` first, then aggregate, PnP, GATT).
#[must_use]
pub fn merge_bluetooth_battery_sources(
    live_cache: &[BluetoothBatteryDevice],
    aggregate: &[opentaskbar_platform::wireless_battery::WirelessReading],
    pnp: &[opentaskbar_platform::wireless_battery::WirelessReading],
    gatt: &[opentaskbar_platform::wireless_battery::WirelessReading],
) -> Vec<BluetoothBatteryDevice> {
    let row_live_rank = |row: &BluetoothBatteryDevice| -> u8 {
        if row.is_live() {
            0
        } else if row.has_live_spare() {
            1
        } else {
            2
        }
    };
    let mut merged: HashMap<String, (u8, u8, BluetoothBatteryDevice)> = HashMap::new();
    let mut consider = |live_rank: u8, source_rank: u8, mut row: BluetoothBatteryDevice| {
        let key = bluetooth_merge_key(&row.id);
        match merged.get_mut(&key) {
            Some((rank, priority, existing)) if (live_rank, source_rank) < (*rank, *priority) => {
                if row.kind == BluetoothDeviceKind::Generic
                    && existing.kind != BluetoothDeviceKind::Generic
                {
                    row.kind = existing.kind;
                }
                if row.secondary_level.is_none() && !existing.stale {
                    row.secondary_level = existing.secondary_level;
                }
                *rank = live_rank;
                *priority = source_rank;
                *existing = row;
            }
            Some((_, _, existing)) => {
                if existing.kind == BluetoothDeviceKind::Generic
                    && row.kind != BluetoothDeviceKind::Generic
                {
                    existing.kind = row.kind;
                }
                if existing.secondary_level.is_none() && !row.stale {
                    existing.secondary_level = row.secondary_level;
                }
            }
            None => {
                merged.insert(key, (live_rank, source_rank, row));
            }
        }
    };
    for row in live_cache {
        consider(row_live_rank(row), 0, row.clone());
    }
    for list in [aggregate, pnp, gatt] {
        for reading in list {
            let Some(row) = wireless_reading_to_battery_row(reading.clone()) else {
                continue;
            };
            consider(row_live_rank(&row), reading.source.priority(), row);
        }
    }
    let mut rows: Vec<BluetoothBatteryDevice> =
        merged.into_values().map(|(_, _, row)| row).collect();
    rows.sort_by_key(|row| (row.name.to_lowercase(), row.id.to_lowercase()));
    rows
}

// --- Storage ---

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_rows_keep_identity_flags_and_never_invent_zero() {
        use opentaskbar_platform::wireless_battery::{
            BatterySource, WirelessDeviceKind, WirelessReading,
        };

        let reading = |id: &str, name: &str, level: f32, connected: bool| WirelessReading {
            id: id.to_owned(),
            name: name.to_owned(),
            level_01: level,
            sampled_at: Instant::now(),
            is_connected: connected,
            is_charging: false,
            source: BatterySource::Bluetooth,
            stale: !connected,
            device_kind: WirelessDeviceKind::Headphones,
            secondary_level: None,
        };

        // Live container-aware reading: identity is preserved as-is (already keyed by
        // `bt:<MAC12>` / container by the platform reader), never renamed away.
        let live =
            wireless_reading_to_battery_row(reading("bt:AABBCCDDEEFF", "Buds Pro", 0.8, true))
                .expect("live reading converts");
        assert_eq!(live.id, "bt:AABBCCDDEEFF");
        assert_eq!(live.percent, 80);
        assert!(live.is_live());
        assert_eq!(live.kind, BluetoothDeviceKind::Headphones);

        // Registry-fallback row: stale, not connected — present for kind matching but
        // never presentable as a live battery.
        let stale = wireless_reading_to_battery_row(reading(
            "bt:112233445566",
            "Other interface",
            0.35,
            false,
        ))
        .expect("stale reading converts");
        assert_eq!(stale.percent, 35);
        assert!(!stale.is_live());

        // Unknown charge (-1 sentinel) yields no row: an unknown level must never be
        // presented as 0%.
        assert!(
            wireless_reading_to_battery_row(reading("bt:000000000001", "X", -1.0, true)).is_none()
        );
        assert_ne!(live.id, stale.id);
        assert!(live.matches_ignore_entry(&live.id.to_ascii_lowercase()));
        assert!(!stale.matches_ignore_entry(&live.id));
    }

    #[test]
    fn unified_merge_collapses_one_mac_and_prefers_live_over_stale() {
        use opentaskbar_platform::wireless_battery::{
            BatterySource, WirelessDeviceKind, WirelessReading,
        };

        let live = BluetoothBatteryDevice::new(
            "bt:AABBCCDDEEFF".to_owned(),
            "Buds Pro".to_owned(),
            80,
            BluetoothDeviceKind::Headphones,
        );
        let stale_cache = BluetoothBatteryDevice {
            id: "bt:112233445566".to_owned(),
            name: "Watch".to_owned(),
            percent: 40,
            kind: BluetoothDeviceKind::Watch,
            source_label: loc::t(loc::Key::Bluetooth).to_owned(),
            charging: false,
            stale: true,
            connected: false,
            sampled_at: Some(Instant::now()),
            secondary_level: None,
        };
        let gatt_reading = WirelessReading {
            id: "bt:AABBCCDDEEFF".to_owned(),
            name: "Buds Pro".to_owned(),
            level_01: 0.65,
            sampled_at: Instant::now(),
            is_connected: true,
            is_charging: false,
            source: BatterySource::BluetoothGatt,
            stale: false,
            device_kind: WirelessDeviceKind::Headphones,
            secondary_level: None,
        };
        let pnp_reading = WirelessReading {
            id: "bt:aabbccddeeff".to_owned(),
            name: "Buds Pro Hands-Free AG".to_owned(),
            level_01: 0.1,
            sampled_at: Instant::now(),
            is_connected: true,
            is_charging: false,
            source: BatterySource::Bluetooth,
            stale: false,
            device_kind: WirelessDeviceKind::Headphones,
            secondary_level: None,
        };
        let stale_pnp = WirelessReading {
            id: "bt:112233445566".to_owned(),
            name: "Watch".to_owned(),
            level_01: 0.4,
            sampled_at: Instant::now(),
            is_connected: false,
            is_charging: false,
            source: BatterySource::Bluetooth,
            stale: true,
            device_kind: WirelessDeviceKind::Other,
            secondary_level: None,
        };

        let merged = merge_bluetooth_battery_sources(
            &[live.clone(), stale_cache],
            &[],
            &[pnp_reading.clone(), stale_pnp],
            std::slice::from_ref(&gatt_reading),
        );

        // One row per physical device: the MAC survives from three sources.
        assert_eq!(merged.len(), 2);
        let buds = merged
            .iter()
            .find(|row| row.id == "bt:AABBCCDDEEFF")
            .expect("buds row present");
        // Equal live ranks keep the earlier source (the widget's own cache row).
        assert_eq!(buds.percent, 80);
        assert!(buds.is_live());
        // The stale cache row is preferred over the equally-stale PnP row, and a stale
        // row never turns live by merging.
        let watch = merged
            .iter()
            .find(|row| row.id == "bt:112233445566")
            .expect("watch row present");
        assert_eq!(watch.percent, 40);
        assert!(!watch.is_live());

        // With a cold cache the live over-the-air GATT reading beats the stale PnP row
        // for the same MAC.
        let cold = merge_bluetooth_battery_sources(
            &[],
            &[],
            &[WirelessReading {
                stale: true,
                is_connected: false,
                level_01: 0.1,
                id: "bt:AABBCCDDEEFF".to_owned(),
                ..gatt_reading.clone()
            }],
            &[gatt_reading],
        );
        assert_eq!(cold.len(), 1);
        assert_eq!(cold[0].percent, 65);
        assert!(cold[0].is_live());
    }

    #[test]
    fn parses_json_object_and_semicolon_string_overrides() {
        let json_val = serde_json::json!({
            "bt:AABBCCDDEEFF": "mouse",
            "My Audio": "headset",
            "Ignored": "auto"
        });
        let parsed = parse_bluetooth_kind_overrides(Some(&json_val));
        assert_eq!(
            parsed.get("bt:aabbccddeeff"),
            Some(&BluetoothDeviceKind::Mouse)
        );
        assert_eq!(
            parsed.get("my audio"),
            Some(&BluetoothDeviceKind::Headphones)
        );
        assert!(!parsed.contains_key("ignored"));

        let str_val = serde_json::json!("ROG Harpe=mouse;Arctis Nova=headset;BadEntry");
        let parsed_str = parse_bluetooth_kind_overrides(Some(&str_val));
        assert_eq!(
            parsed_str.get("rog harpe"),
            Some(&BluetoothDeviceKind::Mouse)
        );
        assert_eq!(
            parsed_str.get("arctis nova"),
            Some(&BluetoothDeviceKind::Headphones)
        );
        assert_eq!(parsed_str.len(), 2);
    }

    #[test]
    fn kind_override_resolution_and_cycle_order() {
        let dev = BluetoothBatteryDevice::new(
            "bt:AABBCCDDEEFF".to_owned(),
            "Mystery Device".to_owned(),
            64,
            BluetoothDeviceKind::Generic,
        );
        let overrides = parse_bluetooth_kind_overrides(Some(&serde_json::json!({
            "bt:aabbccddeeff": "headset"
        })));
        assert_eq!(
            resolve_bluetooth_device_kind(&dev, &overrides),
            BluetoothDeviceKind::Headphones
        );

        let name_overrides =
            parse_bluetooth_kind_overrides(Some(&serde_json::json!("Mystery Device=mouse")));
        assert_eq!(
            resolve_bluetooth_device_kind(&dev, &name_overrides),
            BluetoothDeviceKind::Mouse
        );

        // Cycle: Auto -> Mouse -> Headset -> Auto.
        assert_eq!(
            next_bluetooth_kind_override(None),
            Some(BluetoothDeviceKind::Mouse)
        );
        assert_eq!(
            next_bluetooth_kind_override(Some(BluetoothDeviceKind::Mouse)),
            Some(BluetoothDeviceKind::Headphones)
        );
        assert_eq!(
            next_bluetooth_kind_override(Some(BluetoothDeviceKind::Headphones)),
            None
        );
    }

    #[test]
    fn bluetooth_kind_label_never_exposes_debug_variant_names() {
        for kind in [
            BluetoothDeviceKind::Generic,
            BluetoothDeviceKind::Mouse,
            BluetoothDeviceKind::Keyboard,
            BluetoothDeviceKind::Headphones,
            BluetoothDeviceKind::Speaker,
            BluetoothDeviceKind::Gamepad,
            BluetoothDeviceKind::Watch,
            BluetoothDeviceKind::Phone,
        ] {
            let label = bluetooth_kind_label(kind);
            assert_ne!(label, "", "device kind {kind:?} must resolve a label");
            assert_ne!(label, "Generic");
            assert_ne!(label, "Headphones");
        }
        assert_eq!(
            bluetooth_kind_label(BluetoothDeviceKind::Generic),
            loc::t(loc::Key::WidgetDetailDevice)
        );
    }

    #[test]
    fn unified_merge_preserves_specific_device_kind_from_lower_priority_source() {
        use opentaskbar_platform::wireless_battery::{
            BatterySource, WirelessDeviceKind, WirelessReading,
        };

        let gatt_generic = WirelessReading {
            id: "bt:AABBCCDDEEFF".to_owned(),
            name: "Wireless Pointer".to_owned(),
            level_01: 0.72,
            sampled_at: Instant::now(),
            is_connected: true,
            is_charging: false,
            source: BatterySource::BluetoothGatt,
            stale: false,
            device_kind: WirelessDeviceKind::Other,
            secondary_level: None,
        };
        let pnp_mouse = WirelessReading {
            id: "bt:AABBCCDDEEFF".to_owned(),
            name: "Wireless Pointer".to_owned(),
            level_01: 0.70,
            sampled_at: Instant::now(),
            is_connected: true,
            is_charging: false,
            source: BatterySource::Bluetooth,
            stale: false,
            device_kind: WirelessDeviceKind::Mouse,
            secondary_level: None,
        };
        let merged = merge_bluetooth_battery_sources(&[], &[], &[pnp_mouse], &[gatt_generic]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].percent, 72);
        assert_eq!(merged[0].kind, BluetoothDeviceKind::Mouse);
    }

    #[test]
    fn unified_merge_keeps_three_part_earbuds_separate_and_exposes_offline_spare() {
        use opentaskbar_platform::wireless_battery::{
            BatterySource, WirelessDeviceKind, WirelessReading,
        };

        let mk = |id: &str, name: &str, level_01: f32, source: BatterySource| WirelessReading {
            id: id.to_owned(),
            name: name.to_owned(),
            level_01,
            sampled_at: Instant::now(),
            is_connected: true,
            is_charging: false,
            source,
            stale: false,
            device_kind: WirelessDeviceKind::Headphones,
            secondary_level: None,
        };

        let left = mk(
            "bt:AABBCCDDEEFF",
            "Buds Pro (Left)",
            0.85,
            BatterySource::BluetoothGatt,
        );
        let right = mk(
            "bt:AABBCCDDEEFF#2",
            "Buds Pro (Right)",
            0.80,
            BatterySource::BluetoothGatt,
        );
        let case = mk(
            "bt:AABBCCDDEEFF#3",
            "Buds Pro (Case)",
            0.60,
            BatterySource::BluetoothGatt,
        );
        // Duplicate lower-priority PnP reading for primary bud collapses onto Left only.
        let pnp_left = mk(
            "bt:aabbccddeeff",
            "Buds Pro",
            0.50,
            BatterySource::Bluetooth,
        );
        // Duplicate reading for Right bud collapses onto #2 only.
        let dup_right = mk(
            "bt:aabbccddeeff#2",
            "Buds Pro (Right)",
            0.70,
            BatterySource::Bluetooth,
        );

        let merged =
            merge_bluetooth_battery_sources(&[], &[], &[pnp_left, dup_right], &[left, right, case]);
        assert_eq!(merged.len(), 3, "left, right, and case must stay separate");
        let by_id: HashMap<&str, u32> = merged.iter().map(|r| (r.id.as_str(), r.percent)).collect();
        assert_eq!(by_id.get("bt:AABBCCDDEEFF"), Some(&85));
        assert_eq!(by_id.get("bt:AABBCCDDEEFF#2"), Some(&80));
        assert_eq!(by_id.get("bt:AABBCCDDEEFF#3"), Some(&60));

        // Switched-off Nova Pro headset with a live spare battery survives into the data model
        // and beats an older stale cache entry.
        let stale_nova = BluetoothBatteryDevice {
            id: "steelseries:1038:12E0:ABC".to_owned(),
            name: "Arctis Nova Pro Wireless".to_owned(),
            percent: 62,
            kind: BluetoothDeviceKind::Headphones,
            source_label: "SteelSeries".to_owned(),
            charging: false,
            stale: true,
            connected: false,
            sampled_at: Some(Instant::now()),
            secondary_level: Some(50),
        };
        let off_live_spare = WirelessReading {
            id: "steelseries:1038:12E0:ABC".to_owned(),
            name: "Arctis Nova Pro Wireless".to_owned(),
            level_01: -1.0,
            sampled_at: Instant::now(),
            is_connected: false,
            is_charging: false,
            source: BatterySource::SteelSeriesHid,
            stale: false,
            device_kind: WirelessDeviceKind::Headphones,
            secondary_level: Some(0.87),
        };
        let merged_spare =
            merge_bluetooth_battery_sources(&[stale_nova], &[off_live_spare], &[], &[]);
        assert_eq!(merged_spare.len(), 1);
        assert!(!merged_spare[0].connected);
        assert!(!merged_spare[0].stale);
        assert!(!merged_spare[0].is_live());
        assert!(merged_spare[0].has_live_spare());
        assert_eq!(merged_spare[0].secondary_level, Some(87));
    }
}
