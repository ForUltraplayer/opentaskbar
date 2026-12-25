//! 8BitDo wireless keyboards, mice, and controllers (`VID 0x2DC8`).
//!
//! Implements wire specification §5.1 (19 `implement` entries; `2DC8:310A` deferred) plus Retro R8:
//! 1. Retro 87 Mechanical Keyboard X (`202E` rx / `2028` cable, `FFA0:0001`, 64B `81 04 0B/0A`)
//! 2. Retro R8 Mouse (`5206` 2.4 GHz receiver, `MI_02` `FF00:0001`, 65B `00 01 01 02 01`)
//! 3. Ultimate 2 Wireless XInput (`310B` rx, `FF7A:0001`, 64B `81 04 21 01 00 00 06`)
//! 4. Ultimate 3C+ (`2069` rx, `FFA0:0001`, 64B `81 85 C0` with CRC-16/MODBUS)
//! 5. Passive DInput / Bluetooth pads (`6012/6009/202E/202F/3012/3013/301A/301B/3106/6000/6100/6001/6101/6003/6006/6007`)
//!    — strictly read-only, never writes `GetFeature(0x06)` and never opens `&IG_` XInput paths.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::phase2::{
    crc16_modbus, path_has_xinput_ig, remaining_budget_ms, usb_device_group_key,
};
use crate::wireless_battery::vendors::*;

pub const EIGHTBITDO_VID: u16 = 0x2DC8;
pub const EBD_RETRO87_RX_PID: u16 = 0x202E;
pub const EBD_RETRO87_CABLE_PID: u16 = 0x2028;
pub const EBD_ULTIMATE2_XINPUT_PID: u16 = 0x310B;
pub const EBD_ULTIMATE3C_PLUS_PID: u16 = 0x2069;
pub const EBD_RETRO_R8_MOUSE_PID: u16 = 0x5206;
pub const EBD_ULTIMATE2C_XINPUT_DEFERRED_PID: u16 = 0x310A;

pub const EBD_PASSIVE_DINPUT_PIDS: &[u16] = &[
    0x6012, 0x6009, 0x202E, 0x202F, 0x3012, 0x3013, 0x301A, 0x301B, 0x3106, 0x6000, 0x6100, 0x6001,
    0x6101, 0x6003, 0x6006, 0x6007,
];

const RETRO87_CACHE_TTL: Duration = Duration::from_mins(30);

#[derive(Clone, Copy)]
struct CachedLevel {
    percent: u8,
    charging: bool,
    sampled_at: Instant,
}

static RETRO87_CACHE: OnceLock<Mutex<HashMap<String, CachedLevel>>> = OnceLock::new();

fn retro87_cache() -> &'static Mutex<HashMap<String, CachedLevel>> {
    RETRO87_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EightBitDoProtocol {
    Retro87Keyboard { is_cable: bool },
    RetroR8Mouse,
    Ultimate2XInput,
    Ultimate3CPlus,
    PassiveDInput,
}

pub fn is_eightbitdo_supported_pid(pid: u16) -> bool {
    pid != EBD_ULTIMATE2C_XINPUT_DEFERRED_PID
        && (matches!(
            pid,
            EBD_RETRO87_RX_PID
                | EBD_RETRO87_CABLE_PID
                | EBD_RETRO_R8_MOUSE_PID
                | EBD_ULTIMATE2_XINPUT_PID
                | EBD_ULTIMATE3C_PLUS_PID
        ) || EBD_PASSIVE_DINPUT_PIDS.contains(&pid))
}

pub fn eightbitdo_model_name(pid: u16, is_retro87_kb: bool) -> &'static str {
    if is_retro87_kb {
        return "8BitDo Retro 87 Keyboard";
    }
    match pid {
        0x2028 => "8BitDo Retro 87 Keyboard",
        0x5206 => "8BitDo Retro R8 Mouse",
        0x310B => "8BitDo Ultimate 2 Wireless",
        0x2069 => "8BitDo Ultimate 3C+",
        0x6012 => "8BitDo Ultimate 2",
        0x6009 => "8BitDo Pro 3",
        0x202E | 0x202F => "8BitDo Ultimate 3-mode",
        0x3012 | 0x3013 => "8BitDo Ultimate 2.4G",
        0x301A | 0x301B => "8BitDo Ultimate 2C Wireless",
        0x3106 => "8BitDo Pro 2",
        0x6000 | 0x6100 => "8BitDo SF30 Pro",
        0x6001 | 0x6101 => "8BitDo SN30 Pro",
        0x6003 | 0x6006 => "8BitDo Pro 2",
        0x6007 => "8BitDo Ultimate Bluetooth",
        _ => "8BitDo Wireless Controller",
    }
}

/// Discriminates `2DC8:202E` Retro 87 keyboard receiver from `2DC8:202E` Ultimate 3-mode
/// controller: Retro 87 exposes a Keyboard collection (`0001:0006`) and NO Gamepad/Joystick
/// collection (`0001:0004` / `0001:0005`) on the same USB device.
pub fn is_retro87_keyboard_group(devices: &[HidDevice], target: &HidDevice) -> bool {
    if target.vid != EIGHTBITDO_VID {
        return false;
    }
    if target.pid == EBD_RETRO87_CABLE_PID {
        return true;
    }
    if target.pid != EBD_RETRO87_RX_PID {
        return false;
    }
    let key = usb_device_group_key(target);
    let mut has_keyboard = false;
    let mut has_gamepad = false;
    for d in devices {
        if usb_device_group_key(d) == key {
            if d.usage_page == 0x0001 && d.usage == 0x0006 {
                has_keyboard = true;
            }
            if d.usage_page == 0x0001 && matches!(d.usage, 0x0004 | 0x0005) {
                has_gamepad = true;
            }
        }
    }
    has_keyboard && !has_gamepad
}

pub fn match_eightbitdo_collection(
    device: &HidDevice,
    all_devices: Option<&[HidDevice]>,
) -> Option<EightBitDoProtocol> {
    if device.vid != EIGHTBITDO_VID || !is_eightbitdo_supported_pid(device.pid) {
        return None;
    }
    if path_has_xinput_ig(&device.path) {
        return None;
    }

    // 1. Retro 87 Mechanical Keyboard X (`2028` cable, `202E` rx with keyboard collection)
    if device.usage_page == 0xFFA0
        && device.usage == 0x0001
        && device.input_len >= 64
        && device.output_len >= 64
    {
        if device.pid == EBD_RETRO87_CABLE_PID {
            return Some(EightBitDoProtocol::Retro87Keyboard { is_cable: true });
        }
        if device.pid == EBD_RETRO87_RX_PID
            && all_devices.is_none_or(|all| is_retro87_keyboard_group(all, device))
        {
            return Some(EightBitDoProtocol::Retro87Keyboard { is_cable: false });
        }
        if device.pid == EBD_ULTIMATE3C_PLUS_PID {
            return Some(EightBitDoProtocol::Ultimate3CPlus);
        }
    }

    // 2. Ultimate 2 Wireless XInput (`310B`, `0xFF7A:0x0001`, 64B)
    if device.pid == EBD_ULTIMATE2_XINPUT_PID
        && device.usage_page == 0xFF7A
        && device.usage == 0x0001
        && device.input_len >= 64
        && device.output_len >= 64
    {
        return Some(EightBitDoProtocol::Ultimate2XInput);
    }

    // 2b. Retro R8 Mouse (`2DC8:5206`, `MI_02`, `0xFF00:0x0001`, 65B Interrupt HID)
    if device.pid == EBD_RETRO_R8_MOUSE_PID
        && device.usage_page == 0xFF00
        && device.usage == 0x0001
        && device.input_len >= 64
        && device.output_len >= 64
    {
        return Some(EightBitDoProtocol::RetroR8Mouse);
    }

    // 3. Passive DInput / BT Gamepad (`0001:0004/0005`, never `&IG_`, never write!)
    let min_in = if device.pid == 0x6012 { 34 } else { 15 };
    if EBD_PASSIVE_DINPUT_PIDS.contains(&device.pid)
        && device.usage_page == 0x0001
        && matches!(device.usage, 0x0004 | 0x0005)
        && usize::from(device.input_len) >= min_in
    {
        return Some(EightBitDoProtocol::PassiveDInput);
    }

    None
}

// ---------------------------------------------------------------------------
// Pure frame builders & parsers
// ---------------------------------------------------------------------------

pub fn build_retro87_request(cmd: u8) -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0x81;
    req[1] = 0x04;
    req[2] = cmd;
    req
}

/// Parses Retro 87 link reply (`cmd = 0x0B`): returns `Some(true)` if linked, `Some(false)` if
/// unlinked/on cable (`r[2] == 0xC0` or `r[10] == 0`), `None` if unrelated frame.
pub fn parse_retro87_link_reply(raw: &[u8]) -> Option<bool> {
    if raw.len() < 11 || raw[0] != 0x02 || raw[1] != 0x04 || raw[3] != 0x0B {
        return None;
    }
    if raw[2] == 0xC0 {
        return Some(false);
    }
    if raw[2] != 0x03 {
        return None;
    }
    Some(raw[10] == 1)
}

/// Parses Retro 87 battery reply (`cmd = 0x0A`): `02 04 03 0A ... [10]=pct (0..=100)`.
pub fn parse_retro87_battery_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() < 11
        || raw[0] != 0x02
        || raw[1] != 0x04
        || raw[2] != 0x03
        || raw[3] != 0x0A
        || raw[10] > 100
    {
        return None;
    }
    Some(raw[10])
}

pub fn build_retro_r8_battery_request() -> [u8; 65] {
    let mut pkt = [0u8; 65];
    pkt[0] = 0x00; // Report ID 0 (unnumbered 64B report)
    pkt[1] = 0x01; // Target: mouse (over-the-air via 2.4G receiver)
    pkt[2] = 0x01; // Command class: system/power
    pkt[3] = 0x02; // Command ID: battery status (voltage + pct + charging)
    pkt[4] = 0x01; // Op: read
    pkt
}

/// Parses an 8BitDo Retro R8 Mouse (`2DC8:5206`, `MI_02` `0xFF00`) battery reply:
/// - With Windows Report ID prefix (`0x00`):
///   `[0x00, 0x01|0x21, 0x01, 0x02, 0x11, volt_lo, volt_hi, pct, chg, ...]`
/// - Without Report ID prefix:
///   `[0x01|0x21, 0x01, 0x02, 0x11, volt_lo, volt_hi, pct, chg, ...]`
///
/// Rejects receiver forwarding ACKs (`flags == 0x01`), empty zero-voltage frames,
/// out-of-range percentages (`> 100`), and invalid charging flags (`> 1`).
pub fn parse_retro_r8_battery_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let payload = if raw.len() >= 9
        && raw[0] == 0x00
        && matches!(raw[1], 0x01 | 0x21)
        && raw[2] == 0x01
        && raw[3] == 0x02
        && raw[4] == 0x11
    {
        &raw[5..9]
    } else if raw.len() >= 8
        && matches!(raw[0], 0x01 | 0x21)
        && raw[1] == 0x01
        && raw[2] == 0x02
        && raw[3] == 0x11
    {
        &raw[4..8]
    } else {
        return None;
    };

    let voltage_mv = u16::from_le_bytes([payload[0], payload[1]]);
    let pct = payload[2];
    let charging_raw = payload[3];
    if voltage_mv == 0 || pct > 100 || charging_raw > 1 {
        return None;
    }
    Some((pct, charging_raw == 1))
}

fn probe_retro_r8_mouse_with_io<I: EightBitDoActiveIo>(
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<(u8, bool)> {
    let req = build_retro_r8_battery_request();
    let mut buf = [0u8; 65];
    for attempt in 0..2 {
        if budget.expired(cancel) {
            break;
        }
        if !io.write_output(&req, remaining_budget_ms(budget, 200).max(80)) {
            continue;
        }
        std::thread::sleep(Duration::from_millis(20));
        for _ in 0..8 {
            if budget.expired(cancel) {
                break;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 150).max(60)) else {
                break;
            };
            if let Some((pct, charging)) = parse_retro_r8_battery_reply(&buf[..n]) {
                return Some((pct, charging));
            }
        }
        if attempt == 0 {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    None
}

pub fn build_ultimate2_xinput_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[..7].copy_from_slice(&[0x81, 0x04, 0x21, 0x01, 0x00, 0x00, 0x06]);
    req
}

/// Parses Ultimate 2 XInput (`310B`) battery reply:
/// `r.len > 23 && r[0..6] == [0x02, 0x04, 0x04, 0x00, 0x21, 0x01] && r[18] in 1..=100`.
pub fn parse_ultimate2_xinput_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() <= 23
        || raw[0..6] != [0x02, 0x04, 0x04, 0x00, 0x21, 0x01]
        || !(1..=100).contains(&raw[18])
    {
        return None;
    }
    Some(raw[18])
}

pub fn build_ultimate3c_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0x81;
    req[1] = 0x85;
    req[2] = 0xC0;
    req
}

/// Parses Ultimate 3C+ (`2069`) reply with CRC-16/MODBUS verification over `r[18..18+len]`:
/// returns `(pad_pid, percent)`.
pub fn parse_ultimate3c_reply(raw: &[u8]) -> Option<(u16, u8)> {
    if raw.len() < 24 || raw[0] != 0x02 || !matches!(raw[1], 0x04 | 0x05) || raw[4] != 0xC0 {
        return None;
    }
    let payload_len = usize::from(raw[6]);
    if !(6..=46).contains(&payload_len) || 18 + payload_len > raw.len() {
        return None;
    }
    let payload = &raw[18..18 + payload_len];
    let expected_crc = u16::from_le_bytes([raw[8], raw[9]]);
    if crc16_modbus(payload) != expected_crc {
        return None;
    }
    let percent = raw[21];
    if !(1..=100).contains(&percent) {
        return None;
    }
    let pad_pid = u16::from_le_bytes([raw[18], raw[19]]);
    Some((pad_pid, percent))
}

/// Parses a strictly passive 8BitDo DInput / BT input report (`0x01` or `0x04`):
/// `b = r[14]`, `level = b & 0x7F` (`1..=100`), `charging = (b & 0x80) != 0 && level < 100`.
pub fn parse_passive_dinput_report(raw: &[u8], pid: u16) -> Option<(u8, bool)> {
    let min_len = if pid == 0x6012 { 34 } else { 15 };
    if raw.len() < min_len || !matches!(raw[0], 0x01 | 0x04) {
        return None;
    }
    let b = raw[14];
    let level = b & 0x7F;
    if !(1..=100).contains(&level) {
        return None;
    }
    let charging = (b & 0x80) != 0 && level < 100;
    Some((level, charging))
}

// ---------------------------------------------------------------------------
// Transport traits & live probe
// ---------------------------------------------------------------------------

/// Strictly read-only transport for passive 8BitDo DInput pads: exposes NO write method.
trait EightBitDoPassiveIo {
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize>;
}

trait EightBitDoActiveIo {
    fn write_output(&mut self, buf: &[u8], timeout_ms: u32) -> bool;
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize>;
}

struct HidPassiveIo {
    session: HidSession,
}

impl EightBitDoPassiveIo for HidPassiveIo {
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        self.session.read_report(buf, timeout_ms)
    }
}

struct HidActiveIo {
    session: HidSession,
}

impl EightBitDoActiveIo for HidActiveIo {
    fn write_output(&mut self, buf: &[u8], timeout_ms: u32) -> bool {
        self.session.write_report(buf, timeout_ms) || self.session.set_output_report(buf)
    }

    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        self.session.read_report(buf, timeout_ms)
    }
}

fn drain_active<I: EightBitDoActiveIo>(io: &mut I, buf_len: usize, max_frames: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..max_frames {
        if io.read_input(&mut scratch, 30).is_none() {
            break;
        }
    }
}

fn probe_retro87_with_io<I: EightBitDoActiveIo>(
    device: &HidDevice,
    is_cable: bool,
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<(u8, bool)> {
    let mut buf = [0u8; 64];
    if !is_cable {
        let link_req = build_retro87_request(0x0B);
        if !io.write_output(&link_req, remaining_budget_ms(budget, 120).max(50)) {
            return None;
        }
        let mut linked = false;
        for _ in 0..4 {
            if budget.expired(cancel) {
                return None;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 80).max(50)) else {
                break;
            };
            if let Some(ok) = parse_retro87_link_reply(&buf[..n]) {
                if !ok {
                    return None;
                }
                linked = true;
                break;
            }
        }
        if !linked {
            return None;
        }
    }

    let bat_req = build_retro87_request(0x0A);
    if !io.write_output(&bat_req, remaining_budget_ms(budget, 120).max(50)) {
        return None;
    }
    for _ in 0..4 {
        if budget.expired(cancel) {
            return None;
        }
        let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 80).max(50)) else {
            break;
        };
        if let Some(pct) = parse_retro87_battery_reply(&buf[..n]) {
            let _ = device;
            return Some((pct, is_cable));
        }
    }
    None
}

fn probe_ultimate2_xinput_with_io<I: EightBitDoActiveIo>(
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<u8> {
    drain_active(io, 64, 16);
    let req = build_ultimate2_xinput_request();
    if !io.write_output(&req, remaining_budget_ms(budget, 100).max(50)) {
        return None;
    }
    let mut buf = [0u8; 64];
    for _ in 0..5 {
        if budget.expired(cancel) {
            break;
        }
        let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 60).max(50)) else {
            break;
        };
        if let Some(pct) = parse_ultimate2_xinput_reply(&buf[..n]) {
            return Some(pct);
        }
    }
    None
}

fn probe_ultimate3c_with_io<I: EightBitDoActiveIo>(
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<(u16, u8)> {
    drain_active(io, 64, 16);
    let req = build_ultimate3c_request();
    let mut buf = [0u8; 64];
    for _ in 0..2 {
        if budget.expired(cancel) {
            break;
        }
        if !io.write_output(&req, remaining_budget_ms(budget, 100).max(50)) {
            continue;
        }
        for _ in 0..5 {
            if budget.expired(cancel) {
                break;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 80).max(50)) else {
                break;
            };
            if let Some(parsed) = parse_ultimate3c_reply(&buf[..n]) {
                return Some(parsed);
            }
        }
    }
    None
}

fn probe_passive_dinput_with_io<I: EightBitDoPassiveIo>(
    device: &HidDevice,
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<WirelessReading> {
    let mut buf = vec![0u8; usize::from(device.input_len).max(64)];
    for _ in 0..6 {
        if budget.expired(cancel) {
            break;
        }
        let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 80).max(50)) else {
            break;
        };
        if let Some((pct, chg)) = parse_passive_dinput_report(&buf[..n], device.pid) {
            let name = if device.product.trim().is_empty() {
                eightbitdo_model_name(device.pid, false).to_owned()
            } else {
                device.product.trim().to_owned()
            };
            return Some(reading_with_meta(
                device.id("gamepad"),
                name,
                percent_01(i32::from(pct)),
                true,
                chg,
                BatterySource::GamepadHid,
                WirelessDeviceKind::Gamepad,
                None,
            ));
        }
    }
    None
}

pub(crate) fn probe_eightbitdo(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let has_any = devices.iter().any(|d| {
        !policy.is_vid_disabled(d.vid, &d.product)
            && match_eightbitdo_collection(d, Some(devices)).is_some()
    });
    if !has_any {
        return Vec::new();
    }

    let mut result = Vec::new();

    // Retro R8 Mouse (`2DC8:5206`, MI_02 0xFF00:0x0001)
    if !policy.listen_only {
        for d in devices {
            if budget.expired(cancel) {
                break;
            }
            if policy.is_vid_disabled(d.vid, &d.product) || seen.contains(&d.id("hid")) {
                continue;
            }
            if match_eightbitdo_collection(d, Some(devices))
                == Some(EightBitDoProtocol::RetroR8Mouse)
                && let Some(session) = HidSession::open(&d.path, false)
            {
                let mut io = HidActiveIo { session };
                if let Some((pct, charging)) = probe_retro_r8_mouse_with_io(&mut io, cancel, budget)
                {
                    seen.insert(d.id("hid"));
                    result.push(reading_with_meta(
                        "8bitdo:2DC8:5206".to_owned(),
                        "8BitDo Retro R8 Mouse".to_owned(),
                        percent_01(i32::from(pct)),
                        true,
                        charging,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Mouse,
                        None,
                    ));
                    break;
                }
            }
        }
    }

    // Retro 87 cable (2028) first so it wins over receiver (202E) under shared key.
    if !policy.listen_only {
        let mut retro_cable: Option<&HidDevice> = None;
        let mut retro_rx: Option<&HidDevice> = None;
        for d in devices {
            if policy.is_vid_disabled(d.vid, &d.product) || seen.contains(&d.id("hid")) {
                continue;
            }
            match match_eightbitdo_collection(d, Some(devices)) {
                Some(EightBitDoProtocol::Retro87Keyboard { is_cable: true })
                    if retro_cable.is_none() =>
                {
                    retro_cable = Some(d);
                }
                Some(EightBitDoProtocol::Retro87Keyboard { is_cable: false })
                    if retro_rx.is_none() =>
                {
                    retro_rx = Some(d);
                }
                _ => {}
            }
        }
        if retro_cable.is_some() || retro_rx.is_some() {
            let now = Instant::now();
            let mut live: Option<(u8, bool)> = None;
            for (cand, is_cable) in [(retro_cable, true), (retro_rx, false)] {
                let Some(dev) = cand else { continue };
                if budget.expired(cancel) {
                    break;
                }
                if let Some(session) = HidSession::open(&dev.path, false) {
                    let mut io = HidActiveIo { session };
                    if let Some(val) = probe_retro87_with_io(dev, is_cable, &mut io, cancel, budget)
                    {
                        live = Some(val);
                        break;
                    }
                }
            }
            let mut cache = retro87_cache()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let cache_key = "retro87".to_owned();
            let resolved = if let Some((pct, chg)) = live {
                cache.insert(
                    cache_key,
                    CachedLevel {
                        percent: pct,
                        charging: chg,
                        sampled_at: now,
                    },
                );
                Some((pct, chg))
            } else if let Some(entry) = cache.get_mut(&cache_key) {
                if now.saturating_duration_since(entry.sampled_at) <= RETRO87_CACHE_TTL {
                    entry.charging = retro_cable.is_some();
                    Some((entry.percent, entry.charging))
                } else {
                    cache.remove(&cache_key);
                    None
                }
            } else {
                None
            };
            drop(cache);

            if let Some((pct, chg)) = resolved {
                for dev in [retro_cable, retro_rx].into_iter().flatten() {
                    seen.insert(dev.id("hid"));
                }
                let name = retro_cable
                    .or(retro_rx)
                    .map(|d| d.product.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("8BitDo Retro 87 Keyboard")
                    .to_owned();
                result.push(reading_with_meta(
                    "eightbitdo:2DC8:202E:RETRO87".to_owned(),
                    name,
                    percent_01(i32::from(pct)),
                    true,
                    chg,
                    BatterySource::GamepadHid,
                    WirelessDeviceKind::Keyboard,
                    None,
                ));
            }
        }
    }

    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if policy.is_vid_disabled(device.vid, &device.product) || seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(proto) = match_eightbitdo_collection(device, Some(devices)) else {
            continue;
        };
        match proto {
            EightBitDoProtocol::Retro87Keyboard { .. } | EightBitDoProtocol::RetroR8Mouse => {}
            EightBitDoProtocol::Ultimate2XInput => {
                if policy.listen_only {
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let mut io = HidActiveIo { session };
                if let Some(pct) = probe_ultimate2_xinput_with_io(&mut io, cancel, budget) {
                    seen.insert(device.id("hid"));
                    let name = if device.product.trim().is_empty() {
                        eightbitdo_model_name(device.pid, false).to_owned()
                    } else {
                        device.product.trim().to_owned()
                    };
                    result.push(reading_with_meta(
                        device.id("gamepad"),
                        name,
                        percent_01(i32::from(pct)),
                        true,
                        false,
                        BatterySource::GamepadHid,
                        WirelessDeviceKind::Gamepad,
                        None,
                    ));
                }
            }
            EightBitDoProtocol::Ultimate3CPlus => {
                if policy.listen_only {
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let mut io = HidActiveIo { session };
                if let Some((_pad_pid, pct)) = probe_ultimate3c_with_io(&mut io, cancel, budget) {
                    seen.insert(device.id("hid"));
                    let name = if device.product.trim().is_empty() {
                        eightbitdo_model_name(device.pid, false).to_owned()
                    } else {
                        device.product.trim().to_owned()
                    };
                    result.push(reading_with_meta(
                        device.id("gamepad"),
                        name,
                        percent_01(i32::from(pct)),
                        true,
                        false,
                        BatterySource::GamepadHid,
                        WirelessDeviceKind::Gamepad,
                        None,
                    ));
                }
            }
            EightBitDoProtocol::PassiveDInput => {
                // Strictly listen-only: allowed even when policy.listen_only == true.
                let Some(session) = HidSession::open_read_only(&device.path) else {
                    continue;
                };
                let mut io = HidPassiveIo { session };
                if let Some(reading) = probe_passive_dinput_with_io(device, &mut io, cancel, budget)
                {
                    seen.insert(device.id("hid"));
                    result.push(reading);
                }
            }
        }
    }

    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if device.vid != EIGHTBITDO_VID {
        return;
    }
    let res = if device.pid == EBD_ULTIMATE2C_XINPUT_DEFERRED_PID {
        Err("deferred_pid")
    } else if path_has_xinput_ig(&device.path) {
        Err("xinput_ig_excluded")
    } else if !is_eightbitdo_supported_pid(device.pid) {
        Err("pid")
    } else {
        match match_eightbitdo_collection(device, None) {
            Some(EightBitDoProtocol::Retro87Keyboard { is_cable: true }) => Ok("retro87_cable"),
            Some(EightBitDoProtocol::Retro87Keyboard { is_cable: false }) => Ok("retro87_rx"),
            Some(EightBitDoProtocol::RetroR8Mouse) => Ok("retro_r8_mouse"),
            Some(EightBitDoProtocol::Ultimate2XInput) => Ok("ultimate2_xinput"),
            Some(EightBitDoProtocol::Ultimate3CPlus) => Ok("ultimate3c_plus"),
            Some(EightBitDoProtocol::PassiveDInput) => Ok("passive_dinput"),
            None => Err("usage_page_or_length"),
        }
    };
    probe("8BitDo", res);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn mock_dev(
        pid: u16,
        page: u16,
        usage: u16,
        in_len: u16,
        out_len: u16,
        path: &str,
    ) -> HidDevice {
        HidDevice {
            path: path.into(),
            vid: EIGHTBITDO_VID,
            pid,
            usage_page: page,
            usage,
            input_len: in_len,
            output_len: out_len,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn eightbitdo_spec_vectors_crc16_retro87_ultimate2_and_passive_dinput() {
        // Ultimate 3C+ CRC-16/MODBUS vector: 46B (0x2E) payload starting [66,20,00,43,64,00...] -> CRC 0xC24E, 67%
        let mut rep3c = [0u8; 64];
        rep3c[0] = 0x02;
        rep3c[1] = 0x04;
        rep3c[4] = 0xC0;
        rep3c[6] = 0x2E;
        rep3c[18..24].copy_from_slice(&[0x66, 0x20, 0x00, 0x43, 0x64, 0x00]);
        let crc = crc16_modbus(&rep3c[18..18 + 0x2E]);
        assert_eq!(crc, 0xC24E);
        rep3c[8..10].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(parse_ultimate3c_reply(&rep3c), Some((0x2066, 67)));
        // Wrong CRC / wrong echo / short rejected
        let mut bad_crc = rep3c;
        bad_crc[8] ^= 0x01;
        assert_eq!(parse_ultimate3c_reply(&bad_crc), None);
        let mut bad_cmd = rep3c;
        bad_cmd[4] = 0xC1;
        assert_eq!(parse_ultimate3c_reply(&bad_cmd), None);
        assert_eq!(parse_ultimate3c_reply(&rep3c[..23]), None);

        // Ultimate 2 XInput (310B): 02 04 04 00 21 01 ... [18]=0x55 -> 85%
        let mut rep_u2 = [0u8; 64];
        rep_u2[0..6].copy_from_slice(&[0x02, 0x04, 0x04, 0x00, 0x21, 0x01]);
        rep_u2[18] = 0x55;
        assert_eq!(parse_ultimate2_xinput_reply(&rep_u2), Some(85));
        rep_u2[18] = 0;
        assert_eq!(parse_ultimate2_xinput_reply(&rep_u2), None);
        rep_u2[18] = 101;
        assert_eq!(parse_ultimate2_xinput_reply(&rep_u2), None);
        assert_eq!(parse_ultimate2_xinput_reply(&rep_u2[..23]), None);

        // Retro 87: link + battery 02 04 03 0A ... [10]=0x50 -> 80%
        let mut r87_link = [0u8; 64];
        r87_link[0..4].copy_from_slice(&[0x02, 0x04, 0x03, 0x0B]);
        r87_link[10] = 1;
        assert_eq!(parse_retro87_link_reply(&r87_link), Some(true));
        r87_link[2] = 0xC0;
        assert_eq!(parse_retro87_link_reply(&r87_link), Some(false));
        let mut r87_bat = [0u8; 64];
        r87_bat[0..4].copy_from_slice(&[0x02, 0x04, 0x03, 0x0A]);
        r87_bat[10] = 0x50;
        assert_eq!(parse_retro87_battery_reply(&r87_bat), Some(80));
        r87_bat[10] = 101;
        assert_eq!(parse_retro87_battery_reply(&r87_bat), None);

        // Passive DInput: 01 ... [14]=0xD8 (88%, charging=true); 0xE4 (100%, full -> charging=false)
        let mut dinput = [0u8; 34];
        dinput[0] = 0x01;
        dinput[14] = 0xD8;
        assert_eq!(
            parse_passive_dinput_report(&dinput, 0x6012),
            Some((88, true))
        );
        dinput[14] = 0xE4; // 100 | 0x80 -> level 100, charging cleared per spec (< 100)
        assert_eq!(
            parse_passive_dinput_report(&dinput, 0x6012),
            Some((100, false))
        );
        assert_eq!(parse_passive_dinput_report(&dinput[..20], 0x6012), None);
        assert_eq!(
            parse_passive_dinput_report(&dinput[..15], 0x6003),
            Some((100, false))
        );

        // Deferred 310A and XInput &IG_ paths are never matched
        let deferred = mock_dev(
            0x310A,
            0xFF7A,
            0x0001,
            64,
            64,
            r"\\?\hid#vid_2dc8&pid_310a#1",
        );
        assert_eq!(match_eightbitdo_collection(&deferred, None), None);
        let ig_pad = mock_dev(
            0x6012,
            0x0001,
            0x0005,
            34,
            0,
            r"\\?\hid#vid_2dc8&pid_6012&ig_00#1",
        );
        assert_eq!(match_eightbitdo_collection(&ig_pad, None), None);

        // 202E Retro 87 keyboard vs 202E Ultimate 3-mode gamepad discrimination
        let kb_hid = mock_dev(
            0x202E,
            0x0001,
            0x0006,
            9,
            0,
            r"\\?\hid#vid_2dc8&pid_202e&mi_00#7&abc&0",
        );
        let kb_ffa0 = mock_dev(
            0x202E,
            0xFFA0,
            0x0001,
            64,
            64,
            r"\\?\hid#vid_2dc8&pid_202e&mi_01#7&abc&1",
        );
        let kb_set = [kb_hid, kb_ffa0.clone()];
        assert_eq!(
            match_eightbitdo_collection(&kb_ffa0, Some(&kb_set)),
            Some(EightBitDoProtocol::Retro87Keyboard { is_cable: false })
        );
        let pad_hid = mock_dev(
            0x202E,
            0x0001,
            0x0005,
            34,
            0,
            r"\\?\hid#vid_2dc8&pid_202e&mi_00#7&def&0",
        );
        let pad_ffa0 = mock_dev(
            0x202E,
            0xFFA0,
            0x0001,
            64,
            64,
            r"\\?\hid#vid_2dc8&pid_202e&mi_01#7&def&1",
        );
        let pad_set = [pad_hid.clone(), pad_ffa0.clone()];
        assert_eq!(match_eightbitdo_collection(&pad_ffa0, Some(&pad_set)), None);
        assert_eq!(
            match_eightbitdo_collection(&pad_hid, Some(&pad_set)),
            Some(EightBitDoProtocol::PassiveDInput)
        );

        // Passive read-only mock never issues any write
        struct MockPassive(VecDeque<Vec<u8>>);
        impl EightBitDoPassiveIo for MockPassive {
            fn read_input(&mut self, buf: &mut [u8], _timeout_ms: u32) -> Option<usize> {
                let f = self.0.pop_front()?;
                let n = buf.len().min(f.len());
                buf[..n].copy_from_slice(&f[..n]);
                Some(n)
            }
        }
        let mut p_rep = vec![0u8; 34];
        p_rep[0] = 0x01;
        p_rep[14] = 0xD8;
        let mut pio = MockPassive(VecDeque::from([p_rep]));
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let r = probe_passive_dinput_with_io(&pad_hid, &mut pio, &cancel, &budget).unwrap();
        assert_eq!(r.level_percent(), 88);
        assert!(r.is_charging);
    }

    #[test]
    fn retro_r8_mouse_battery_frame_parsing_and_probe() {
        let mi02 = mock_dev(
            0x5206,
            0xFF00,
            0x0001,
            65,
            65,
            r"\\?\hid#vid_2dc8&pid_5206&mi_02#7&2d1c9ae4&0&0000",
        );
        assert_eq!(
            match_eightbitdo_collection(&mi02, None),
            Some(EightBitDoProtocol::RetroR8Mouse)
        );
        // MI_03 CFU update channel (0xFF0B:0x0104) must not be matched
        let mi03 = mock_dev(
            0x5206,
            0xFF0B,
            0x0104,
            61,
            61,
            r"\\?\hid#vid_2dc8&pid_5206&mi_03&col01#7&19ec7ea6&0&0000",
        );
        assert_eq!(match_eightbitdo_collection(&mi03, None), None);

        let req = build_retro_r8_battery_request();
        assert_eq!(&req[..5], &[0x00, 0x01, 0x01, 0x02, 0x01]);

        // Live captured 2.4G receiver forwarding ACK (flags=0x01) must be ignored
        let mut ack = [0u8; 65];
        ack[..5].copy_from_slice(&[0x00, 0x21, 0x01, 0x02, 0x01]);
        assert_eq!(parse_retro_r8_battery_reply(&ack), None);

        // Live captured 2.4G reply from 2DC8:5206 FW 10.14: 4107 mV (0x100B), 100% (0x64), discharging (0x00)
        let mut reply = [0u8; 65];
        reply[..9].copy_from_slice(&[0x00, 0x01, 0x01, 0x02, 0x11, 0x0B, 0x10, 0x64, 0x00]);
        assert_eq!(parse_retro_r8_battery_reply(&reply), Some((100, false)));

        // Charging frame (84%, 4020 mV = 0x0FB4, charging = 1)
        let mut charging = [0u8; 65];
        charging[..9].copy_from_slice(&[0x00, 0x01, 0x01, 0x02, 0x11, 0xB4, 0x0F, 0x54, 0x01]);
        assert_eq!(parse_retro_r8_battery_reply(&charging), Some((84, true)));

        // Unprefixed 64-byte frame
        assert_eq!(
            parse_retro_r8_battery_reply(&charging[1..]),
            Some((84, true))
        );

        // Reject zero-voltage, out-of-range pct, invalid charging byte, and short frames
        let mut zero_volt = reply;
        zero_volt[5] = 0;
        zero_volt[6] = 0;
        assert_eq!(parse_retro_r8_battery_reply(&zero_volt), None);
        let mut bad_pct = reply;
        bad_pct[7] = 101;
        assert_eq!(parse_retro_r8_battery_reply(&bad_pct), None);
        let mut bad_chg = reply;
        bad_chg[8] = 2;
        assert_eq!(parse_retro_r8_battery_reply(&bad_chg), None);
        assert_eq!(parse_retro_r8_battery_reply(&reply[..8]), None);

        // End-to-end probe skips receiver ACK and returns parsed battery
        struct MockR8Io(VecDeque<Vec<u8>>);
        impl EightBitDoActiveIo for MockR8Io {
            fn write_output(&mut self, buf: &[u8], _timeout_ms: u32) -> bool {
                buf.len() == 65 && buf[..5] == [0x00, 0x01, 0x01, 0x02, 0x01]
            }
            fn read_input(&mut self, buf: &mut [u8], _timeout_ms: u32) -> Option<usize> {
                let f = self.0.pop_front()?;
                let n = buf.len().min(f.len());
                buf[..n].copy_from_slice(&f[..n]);
                Some(n)
            }
        }
        let mut io = MockR8Io(VecDeque::from([ack.to_vec(), reply.to_vec()]));
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        assert_eq!(
            probe_retro_r8_mouse_with_io(&mut io, &cancel, &budget),
            Some((100, false))
        );
    }
}
