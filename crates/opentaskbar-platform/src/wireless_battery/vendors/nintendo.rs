use crate::wireless_battery::vendors::*;

pub const NINTENDO_VID: u16 = 0x057E;
pub const JOYCON_L_PID: u16 = 0x2006;
pub const JOYCON_R_PID: u16 = 0x2007;
pub const SWITCH_PRO_PID: u16 = 0x2009;

pub fn is_nintendo_pid(vid: u16, pid: u16) -> bool {
    vid == NINTENDO_VID && matches!(pid, JOYCON_L_PID | JOYCON_R_PID | SWITCH_PRO_PID)
}

pub fn nintendo_default_name(pid: u16) -> &'static str {
    match pid {
        JOYCON_L_PID => "Nintendo Joy-Con (L)",
        JOYCON_R_PID => "Nintendo Joy-Con (R)",
        SWITCH_PRO_PID => "Switch Pro Controller",
        _ => "Nintendo Controller",
    }
}

/// Nintendo Switch Pro and Joy-Con battery reads are Bluetooth-only; USB-attached
/// Switch controllers are skipped so no USB handshake or mode change is ever triggered.
pub fn is_nintendo_bluetooth(device: &HidDevice) -> bool {
    is_nintendo_pid(device.vid, device.pid) && is_bluetooth_hid_path(&device.path)
}

/// Parses passive Bluetooth input reports `0x21`, `0x30`, or `0x31` from Nintendo Switch
/// Pro and Joy-Con L/R controllers. Byte 2 bits 7..5 encode capacity (`0..=4` -> `0, 25,
/// 50, 75, 100%`; `5..=7` reserved and rejected) and bit 4 encodes charging.
pub fn parse_nintendo_report(
    pid: u16,
    report: &[u8],
    id: &str,
    name: &str,
) -> Option<BatteryReading> {
    if report.len() < 3 || !matches!(report[0], 0x21 | 0x30 | 0x31) || is_zero_padded(report) {
        return None;
    }
    let raw = report[2];
    let nibble = (raw & 0xE0) >> 5;
    if nibble > 4 {
        return None;
    }
    let level = u32::from(nibble) * 25;
    let charging = (raw & 0x10) != 0;
    let display = if name.trim().is_empty() {
        nintendo_default_name(pid)
    } else {
        name.trim()
    };
    let mut r = BatteryReading::new(id, display, level, charging, BatterySource::GamepadHid);
    r.device_kind = WirelessDeviceKind::Gamepad;
    Some(r)
}

/// Switch Pro passive report parser (accepts `0x21`, `0x30`, and `0x31` with `0/25/50/75/100%`
/// scaling).
pub fn parse_switch_pro(report: &[u8], id: &str, name: &str) -> Option<BatteryReading> {
    parse_nintendo_report(SWITCH_PRO_PID, report, id, name)
}

/// Probes one Bluetooth Nintendo controller using passive input reports only.
/// Never issues subcommand/rumble writes or feature reads.
pub(crate) fn probe_nintendo_device<IO: GamepadHidIo>(
    device: &HidDevice,
    io: &IO,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<WirelessReading> {
    if !is_nintendo_bluetooth(device) || device.input_len < 3 {
        return None;
    }
    let in_len = device.input_len as usize;
    let id = device.id("gamepad");
    let name = if device.product.trim().is_empty() {
        nintendo_default_name(device.pid).to_owned()
    } else {
        device.product.trim().to_owned()
    };

    let device_deadline = Instant::now() + Duration::from_millis(250);
    let mut buffer = vec![0u8; in_len];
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
        if let Some(parsed) = parse_nintendo_report(device.pid, &buffer[..bytes], &id, &name) {
            return Some(reading_with_meta(
                parsed.id,
                parsed.name,
                percent_01(parsed.level),
                parsed.connected,
                parsed.charging,
                BatterySource::GamepadHid,
                WirelessDeviceKind::Gamepad,
                None,
            ));
        }
    }
    None
}

pub(crate) fn probe_nintendo_hid<F, IO>(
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
    let mut out = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_nintendo_bluetooth(device)
            || device.usage_page != 0x0001
            || !matches!(device.usage, 0x0004 | 0x0005)
            || device.input_len < 3
            || policy.is_vid_disabled(device.vid, &device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }
        let Some(io) = open_read_only(device) else {
            continue;
        };
        if let Some(item) = probe_nintendo_device(device, &io, budget, cancel) {
            seen.insert(device.id("hid"));
            out.push(item);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    struct MockNintendoIo {
        frames: RefCell<VecDeque<Vec<u8>>>,
        get_feature_calls: RefCell<usize>,
        set_feature_calls: RefCell<usize>,
        write_calls: RefCell<usize>,
        set_output_calls: RefCell<usize>,
    }

    impl MockNintendoIo {
        fn new(frames: Vec<Vec<u8>>) -> Self {
            Self {
                frames: RefCell::new(frames.into()),
                get_feature_calls: RefCell::new(0),
                set_feature_calls: RefCell::new(0),
                write_calls: RefCell::new(0),
                set_output_calls: RefCell::new(0),
            }
        }
    }

    impl GamepadHidIo for MockNintendoIo {
        fn read_report(&self, destination: &mut [u8], _timeout_ms: u32) -> Option<usize> {
            let frame = self.frames.borrow_mut().pop_front()?;
            let n = frame.len().min(destination.len());
            destination[..n].copy_from_slice(&frame[..n]);
            Some(n)
        }

        fn get_feature(&self, _buffer: &mut [u8]) -> bool {
            *self.get_feature_calls.borrow_mut() += 1;
            false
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

    fn make_nintendo(pid: u16, bt: bool) -> HidDevice {
        let path = if bt {
            format!(
                r"\\?\hid#{{00001124-0000-1000-8000-00805f9b34fb}}_vid&0002057e_pid&{pid:04x}#8&1&0&0000#{{4d1e55b2}}"
            )
        } else {
            format!(r"\\?\hid#vid_057e&pid_{pid:04x}#7&1&0&0000#{{4d1e55b2}}")
        };
        HidDevice {
            path,
            vid: NINTENDO_VID,
            pid,
            usage_page: 0x0001,
            usage: 0x0005,
            input_len: 49,
            output_len: 49,
            feature_len: 0,
            product: nintendo_default_name(pid).to_owned(),
            serial: "112233445566".to_owned(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn nintendo_spec_vectors_and_boundary_levels() {
        // Spec example: 30 00 50 -> level_nibble=2, charging=true -> 50% charging.
        let r = parse_gamepad(NINTENDO_VID, SWITCH_PRO_PID, &[0x30, 0x00, 0x50], "id", "")
            .expect("30 00 50");
        assert_eq!(r.level, 50);
        assert!(r.charging);
        assert_eq!(r.name, "Switch Pro Controller");

        // Spec example: 21 00 80 -> level_nibble=4, charging=false -> 100%.
        let r = parse_gamepad(NINTENDO_VID, JOYCON_L_PID, &[0x21, 0x00, 0x80], "id", "")
            .expect("21 00 80");
        assert_eq!(r.level, 100);
        assert!(!r.charging);
        assert_eq!(r.name, "Nintendo Joy-Con (L)");

        // Report 0x31 with Joy-Con R full+charging (0x90 -> level_nibble=4, bit4=1).
        let r = parse_gamepad(NINTENDO_VID, JOYCON_R_PID, &[0x31, 0x01, 0x90], "id", "")
            .expect("31 01 90");
        assert_eq!(r.level, 100);
        assert!(r.charging);
        assert_eq!(r.name, "Nintendo Joy-Con (R)");

        // All 5 boundary levels: 0, 25, 50, 75, 100.
        for (nibble, expected) in [(0u8, 0), (1, 25), (2, 50), (3, 75), (4, 100)] {
            let parsed = parse_nintendo_report(
                SWITCH_PRO_PID,
                &[0x30, 0x81, nibble << 5],
                "id",
                "Switch Pro",
            )
            .expect("valid nibble");
            assert_eq!(parsed.level, expected);
            assert!(!parsed.charging);
        }

        // Spec negative: 30 00 E0 (nibble=7 > 4) -> reject; also 5 and 6 rejected.
        for bad_nibble in 5u8..=7 {
            assert!(
                parse_nintendo_report(SWITCH_PRO_PID, &[0x30, 0x00, bad_nibble << 5], "id", "SW")
                    .is_none()
            );
        }
        // Wrong report ID, short frame, zero-padded frame -> reject.
        assert!(parse_nintendo_report(SWITCH_PRO_PID, &[0x3F, 0x01, 0x80], "id", "SW").is_none());
        assert!(parse_nintendo_report(SWITCH_PRO_PID, &[0x30, 0x80], "id", "SW").is_none());
        assert!(parse_nintendo_report(SWITCH_PRO_PID, &[0x30, 0x00, 0x00], "id", "SW").is_none());
    }

    #[test]
    fn bluetooth_nintendo_never_issues_feature_read_or_output_write() {
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(800);
        for pid in [SWITCH_PRO_PID, JOYCON_L_PID, JOYCON_R_PID] {
            let bt_dev = make_nintendo(pid, true);
            assert!(is_nintendo_bluetooth(&bt_dev));

            // Case 1: silent controller -> no reading, zero feature reads, zero writes.
            let io_silent = MockNintendoIo::new(vec![]);
            assert!(probe_nintendo_device(&bt_dev, &io_silent, &budget, &cancel).is_none());
            assert_eq!(*io_silent.get_feature_calls.borrow(), 0);
            assert_eq!(*io_silent.set_feature_calls.borrow(), 0);
            assert_eq!(*io_silent.write_calls.borrow(), 0);
            assert_eq!(*io_silent.set_output_calls.borrow(), 0);

            // Case 2: passive report 0x3F (simple) then 0x30 -> parsed, zero feature/write calls.
            let io_passive =
                MockNintendoIo::new(vec![vec![0x3F, 0x01, 0x00], vec![0x30, 0x02, 0x70]]);
            let reading = probe_nintendo_device(&bt_dev, &io_passive, &budget, &cancel)
                .expect("passive 0x30 report");
            assert_eq!(reading.level_percent(), 75);
            assert!(reading.is_charging);
            assert_eq!(*io_passive.get_feature_calls.borrow(), 0);
            assert_eq!(*io_passive.set_feature_calls.borrow(), 0);
            assert_eq!(*io_passive.write_calls.borrow(), 0);
            assert_eq!(*io_passive.set_output_calls.borrow(), 0);

            // Case 3: USB Nintendo controller is skipped without opening or touching I/O.
            let usb_dev = make_nintendo(pid, false);
            assert!(!is_nintendo_bluetooth(&usb_dev));
            let io_usb = MockNintendoIo::new(vec![vec![0x30, 0x02, 0x80]]);
            assert!(probe_nintendo_device(&usb_dev, &io_usb, &budget, &cancel).is_none());
            assert_eq!(*io_usb.get_feature_calls.borrow(), 0);
            assert_eq!(*io_usb.write_calls.borrow(), 0);
        }
    }
}
