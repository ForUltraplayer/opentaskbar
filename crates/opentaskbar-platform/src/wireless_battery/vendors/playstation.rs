use crate::wireless_battery::vendors::*;

pub const SONY_VID: u16 = 0x054C;
pub const DS4_V1_PID: u16 = 0x05C4;
pub const DS4_ALT_PID: u16 = 0x05C5;
pub const DS4_V2_PID: u16 = 0x09CC;
pub const DS4_DONGLE_PID: u16 = 0x0BA0;
pub const DUALSENSE_PID: u16 = 0x0CE6;
pub const DUALSENSE_EDGE_PID: u16 = 0x0DF2;

pub fn is_dualshock4_pid(pid: u16) -> bool {
    matches!(pid, DS4_V1_PID | DS4_ALT_PID | DS4_V2_PID | DS4_DONGLE_PID)
}

pub fn is_dualsense_pid(pid: u16) -> bool {
    matches!(pid, DUALSENSE_PID | DUALSENSE_EDGE_PID)
}

pub fn is_playstation_pid(vid: u16, pid: u16) -> bool {
    vid == SONY_VID && (is_dualsense_pid(pid) || is_dualshock4_pid(pid))
}

pub fn playstation_default_name(pid: u16) -> &'static str {
    match pid {
        DUALSENSE_PID => "DualSense Wireless Controller",
        DUALSENSE_EDGE_PID => "DualSense Edge Wireless Controller",
        DS4_V1_PID | DS4_ALT_PID | DS4_V2_PID => "DUALSHOCK 4 Wireless Controller",
        DS4_DONGLE_PID => "DUALSHOCK 4 USB Wireless Adapter",
        _ => "PlayStation Wireless Controller",
    }
}

/// Detects a Bluetooth HID device interface path (`\\?\hid#{00001124-...}` / BLE `{00001812-...}`
/// / `BTHENUM` / `BTHLE`) in addition to PnP instance IDs.
pub fn is_bluetooth_hid_path(path: &str) -> bool {
    if is_bluetooth_instance(path) {
        return true;
    }
    let upper = path.to_ascii_uppercase();
    [
        "{00001124-",
        "{00001812-",
        "BTHENUM",
        "BTHLE",
        "HID#BTH",
        "BLUETOOTH",
    ]
    .iter()
    .any(|needle| upper.contains(needle))
}

/// PlayStation Bluetooth transport check: extended BT reports are >64 bytes (78B), and
/// Windows Bluetooth HID paths carry the BT HID service GUID or Bluetooth enumerator.
pub fn is_playstation_bluetooth(device: &HidDevice) -> bool {
    device.vid == SONY_VID && (device.input_len > 64 || is_bluetooth_hid_path(&device.path))
}

/// USB-only MAC feature report specification for deduplicating USB + Bluetooth instances of
/// the same PlayStation controller. Never issued over Bluetooth.
pub fn playstation_usb_mac_feature_spec(pid: u16, feature_len: u16) -> Option<(u8, usize)> {
    match pid {
        DS4_V1_PID | DS4_ALT_PID | DS4_V2_PID => {
            Some((0x12, usize::from(feature_len).clamp(16, 64)))
        }
        DUALSENSE_PID | DUALSENSE_EDGE_PID => Some((0x09, usize::from(feature_len).clamp(20, 128))),
        _ => None,
    }
}

/// Extracts the 6-byte controller Bluetooth MAC from a USB DS4 (`0x12`) or DualSense (`0x09`)
/// feature report, where `report[1..=6]` carries the MAC in reversed byte order (`report[6..=1]`).
pub fn parse_playstation_mac_feature(report_id: u8, report: &[u8]) -> Option<u64> {
    if report.len() < 7 || report[0] != report_id {
        return None;
    }
    let mac = (u64::from(report[6]) << 40)
        | (u64::from(report[5]) << 32)
        | (u64::from(report[4]) << 24)
        | (u64::from(report[3]) << 16)
        | (u64::from(report[2]) << 8)
        | u64::from(report[1]);
    (mac != 0 && mac != 0xFFFF_FFFF_FFFF).then_some(mac)
}

/// Extracts a 48-bit Bluetooth MAC from a Bluetooth HID device's serial string or path.
pub fn playstation_bt_mac_from_device(device: &HidDevice) -> Option<u64> {
    if let Some(mac) = parse_bt_address_str(&device.serial) {
        return (mac != 0xFFFF_FFFF_FFFF).then_some(mac);
    }
    let clean: String = device
        .serial
        .chars()
        .filter(char::is_ascii_hexdigit)
        .collect();
    if clean.len() == 12
        && let Ok(mac) = u64::from_str_radix(&clean, 16)
        && mac != 0
        && mac != 0xFFFF_FFFF_FFFF
    {
        return Some(mac);
    }
    if let Some(mac) = bt_address_from_instance(&device.path)
        && mac != 0xFFFF_FFFF_FFFF
    {
        return Some(mac);
    }
    // Check `#`-delimited HID interface path segments (e.g. `_<MAC12>` after a service GUID).
    let upper = device.path.to_ascii_uppercase();
    for segment in upper.split('#') {
        let after_guid = segment.rsplit_once('}').map_or(segment, |(_, rest)| rest);
        for token in after_guid.rsplit(['_', '&']) {
            if token.len() == 12
                && token.bytes().all(|b| b.is_ascii_hexdigit())
                && let Ok(mac) = u64::from_str_radix(token, 16)
                && mac != 0
                && mac != 0xFFFF_FFFF_FFFF
            {
                return Some(mac);
            }
        }
    }
    None
}

/// DualSense status byte: low nibble = capacity step (`0..=10`), high nibble = state
/// (`0` discharging, `1` charging, `2` full -> `100%` charging; `0xA`/`0xB`/`0xF` errors).
/// Framing is transport-specific: USB report `0x01` is 64 bytes (status at 53),
/// Bluetooth extended report `0x31` is 78 bytes (status at 54).
pub fn parse_dualsense(report: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    let offset = match report.first() {
        Some(0x01) if report.len() == 64 => 53,
        Some(0x31) if report.len() == 78 => 54,
        _ => return None,
    };
    if is_zero_padded(report) {
        return None;
    }
    let raw = report[offset];
    let step = u32::from(raw & 0x0F);
    let (level, charging) = match (raw >> 4) & 0x0F {
        0x0 if step <= 10 => ((step * 10 + 5).min(100), false),
        0x1 if step <= 10 => ((step * 10 + 5).min(100), true),
        0x2 => (100, true),
        _ => return None,
    };
    let mut r = BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "DualSense"
        } else {
            name
        },
        level,
        charging,
        BatterySource::GamepadHid,
    );
    r.device_kind = WirelessDeviceKind::Gamepad;
    Some(r)
}

/// DualShock 4 status byte: low nibble = capacity, bit 4 = cable.
/// - USB `0x01` (64B, byte 30):
///   - `0x0BA0` USB Wireless Adapter: `report[30] == 0` or `(report[31] & 4) != 0` means no
///     controller is paired -> `None`.
///   - Direct USB (`0x05C4`/`0x05C5`/`0x09CC`): requires cable bit `0x10` set to reject
///     spoofed third-party dongles that leave byte 30 at 0.
/// - Bluetooth `0x11` (78B, byte 32): cable may be 0 (battery) or 1 (charging/full).
/// - On cable: `0..=9` charging midpoint, `10` charging 100%, `11` (`0x1B`) full -> `100%`
///   charging; `12..=15` error -> `None`.
/// - On battery: `0..=9` midpoint, `10` = `100%`; `11..=15` invalid -> `None`.
pub fn parse_dualshock4_for_pid(
    pid: u16,
    report: &[u8],
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    let (offset, is_usb) = match report.first() {
        Some(0x01) if report.len() == 64 => (30, true),
        Some(0x11) if report.len() == 78 => (32, false),
        _ => return None,
    };
    if is_zero_padded(report) {
        return None;
    }
    let raw = report[offset];
    let cable = raw & 0x10 != 0;
    if is_usb {
        if pid == DS4_DONGLE_PID {
            if raw == 0 || (report[31] & 0x04) != 0 {
                return None;
            }
        } else if !cable {
            return None;
        }
    }
    let step = u32::from(raw & 0x0F);
    let (level, charging) = if cable {
        match step {
            0..=9 => (step * 10 + 5, true),
            10 | 11 => (100, true),
            _ => return None,
        }
    } else {
        match step {
            0..=9 => (step * 10 + 5, false),
            10 => (100, false),
            _ => return None,
        }
    };
    let mut r = BatteryReading::new(
        id,
        if name.trim().is_empty() {
            "DualShock 4"
        } else {
            name
        },
        level,
        charging,
        BatterySource::GamepadHid,
    );
    r.device_kind = WirelessDeviceKind::Gamepad;
    Some(r)
}

pub fn parse_dualshock4(report: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    parse_dualshock4_for_pid(DS4_V2_PID, report, id, name)
}

/// Abstract HID I/O surface for gamepad probes so unit tests can prove that Bluetooth
/// PlayStation (and Nintendo) probes never issue any feature read or output write.
pub(crate) trait GamepadHidIo {
    fn read_report(&self, destination: &mut [u8], timeout_ms: u32) -> Option<usize>;
    fn get_feature(&self, buffer: &mut [u8]) -> bool;
    #[allow(dead_code)]
    fn set_feature(&self, buffer: &[u8]) -> bool;
    #[allow(dead_code)]
    fn write_report(&self, report: &[u8], timeout_ms: u32) -> bool;
    #[allow(dead_code)]
    fn set_output_report(&self, buffer: &[u8]) -> bool;
}

impl GamepadHidIo for HidSession {
    fn read_report(&self, destination: &mut [u8], timeout_ms: u32) -> Option<usize> {
        HidSession::read_report(self, destination, timeout_ms)
    }

    fn get_feature(&self, buffer: &mut [u8]) -> bool {
        HidSession::get_feature(self, buffer)
    }

    fn set_feature(&self, buffer: &[u8]) -> bool {
        HidSession::set_feature(self, buffer)
    }

    fn write_report(&self, report: &[u8], timeout_ms: u32) -> bool {
        HidSession::write_report(self, report, timeout_ms)
    }

    fn set_output_report(&self, buffer: &[u8]) -> bool {
        HidSession::set_output_report(self, buffer)
    }
}

pub(crate) struct PlayStationProbeSample {
    pub reading: WirelessReading,
    pub mac: Option<u64>,
    pub is_usb: bool,
}

/// Probes one PlayStation HID collection strictly without changing controller mode.
///
/// Over Bluetooth, only passive input reports are read — NEVER `GetFeature`, `SetFeature`,
/// or output writes, because reading calibration feature reports (`0x02`/`0x05`) permanently
/// switches DS4/DualSense out of simple mode until power-off and breaks DirectInput games.
/// Over USB (where the controller is always in full `0x01` mode), `GetFeature(0x12)` (DS4)
/// or `GetFeature(0x09)` (DualSense) may be read when not in `listen_only` mode solely to
/// obtain the controller's Bluetooth MAC for USB+BT deduplication.
pub(crate) fn probe_playstation_device<IO: GamepadHidIo>(
    device: &HidDevice,
    io: &IO,
    listen_only: bool,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<PlayStationProbeSample> {
    if !is_playstation_pid(device.vid, device.pid) || device.input_len < 16 {
        return None;
    }
    let is_bt = is_playstation_bluetooth(device);
    let in_len = device.input_len as usize;
    let name = if device.product.trim().is_empty() {
        playstation_default_name(device.pid).to_owned()
    } else {
        device.product.trim().to_owned()
    };
    let placeholder_id = device.id("gamepad");

    // Passive input read only. On Bluetooth, bail early once simple-mode 0x01 reports are
    // observed so a controller in simple mode does not stall the poll budget.
    let device_deadline = Instant::now() + Duration::from_millis(if is_bt { 250 } else { 200 });
    let mut buffer = vec![0u8; in_len];
    let mut parsed = None;
    let mut bt_simple_seen = 0u8;
    for _ in 0..4 {
        if budget.expired(cancel) || Instant::now() >= device_deadline {
            break;
        }
        let remaining_budget = budget
            .deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(250) as u32;
        let remaining_dev = device_deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(120) as u32;
        let slice_ms = remaining_budget.min(remaining_dev);
        if slice_ms == 0 {
            break;
        }
        let Some(bytes) = io.read_report(&mut buffer, slice_ms) else {
            break;
        };
        if bytes == 0 {
            continue;
        }
        let frame = &buffer[..bytes];
        if let Some(reading) = parse_gamepad(device.vid, device.pid, frame, &placeholder_id, &name)
        {
            parsed = Some(reading);
            break;
        }
        if is_bt && frame[0] == 0x01 {
            bt_simple_seen = bt_simple_seen.saturating_add(1);
            if bt_simple_seen >= 2 {
                break;
            }
        }
    }

    let parsed = parsed?;

    // Resolve MAC for USB+BT deduplication without ever touching Bluetooth feature reports.
    let mac = if is_bt {
        playstation_bt_mac_from_device(device)
    } else if !listen_only {
        playstation_usb_mac_feature_spec(device.pid, device.feature_len).and_then(
            |(report_id, feat_len)| {
                let mut buf = vec![0u8; feat_len];
                buf[0] = report_id;
                io.get_feature(&mut buf)
                    .then(|| parse_playstation_mac_feature(report_id, &buf))
                    .flatten()
            },
        )
    } else {
        None
    };

    let id = match mac {
        Some(addr) => format!("gamepad:{:04X}:{:04X}:{addr:012X}", device.vid, device.pid),
        None => placeholder_id,
    };

    Some(PlayStationProbeSample {
        reading: reading_with_meta(
            id,
            parsed.name,
            percent_01(parsed.level),
            parsed.connected,
            parsed.charging,
            BatterySource::GamepadHid,
            WirelessDeviceKind::Gamepad,
            None,
        ),
        mac,
        is_usb: !is_bt,
    })
}

/// Merges PlayStation readings by Bluetooth MAC so a controller connected over both USB and
/// Bluetooth produces one row, preferring the charging reading (and USB on tie).
pub(crate) fn merge_playstation_samples(
    samples: Vec<PlayStationProbeSample>,
) -> Vec<WirelessReading> {
    let mut out: Vec<WirelessReading> = Vec::with_capacity(samples.len());
    let mut by_mac: HashMap<u64, (usize, bool)> = HashMap::new();
    for sample in samples {
        if let Some(mac) = sample.mac {
            if let Some(&(idx, existing_usb)) = by_mac.get(&mac) {
                let existing = &out[idx];
                let replace = match (sample.reading.is_charging, existing.is_charging) {
                    (true, false) => true,
                    (false, true) => false,
                    _ => sample.is_usb && !existing_usb,
                };
                if replace {
                    out[idx] = sample.reading;
                    by_mac.insert(mac, (idx, sample.is_usb));
                }
                continue;
            }
            let idx = out.len();
            by_mac.insert(mac, (idx, sample.is_usb));
            out.push(sample.reading);
        } else {
            out.push(sample.reading);
        }
    }
    out
}

pub(crate) fn probe_playstation_hid<F, IO>(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    budget: &Budget,
    seen: &mut HashSet<String>,
    mut open_read_only: F,
) -> Vec<WirelessReading>
where
    F: FnMut(&HidDevice) -> Option<IO>,
    IO: GamepadHidIo,
{
    let mut samples = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_playstation_pid(device.vid, device.pid)
            || device.usage_page != 0x0001
            || !matches!(device.usage, 0x0004 | 0x0005)
            || device.input_len < 16
            || policy.is_vid_disabled(device.vid, &device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }
        let Some(io) = open_read_only(device) else {
            continue;
        };
        if let Some(sample) =
            probe_playstation_device(device, &io, policy.listen_only, budget, cancel)
        {
            seen.insert(device.id("hid"));
            samples.push(sample);
        }
    }
    merge_playstation_samples(samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    struct MockGamepadIo {
        input_frames: RefCell<VecDeque<Vec<u8>>>,
        feature_reply: Option<Vec<u8>>,
        read_calls: RefCell<usize>,
        get_feature_calls: RefCell<Vec<u8>>,
        set_feature_calls: RefCell<usize>,
        write_calls: RefCell<usize>,
        set_output_calls: RefCell<usize>,
    }

    impl MockGamepadIo {
        fn new(frames: Vec<Vec<u8>>, feature_reply: Option<Vec<u8>>) -> Self {
            Self {
                input_frames: RefCell::new(frames.into()),
                feature_reply,
                read_calls: RefCell::new(0),
                get_feature_calls: RefCell::new(Vec::new()),
                set_feature_calls: RefCell::new(0),
                write_calls: RefCell::new(0),
                set_output_calls: RefCell::new(0),
            }
        }
    }

    impl GamepadHidIo for MockGamepadIo {
        fn read_report(&self, destination: &mut [u8], _timeout_ms: u32) -> Option<usize> {
            *self.read_calls.borrow_mut() += 1;
            let frame = self.input_frames.borrow_mut().pop_front()?;
            let n = frame.len().min(destination.len());
            destination[..n].copy_from_slice(&frame[..n]);
            Some(n)
        }

        fn get_feature(&self, buffer: &mut [u8]) -> bool {
            self.get_feature_calls
                .borrow_mut()
                .push(buffer.first().copied().unwrap_or(0));
            let Some(reply) = &self.feature_reply else {
                return false;
            };
            let n = reply.len().min(buffer.len());
            buffer[..n].copy_from_slice(&reply[..n]);
            true
        }

        fn set_feature(&self, _buffer: &[u8]) -> bool {
            *self.set_feature_calls.borrow_mut() += 1;
            false
        }

        fn write_report(&self, _report: &[u8], _timeout_ms: u32) -> bool {
            *self.write_calls.borrow_mut() += 1;
            false
        }

        fn set_output_report(&self, _buffer: &[u8]) -> bool {
            *self.set_output_calls.borrow_mut() += 1;
            false
        }
    }

    fn make_hid(pid: u16, bt: bool, serial: &str) -> HidDevice {
        let path = if bt {
            format!(
                r"\\?\hid#{{00001124-0000-1000-8000-00805f9b34fb}}_vid&0002054c_pid&{pid:04x}#8&1&0&0000#{{4d1e55b2}}"
            )
        } else {
            format!(r"\\?\hid#vid_054c&pid_{pid:04x}&mi_03#7&1&0&0000#{{4d1e55b2}}")
        };
        HidDevice {
            path,
            vid: SONY_VID,
            pid,
            usage_page: 0x0001,
            usage: 0x0005,
            input_len: if bt { 78 } else { 64 },
            output_len: if bt { 78 } else { 64 },
            feature_len: 64,
            product: playstation_default_name(pid).to_owned(),
            serial: serial.to_owned(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn bluetooth_playstation_never_issues_feature_read_or_output_write() {
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(800);
        for pid in [
            DS4_V1_PID,
            DS4_ALT_PID,
            DS4_V2_PID,
            DUALSENSE_PID,
            DUALSENSE_EDGE_PID,
        ] {
            for listen_only in [false, true] {
                let device = make_hid(pid, true, "AA:BB:CC:DD:EE:FF");
                assert!(is_playstation_bluetooth(&device));

                // Case 1: simple-mode 0x01 reports over Bluetooth -> no level, zero feature/write calls.
                let mut simple = vec![0u8; 78];
                simple[0] = 0x01;
                simple[1..5].fill(0x80);
                let io_simple = MockGamepadIo::new(vec![simple.clone(), simple], None);
                let sample =
                    probe_playstation_device(&device, &io_simple, listen_only, &budget, &cancel);
                assert!(
                    sample.is_none(),
                    "simple mode BT 0x01 must not emit a reading"
                );
                assert!(
                    io_simple.get_feature_calls.borrow().is_empty(),
                    "BT PlayStation must NEVER call GetFeature (pid={pid:04X})"
                );
                assert_eq!(*io_simple.set_feature_calls.borrow(), 0);
                assert_eq!(*io_simple.write_calls.borrow(), 0);
                assert_eq!(*io_simple.set_output_calls.borrow(), 0);

                // Case 2: silent controller -> no level, zero feature/write calls.
                let io_silent = MockGamepadIo::new(vec![], None);
                assert!(
                    probe_playstation_device(&device, &io_silent, listen_only, &budget, &cancel)
                        .is_none()
                );
                assert!(io_silent.get_feature_calls.borrow().is_empty());
                assert_eq!(*io_silent.set_feature_calls.borrow(), 0);
                assert_eq!(*io_silent.write_calls.borrow(), 0);
                assert_eq!(*io_silent.set_output_calls.borrow(), 0);

                // Case 3: passive extended report already being sent -> parsed with zero feature/write calls.
                let mut ext = vec![0u8; 78];
                if is_dualsense_pid(pid) {
                    ext[0] = 0x31;
                    ext[54] = 0x2A; // Full -> 100%, charging=true
                } else {
                    ext[0] = 0x11;
                    ext[32] = 0x1B; // Cable full -> 100%, charging=true
                }
                let io_ext = MockGamepadIo::new(vec![ext], None);
                let sample =
                    probe_playstation_device(&device, &io_ext, listen_only, &budget, &cancel)
                        .expect("passive extended BT report must parse");
                assert_eq!(sample.reading.level_percent(), 100);
                assert!(sample.reading.is_charging);
                assert_eq!(sample.mac, Some(0xAABB_CCDD_EEFF));
                assert!(io_ext.get_feature_calls.borrow().is_empty());
                assert_eq!(*io_ext.set_feature_calls.borrow(), 0);
                assert_eq!(*io_ext.write_calls.borrow(), 0);
                assert_eq!(*io_ext.set_output_calls.borrow(), 0);
            }
        }
    }

    #[test]
    fn playstation_spec_vectors_and_edge_cases() {
        // DS4 USB cable full (0x1B) -> 100%, charging=true.
        let mut ds4_usb = vec![0u8; 64];
        ds4_usb[0] = 0x01;
        ds4_usb[1..5].fill(0x80);
        ds4_usb[30] = 0x1B;
        let full =
            parse_gamepad(SONY_VID, DS4_V2_PID, &ds4_usb, "id", "DS4").expect("DS4 USB full");
        assert_eq!(full.level, 100);
        assert!(full.charging);

        // DS4 alt PID 05C5 supported with same layout.
        ds4_usb[30] = 0x10; // cable, step 0 -> 5%, charging
        let alt =
            parse_gamepad(SONY_VID, DS4_ALT_PID, &ds4_usb, "id", "DS4").expect("DS4 05C5 USB");
        assert_eq!(alt.level, 5);
        assert!(alt.charging);

        // DS4 real USB without cable bit (spoofed dongle) -> rejected.
        ds4_usb[30] = 0x00;
        assert!(parse_gamepad(SONY_VID, DS4_V1_PID, &ds4_usb, "id", "DS4").is_none());
        ds4_usb[30] = 0x05;
        assert!(parse_gamepad(SONY_VID, DS4_V2_PID, &ds4_usb, "id", "DS4").is_none());
        assert!(parse_gamepad(SONY_VID, DS4_ALT_PID, &ds4_usb, "id", "DS4").is_none());

        // DS4 USB Wireless Adapter 0BA0: unpaired (r[30]==0 or r[31]&4!=0) -> omit.
        let mut dongle = vec![0u8; 64];
        dongle[0] = 0x01;
        dongle[1..5].fill(0x80);
        dongle[30] = 0x00;
        assert!(parse_gamepad(SONY_VID, DS4_DONGLE_PID, &dongle, "id", "DS4 Adapter").is_none());
        dongle[30] = 0x05;
        dongle[31] = 0x04;
        assert!(parse_gamepad(SONY_VID, DS4_DONGLE_PID, &dongle, "id", "DS4 Adapter").is_none());
        dongle[31] = 0x00;
        let paired = parse_gamepad(SONY_VID, DS4_DONGLE_PID, &dongle, "id", "DS4 Adapter")
            .expect("0BA0 paired battery");
        assert_eq!(paired.level, 55);
        assert!(!paired.charging);
        dongle[30] = 0x0A; // boundary 100% battery
        let full_batt = parse_gamepad(SONY_VID, DS4_DONGLE_PID, &dongle, "id", "DS4 Adapter")
            .expect("0BA0 100%");
        assert_eq!(full_batt.level, 100);
        assert!(!full_batt.charging);
        dongle[30] = 0x0B; // invalid battery nibble > 10
        assert!(parse_gamepad(SONY_VID, DS4_DONGLE_PID, &dongle, "id", "DS4 Adapter").is_none());

        // DS4 error states on cable (12..=15) and short/wrong frames.
        ds4_usb[30] = 0x1C;
        assert!(parse_gamepad(SONY_VID, DS4_V2_PID, &ds4_usb, "id", "DS4").is_none());
        assert!(parse_gamepad(SONY_VID, DS4_V2_PID, &ds4_usb[..32], "id", "DS4").is_none());
        let mut wrong_id = ds4_usb.clone();
        wrong_id[0] = 0x02;
        wrong_id[30] = 0x15;
        assert!(parse_gamepad(SONY_VID, DS4_V2_PID, &wrong_id, "id", "DS4").is_none());

        // DualSense BT 0x31 full state (0x2A -> state 2) -> 100%, charging=true.
        let mut ds_bt = vec![0u8; 78];
        ds_bt[0] = 0x31;
        ds_bt[1] = 0x02;
        ds_bt[2..6].fill(0x80);
        ds_bt[54] = 0x2A;
        let ds_full = parse_gamepad(SONY_VID, DUALSENSE_PID, &ds_bt, "id", "DualSense")
            .expect("DualSense BT full");
        assert_eq!(ds_full.level, 100);
        assert!(ds_full.charging);

        // DualSense boundary levels and invalid nibbles / short frames.
        ds_bt[54] = 0x00; // step 0 discharging -> 5%
        let low = parse_gamepad(SONY_VID, DUALSENSE_PID, &ds_bt, "id", "DualSense").unwrap();
        assert_eq!(low.level, 5);
        assert!(!low.charging);
        let mut zero_bt = vec![0u8; 78];
        zero_bt[0] = 0x31;
        assert!(parse_gamepad(SONY_VID, DUALSENSE_PID, &zero_bt, "id", "DualSense").is_none());
        ds_bt[54] = 0x0A; // step 10 discharging -> 100%
        let top = parse_gamepad(SONY_VID, DUALSENSE_PID, &ds_bt, "id", "DualSense").unwrap();
        assert_eq!(top.level, 100);
        assert!(!top.charging);
        ds_bt[54] = 0x0B; // invalid step > 10 for discharging
        assert!(parse_gamepad(SONY_VID, DUALSENSE_PID, &ds_bt, "id", "DualSense").is_none());
        ds_bt[54] = 0x1B; // invalid step > 10 for charging
        assert!(parse_gamepad(SONY_VID, DUALSENSE_PID, &ds_bt, "id", "DualSense").is_none());
        ds_bt[54] = 0xF0; // error state
        assert!(parse_gamepad(SONY_VID, DUALSENSE_PID, &ds_bt, "id", "DualSense").is_none());
        assert!(parse_gamepad(SONY_VID, DUALSENSE_PID, &ds_bt[..55], "id", "DualSense").is_none());
    }

    #[test]
    fn playstation_usb_and_bluetooth_dedup_by_mac_prefers_charging() {
        // MAC AA:BB:CC:DD:EE:FF reversed in USB feature report [1..=6].
        let mut usb_mac_reply = vec![0u8; 20];
        usb_mac_reply[0] = 0x09;
        usb_mac_reply[1..7].copy_from_slice(&[0xFF, 0xEE, 0xDD, 0xCC, 0xBB, 0xAA]);
        assert_eq!(
            parse_playstation_mac_feature(0x09, &usb_mac_reply),
            Some(0xAABB_CCDD_EEFF)
        );
        // Wrong report ID / zero MAC / all-FF MAC / short buffer rejected.
        assert_eq!(parse_playstation_mac_feature(0x12, &usb_mac_reply), None);
        assert_eq!(parse_playstation_mac_feature(0x09, &[0x09, 1, 2, 3]), None);
        assert_eq!(
            parse_playstation_mac_feature(0x09, &[0x09, 0, 0, 0, 0, 0, 0]),
            None
        );
        assert_eq!(
            parse_playstation_mac_feature(0x09, &[0x09, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]),
            None
        );

        let bt_dev = make_hid(DUALSENSE_PID, true, "AA:BB:CC:DD:EE:FF");
        let usb_dev = make_hid(DUALSENSE_PID, false, "");
        let mut bt_frame = vec![0u8; 78];
        bt_frame[0] = 0x31;
        bt_frame[54] = 0x07; // 75% discharging
        let mut usb_frame = vec![0u8; 64];
        usb_frame[0] = 0x01;
        usb_frame[1..5].fill(0x80);
        usb_frame[53] = 0x18; // 85% charging

        let cancel = AtomicBool::new(false);
        let budget = Budget::new(800);
        let mut seen = HashSet::new();
        let policy = ProbePolicy::default();
        let merged = probe_playstation_hid(
            &[bt_dev.clone(), usb_dev.clone()],
            &cancel,
            &policy,
            &budget,
            &mut seen,
            |d| {
                if is_playstation_bluetooth(d) {
                    Some(MockGamepadIo::new(vec![bt_frame.clone()], None))
                } else {
                    Some(MockGamepadIo::new(
                        vec![usb_frame.clone()],
                        Some(usb_mac_reply.clone()),
                    ))
                }
            },
        );
        assert_eq!(merged.len(), 1, "USB + BT same MAC must deduplicate");
        assert_eq!(merged[0].id, "gamepad:054C:0CE6:AABBCCDDEEFF");
        assert_eq!(merged[0].level_percent(), 85);
        assert!(merged[0].is_charging);

        // Listen-only mode skips USB GetFeature(0x09) as well.
        let usb_io = MockGamepadIo::new(vec![usb_frame], Some(usb_mac_reply));
        let sample =
            probe_playstation_device(&usb_dev, &usb_io, true, &budget, &cancel).expect("USB read");
        assert!(usb_io.get_feature_calls.borrow().is_empty());
        assert_eq!(sample.mac, None);
    }
}
