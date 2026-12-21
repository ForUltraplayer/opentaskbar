//! GameSir wireless controllers (`VID 0x3537`).
//!
//! Implements wire specification §5.2 (31 HID `implement` rows; `3537:1015` Cyclone Pro BLE GATT
//! packet parser is included & unit-tested, while its active 3 s BLE GATT write side-channel is
//! left out to respect the 1.2 s bounded poll budget and zero-I/O-when-absent rule):
//! 1. Report `0x12` (`0xFFF0:0x0040`, 64B) with exact per-PID command byte (`0xF2`/`0x03`/`0x0B`)
//! 2. Nova `01 01` (`0xFF7A:0x0001`, 65B, plain / bit7 / `10BD` auto-dispatch)
//! 3. Cyclone 3 & N3S (`0xFF7A:0x0001`, 65B `20 00 04 24`)
//! 4. SAPJoy (`0xFFA0`, Out==32 / In==64 / Feat==0, `07 03 0A 01`, length-validated `06`)

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{reading_unknown_charging, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const GAMESIR_VID: u16 = 0x3537;

pub const GAMESIR_REPORT12_F2_PIDS: &[u16] = &[0x1035, 0x10C5, 0x10C6];
pub const GAMESIR_REPORT12_03_PIDS: &[u16] = &[0x100B, 0x0575, 0x1053];
pub const GAMESIR_REPORT12_0B_PIDS: &[u16] = &[
    0x10B7, 0x10B9, 0x10C7, 0x10C8, 0x10C9, 0x10CA, 0x10CB, 0x10CC, 0x10CD, 0x10CE, 0x10FD, 0x10FE,
];

pub const GAMESIR_NOVA_PLAIN_PIDS: &[u16] = &[0x1098, 0x100F, 0x1040];
pub const GAMESIR_NOVA_BIT7_PIDS: &[u16] = &[0x1141, 0x105A, 0x10BE];
pub const GAMESIR_NOVA_AUTO_PID: u16 = 0x10BD;

pub const GAMESIR_CYCLONE3_N3S_PIDS: &[u16] = &[0x10ED, 0x10EF, 0x10E8, 0x10E9];
pub const GAMESIR_SAPJOY_PIDS: &[u16] = &[0x103E, 0x100E, 0x1050];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NovaEncoding {
    Plain,
    Bit7,
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameSirProtocol {
    Report12 { cmd: u8 },
    Nova { encoding: NovaEncoding },
    Cyclone3N3s,
    SapJoy,
}

pub fn gamesir_report12_cmd(pid: u16) -> Option<u8> {
    if GAMESIR_REPORT12_F2_PIDS.contains(&pid) {
        Some(0xF2)
    } else if GAMESIR_REPORT12_03_PIDS.contains(&pid) {
        Some(0x03)
    } else if GAMESIR_REPORT12_0B_PIDS.contains(&pid) {
        Some(0x0B)
    } else {
        None
    }
}

pub fn is_gamesir_hid_pid(pid: u16) -> bool {
    gamesir_report12_cmd(pid).is_some()
        || GAMESIR_NOVA_PLAIN_PIDS.contains(&pid)
        || GAMESIR_NOVA_BIT7_PIDS.contains(&pid)
        || pid == GAMESIR_NOVA_AUTO_PID
        || GAMESIR_CYCLONE3_N3S_PIDS.contains(&pid)
        || GAMESIR_SAPJOY_PIDS.contains(&pid)
}

pub fn gamesir_model_name(pid: u16) -> &'static str {
    match pid {
        0x100B | 0x0575 | 0x1053 => "GameSir Cyclone 2",
        0x1035 => "GameSir G7 Pro 8K",
        0x10C5 | 0x10C6 => "GameSir G7 Pro 8K Aimlabs",
        0x10C7 | 0x10C8 => "GameSir G7 Pro 8K Nioh 3",
        0x10C9 | 0x10CA => "GameSir G7 Pro 8K NBA 2K",
        0x10FD | 0x10FE => "GameSir G7 Pro 8K Golden Apple",
        0x10B7 | 0x10B9 | 0x10CB..=0x10CE => "GameSir G7 Pro 8K",
        0x1098 => "GameSir Nova 2",
        0x100F => "GameSir Nova 2 Lite",
        0x1040 => "GameSir Nova Lite 2",
        0x1141 | 0x10BD => "GameSir Nova Vision",
        0x105A | 0x10BE => "GameSir T3XS",
        0x10ED | 0x10EF => "GameSir Cyclone 3",
        0x10E8 | 0x10E9 => "GameSir N3S",
        0x103E | 0x100E => "GameSir Super Nova",
        0x1050 => "GameSir Tarantula Pro",
        _ => "GameSir Wireless Controller",
    }
}

pub fn match_gamesir_collection(
    device: &HidDevice,
    all_devices: Option<&[HidDevice]>,
) -> Option<GameSirProtocol> {
    if device.vid != GAMESIR_VID || !is_gamesir_hid_pid(device.pid) {
        return None;
    }

    // 1. Report 0x12 (`0xFFF0:0x0040`, 64B)
    if let Some(cmd) = gamesir_report12_cmd(device.pid)
        && device.usage_page == 0xFFF0
        && device.usage == 0x0040
        && device.input_len >= 64
        && device.output_len >= 2
    {
        if device.pid == 0x0575 && !device.product.to_ascii_lowercase().contains("cyclone") {
            return None;
        }
        if device.pid == 0x1053
            && let Some(all) = all_devices
            && !all.iter().any(|d| {
                d.vid == GAMESIR_VID
                    && d.pid == 0x0575
                    && d.product.to_ascii_lowercase().contains("cyclone")
            })
        {
            return None;
        }
        return Some(GameSirProtocol::Report12 { cmd });
    }

    // 2. Nova `01 01` & Cyclone 3 / N3S (`0xFF7A:0x0001`, 65B unnumbered)
    if device.usage_page == 0xFF7A
        && device.usage == 0x0001
        && device.input_len == 65
        && device.output_len == 65
    {
        if GAMESIR_NOVA_PLAIN_PIDS.contains(&device.pid) {
            return Some(GameSirProtocol::Nova {
                encoding: NovaEncoding::Plain,
            });
        }
        if GAMESIR_NOVA_BIT7_PIDS.contains(&device.pid) {
            return Some(GameSirProtocol::Nova {
                encoding: NovaEncoding::Bit7,
            });
        }
        if device.pid == GAMESIR_NOVA_AUTO_PID {
            return Some(GameSirProtocol::Nova {
                encoding: NovaEncoding::Auto,
            });
        }
        if GAMESIR_CYCLONE3_N3S_PIDS.contains(&device.pid) {
            return Some(GameSirProtocol::Cyclone3N3s);
        }
    }

    // 3. SAPJoy (`0xFFA0`, Out==32, In==64, Feat==0)
    if GAMESIR_SAPJOY_PIDS.contains(&device.pid)
        && device.usage_page == 0xFFA0
        && device.output_len == 32
        && device.input_len == 64
        && device.feature_len == 0
    {
        return Some(GameSirProtocol::SapJoy);
    }

    None
}

// ---------------------------------------------------------------------------
// Pure frame builders & parsers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameSirLevel {
    Percent { percent: u8, charging: bool },
    ChargingUnknown,
}

pub fn build_report12_request(cmd: u8, output_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; output_len.max(2)];
    req[0] = 0x0F;
    req[1] = cmd;
    req
}

/// Parses Report `0x12` (`r.len >= 37 && r[0] == 0x12 && r[36] <= 100`, skip all-zero `r[35..37]`).
pub fn parse_report12_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 37 || raw[0] != 0x12 {
        return None;
    }
    if raw[35] == 0 && raw[36] == 0 {
        return None;
    }
    let pct = raw[36];
    if pct > 100 {
        return None;
    }
    let charging = (raw[35] & 0x01) != 0;
    Some((pct, charging))
}

pub fn build_nova_request() -> [u8; 65] {
    let mut req = [0u8; 65];
    req[1] = 0x01;
    req[2] = 0x01;
    req
}

fn strip_leading_zero(raw: &[u8]) -> &[u8] {
    if raw.len() == 65 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    }
}

/// Parses Nova `01 01` reply (`r.len >= 19 && r[0] == 0x01`, non-zero MAC in `r[2..7]`).
pub fn parse_nova_reply(raw: &[u8], encoding: NovaEncoding) -> Option<GameSirLevel> {
    let r = strip_leading_zero(raw);
    if r.len() < 19 || r[0] != 0x01 || !r[2..7].iter().any(|&b| b != 0) {
        return None;
    }
    let b = r[18];
    match encoding {
        NovaEncoding::Plain => {
            if b == 0xFF {
                Some(GameSirLevel::ChargingUnknown)
            } else if b <= 100 {
                Some(GameSirLevel::Percent {
                    percent: b,
                    charging: false,
                })
            } else {
                None
            }
        }
        NovaEncoding::Bit7 => {
            let pct = b & 0x7F;
            if pct <= 100 {
                Some(GameSirLevel::Percent {
                    percent: pct,
                    charging: (b & 0x80) != 0,
                })
            } else {
                None
            }
        }
        NovaEncoding::Auto => {
            // Wire §5.2 auto-dispatch for 10BD: 0xFF -> charging unknown %,
            // 1..=100 -> plain %, 0x80..=0xE4 -> bit7 charging + (b & 0x7F)%.
            if b == 0xFF {
                Some(GameSirLevel::ChargingUnknown)
            } else if (1..=100).contains(&b) {
                Some(GameSirLevel::Percent {
                    percent: b,
                    charging: false,
                })
            } else if (0x80..=0xE4).contains(&b) {
                Some(GameSirLevel::Percent {
                    percent: b & 0x7F,
                    charging: true,
                })
            } else {
                None
            }
        }
    }
}

pub fn build_cyclone3_request() -> [u8; 65] {
    let mut req = [0u8; 65];
    req[..5].copy_from_slice(&[0x00, 0x20, 0x00, 0x04, 0x24]);
    req
}

pub fn parse_cyclone3_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let r = strip_leading_zero(raw);
    if r.len() < 23 || r[0] != 0x20 || r[1] != 0x00 || r[2] != 0x23 || r[21] > 100 {
        return None;
    }
    Some((r[21], r[22] == 1))
}

pub fn build_sapjoy_request() -> [u8; 32] {
    let mut req = [0u8; 32];
    req[..4].copy_from_slice(&[0x07, 0x03, 0x0A, 0x01]);
    req
}

/// Parses SAPJoy (`103E/100E/1050`) reply with Wire §5.2 length check:
/// `r.len >= 15 && r[0] == 0x06 && r[2..4] == [0x0A, 0x01] && r[1] >= 14 && r[1] + 1 <= r.len`.
pub fn parse_sapjoy_reply(raw: &[u8]) -> Option<GameSirLevel> {
    if raw.len() < 15
        || raw[0] != 0x06
        || raw[2] != 0x0A
        || raw[3] != 0x01
        || raw[1] < 14
        || usize::from(raw[1]) + 1 > raw.len()
    {
        return None;
    }
    match raw[13] {
        0xFF => Some(GameSirLevel::ChargingUnknown),
        pct if pct <= 100 => Some(GameSirLevel::Percent {
            percent: pct,
            charging: false,
        }),
        _ => None,
    }
}

/// Parses Cyclone Pro BLE GATT (`0x8650`/`0x865F`) 19-byte (or 20-byte `0xC9`-prefixed) notification.
pub fn parse_cyclone_pro_ble_packet(raw: &[u8]) -> Option<GameSirLevel> {
    let body = if raw.len() == 20 && raw[0] == 0xC9 {
        &raw[1..]
    } else if raw.len() == 19 {
        raw
    } else {
        return None;
    };
    match body[18] {
        0xFF => Some(GameSirLevel::ChargingUnknown),
        pct if pct <= 100 => Some(GameSirLevel::Percent {
            percent: pct,
            charging: false,
        }),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Live probe
// ---------------------------------------------------------------------------

trait GameSirIo {
    fn write_output(&mut self, buf: &[u8], timeout_ms: u32) -> bool;
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize>;
}

struct HidGameSirIo {
    session: HidSession,
}

impl GameSirIo for HidGameSirIo {
    fn write_output(&mut self, buf: &[u8], timeout_ms: u32) -> bool {
        self.session.write_report(buf, timeout_ms) || self.session.set_output_report(buf)
    }

    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        self.session.read_report(buf, timeout_ms)
    }
}

fn level_to_reading(device: &HidDevice, level: GameSirLevel) -> WirelessReading {
    let name = if device.product.trim().is_empty() {
        gamesir_model_name(device.pid).to_owned()
    } else {
        device.product.trim().to_owned()
    };
    match level {
        GameSirLevel::Percent { percent, charging } => reading_with_meta(
            device.id("gamepad"),
            name,
            percent_01(i32::from(percent)),
            true,
            charging,
            BatterySource::GamepadHid,
            WirelessDeviceKind::Gamepad,
            None,
        ),
        GameSirLevel::ChargingUnknown => reading_unknown_charging(
            device.id("gamepad"),
            name,
            BatterySource::GamepadHid,
            WirelessDeviceKind::Gamepad,
        ),
    }
}

fn probe_gamesir_device_with_io<I: GameSirIo>(
    device: &HidDevice,
    proto: GameSirProtocol,
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<WirelessReading> {
    let mut buf = vec![0u8; usize::from(device.input_len).max(65)];
    let level = match proto {
        GameSirProtocol::Report12 { cmd } => {
            let req = build_report12_request(cmd, usize::from(device.output_len));
            if !io.write_output(&req, remaining_budget_ms(budget, 100).max(50)) {
                return None;
            }
            let mut found = None;
            for _ in 0..16 {
                if budget.expired(cancel) {
                    break;
                }
                let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 50).max(50))
                else {
                    break;
                };
                if let Some((percent, charging)) = parse_report12_reply(&buf[..n]) {
                    found = Some(GameSirLevel::Percent { percent, charging });
                    break;
                }
            }
            found?
        }
        GameSirProtocol::Nova { encoding } => {
            let req = build_nova_request();
            if !io.write_output(&req, remaining_budget_ms(budget, 120).max(50)) {
                return None;
            }
            let mut found = None;
            for _ in 0..6 {
                if budget.expired(cancel) {
                    break;
                }
                let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50))
                else {
                    break;
                };
                if let Some(lvl) = parse_nova_reply(&buf[..n], encoding) {
                    found = Some(lvl);
                    break;
                }
            }
            found?
        }
        GameSirProtocol::Cyclone3N3s => {
            let req = build_cyclone3_request();
            if !io.write_output(&req, remaining_budget_ms(budget, 120).max(50)) {
                return None;
            }
            let mut found = None;
            for _ in 0..6 {
                if budget.expired(cancel) {
                    break;
                }
                let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50))
                else {
                    break;
                };
                if let Some((percent, charging)) = parse_cyclone3_reply(&buf[..n]) {
                    found = Some(GameSirLevel::Percent { percent, charging });
                    break;
                }
            }
            found?
        }
        GameSirProtocol::SapJoy => {
            let req = build_sapjoy_request();
            if !io.write_output(&req, remaining_budget_ms(budget, 120).max(50)) {
                return None;
            }
            let mut found = None;
            for _ in 0..6 {
                if budget.expired(cancel) {
                    break;
                }
                let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 120).max(50))
                else {
                    break;
                };
                if let Some(lvl) = parse_sapjoy_reply(&buf[..n]) {
                    found = Some(lvl);
                    break;
                }
            }
            found?
        }
    };
    Some(level_to_reading(device, level))
}

pub(crate) fn probe_gamesir(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if policy.listen_only {
        return Vec::new();
    }
    let has_any = devices.iter().any(|d| {
        !policy.is_vid_disabled(d.vid, &d.product)
            && match_gamesir_collection(d, Some(devices)).is_some()
    });
    if !has_any {
        return Vec::new();
    }

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if policy.is_vid_disabled(device.vid, &device.product) || seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(proto) = match_gamesir_collection(device, Some(devices)) else {
            continue;
        };
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let mut io = HidGameSirIo { session };
        if let Some(reading) = probe_gamesir_device_with_io(device, proto, &mut io, cancel, budget)
        {
            seen.insert(device.id("hid"));
            result.push(reading);
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if device.vid != GAMESIR_VID {
        return;
    }
    let res = if !is_gamesir_hid_pid(device.pid) {
        Err("pid")
    } else {
        match match_gamesir_collection(device, None) {
            Some(GameSirProtocol::Report12 { .. }) => Ok("report12"),
            Some(GameSirProtocol::Nova { .. }) => Ok("nova_0101"),
            Some(GameSirProtocol::Cyclone3N3s) => Ok("cyclone3_n3s"),
            Some(GameSirProtocol::SapJoy) => Ok("sapjoy"),
            None => Err("usage_page_product_or_length"),
        }
    };
    probe("GameSir", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gamesir_wire_52_vectors_report12_nova_cyclone3_sapjoy_and_ble() {
        // Report 0x12 per-PID command mapping (wire §5.2)
        assert_eq!(gamesir_report12_cmd(0x1035), Some(0xF2));
        assert_eq!(gamesir_report12_cmd(0x10C6), Some(0xF2));
        assert_eq!(gamesir_report12_cmd(0x100B), Some(0x03));
        assert_eq!(gamesir_report12_cmd(0x10B9), Some(0x0B));
        assert_eq!(gamesir_report12_cmd(0x10FE), Some(0x0B));

        // Report 0x12 vector: 12 00 ... [35]=01 [36]=5E -> 94%, charging=true
        let mut r12 = [0u8; 64];
        r12[0] = 0x12;
        r12[35] = 0x01;
        r12[36] = 0x5E;
        assert_eq!(parse_report12_reply(&r12), Some((94, true)));
        // Unpaired dongle zero payload / >100 / wrong ID / short rejected
        r12[35] = 0;
        r12[36] = 0;
        assert_eq!(parse_report12_reply(&r12), None);
        r12[36] = 101;
        assert_eq!(parse_report12_reply(&r12), None);
        assert_eq!(parse_report12_reply(&r12[..36]), None);

        // Nova 1098 plain & 10BD auto-dispatch vectors
        let mut nova = [0u8; 64];
        nova[0] = 0x01;
        nova[2..7].copy_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55]);
        nova[18] = 0xFF;
        assert_eq!(
            parse_nova_reply(&nova, NovaEncoding::Plain),
            Some(GameSirLevel::ChargingUnknown)
        );
        assert_eq!(
            parse_nova_reply(&nova, NovaEncoding::Auto),
            Some(GameSirLevel::ChargingUnknown)
        );
        nova[18] = 0x48;
        assert_eq!(
            parse_nova_reply(&nova, NovaEncoding::Plain),
            Some(GameSirLevel::Percent {
                percent: 72,
                charging: false
            })
        );
        // 10BD auto-dispatch bit7 charging (0x80 | 65 = 0xC1)
        nova[18] = 0xC1;
        assert_eq!(
            parse_nova_reply(&nova, NovaEncoding::Auto),
            Some(GameSirLevel::Percent {
                percent: 65,
                charging: true
            })
        );
        // Zero MAC rejected (offline)
        nova[2..7].fill(0);
        assert_eq!(parse_nova_reply(&nova, NovaEncoding::Auto), None);

        // Cyclone 3 / N3S
        let mut c3 = [0u8; 64];
        c3[0..3].copy_from_slice(&[0x20, 0x00, 0x23]);
        c3[21] = 80;
        c3[22] = 1;
        assert_eq!(parse_cyclone3_reply(&c3), Some((80, true)));
        c3[21] = 101;
        assert_eq!(parse_cyclone3_reply(&c3), None);

        // SAPJoy vector + Wire §5.2 length check (r[1] >= 14 && r[1] + 1 <= r.len)
        let mut sj = [0u8; 64];
        sj[..15].copy_from_slice(&[
            0x06, 0x0E, 0x0A, 0x01, 0x00, 0x00, 0x00, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x60,
            0x00,
        ]);
        assert_eq!(
            parse_sapjoy_reply(&sj),
            Some(GameSirLevel::Percent {
                percent: 96,
                charging: false
            })
        );
        sj[13] = 0xFF;
        assert_eq!(parse_sapjoy_reply(&sj), Some(GameSirLevel::ChargingUnknown));
        // Declared length exceeds buffer or < 14 rejected
        sj[1] = 13;
        assert_eq!(parse_sapjoy_reply(&sj), None);
        sj[1] = 64; // 64 + 1 = 65 > 64 -> reject
        assert_eq!(parse_sapjoy_reply(&sj), None);

        // Cyclone Pro BLE packet vector: C9 <18 bytes> 4A -> 74%, charging=false
        let mut ble = [0u8; 20];
        ble[0] = 0xC9;
        ble[19] = 0x4A;
        assert_eq!(
            parse_cyclone_pro_ble_packet(&ble),
            Some(GameSirLevel::Percent {
                percent: 74,
                charging: false
            })
        );
        ble[19] = 0xFF;
        assert_eq!(
            parse_cyclone_pro_ble_packet(&ble),
            Some(GameSirLevel::ChargingUnknown)
        );
    }
}
