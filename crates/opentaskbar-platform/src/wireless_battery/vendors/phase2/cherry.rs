//! CHERRY keyboards and XTRFY wireless mice (`VID 0x046A`).
//!
//! Implements wire specification §4.14 (14 `implement` entries):
//! 1. Sum16-LE `03 00 00 55` keyboards (`FF1C:0092`, 64B report `0x04`):
//!    `00E3/00EA` (MX 3.0S), `01CF` (Pokemon), `01B2/01B7` (MX-LP 2.1), `01C3` (MX 8.2 Xaga),
//!    `01DA/01DB` (MX 8.3), `01E4` (PIXIU 75)
//! 2. MX 2.0S Sum16-LE `06` keyboards (`FF1C:0092`, 64B report `0x04`): `01AC`, `01E0/01DE` (iface 1)
//! 3. CHERRY XTRFY M50 Wireless (`046A:01D3`, `FFA0:0002`, 64B `A0 02` -> `A1 02 ... 02 25 <pct>`)
//! 4. CHERRY XTRFY CompX (`046A:0330`, `FF02:0002`, 17B `08 04 ... 49`).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const CHERRY_VID: u16 = 0x046A;

pub const CHERRY_SUM16_03_CABLE_PIDS: &[u16] = &[0x00E3, 0x01B2, 0x01DA];
pub const CHERRY_SUM16_03_RX_PIDS: &[u16] = &[
    0x00EA, 0x00EC, 0x01CF, 0x01B7, 0x01C3, 0x01DB, 0x01E4, 0x01E8,
];
pub const CHERRY_MX20S_CABLE_PID: u16 = 0x01DE;
pub const CHERRY_MX20S_RX_PIDS: &[u16] = &[0x01AC, 0x01E0];
pub const CHERRY_XTRFY_M50_PID: u16 = 0x01D3;
pub const CHERRY_XTRFY_COMPX_PID: u16 = 0x0330;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CherryProtocol {
    Sum16_03 { is_cable: bool },
    Mx20s06 { is_cable: bool },
    XtrfyM50,
    XtrfyCompX17,
}

pub fn is_cherry_supported_pid(pid: u16) -> bool {
    CHERRY_SUM16_03_CABLE_PIDS.contains(&pid)
        || CHERRY_SUM16_03_RX_PIDS.contains(&pid)
        || pid == CHERRY_MX20S_CABLE_PID
        || CHERRY_MX20S_RX_PIDS.contains(&pid)
        || matches!(pid, CHERRY_XTRFY_M50_PID | CHERRY_XTRFY_COMPX_PID)
}

pub fn is_cherry_reserved_device(device: &HidDevice) -> bool {
    device.vid == CHERRY_VID && is_cherry_supported_pid(device.pid)
}

pub fn match_cherry_collection(device: &HidDevice) -> Option<CherryProtocol> {
    if device.vid != CHERRY_VID || !is_cherry_supported_pid(device.pid) {
        return None;
    }

    if device.usage_page == 0xFF1C
        && device.usage == 0x0092
        && device.input_len == 64
        && device.output_len == 64
    {
        if CHERRY_SUM16_03_CABLE_PIDS.contains(&device.pid) {
            return Some(CherryProtocol::Sum16_03 { is_cable: true });
        }
        if CHERRY_SUM16_03_RX_PIDS.contains(&device.pid) {
            return Some(CherryProtocol::Sum16_03 { is_cable: false });
        }
        if device.pid == CHERRY_MX20S_CABLE_PID && path_matches_interface(&device.path, 1) {
            return Some(CherryProtocol::Mx20s06 { is_cable: true });
        }
        if device.pid == 0x01E0 && path_matches_interface(&device.path, 1) {
            return Some(CherryProtocol::Mx20s06 { is_cable: false });
        }
        if device.pid == 0x01AC {
            return Some(CherryProtocol::Mx20s06 { is_cable: false });
        }
    }

    if device.pid == CHERRY_XTRFY_M50_PID
        && device.usage_page == 0xFFA0
        && device.usage == 0x0002
        && device.input_len == 64
        && device.output_len == 64
    {
        return Some(CherryProtocol::XtrfyM50);
    }

    if device.pid == CHERRY_XTRFY_COMPX_PID
        && device.usage_page == 0xFF02
        && device.usage == 0x0002
        && usize::from(device.input_len) == COMPX_REPORT_LEN
        && usize::from(device.output_len) == COMPX_REPORT_LEN
    {
        return Some(CherryProtocol::XtrfyCompX17);
    }

    None
}

fn cherry_pair_key(pid: u16) -> Option<&'static str> {
    match pid {
        0x00E3 | 0x00EA => Some("cherry:046A:MX30S"),
        0x01B2 | 0x01B7 => Some("cherry:046A:MXLP21"),
        0x01DA | 0x01DB => Some("cherry:046A:MX83"),
        0x01DE | 0x01E0 => Some("cherry:046A:MX20SPRO"),
        _ => None,
    }
}

pub fn build_cherry_03_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[..8].copy_from_slice(&[0x04, 0x72, 0x00, 0x1A, 0x03, 0x00, 0x00, 0x55]);
    req
}

pub fn parse_cherry_03_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let req = build_cherry_03_request();
    if raw.len() < 10 || raw[0] != 0x04 || raw[3] != 0x1A || raw[..10] == req[..10] || raw[8] > 100
    {
        return None;
    }
    Some((raw[8], raw[9] != 0))
}

pub fn build_cherry_mx20s_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[..5].copy_from_slice(&[0x04, 0x20, 0x00, 0x1A, 0x06]);
    req
}

pub fn parse_cherry_mx20s_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 10
        || raw[0..7] != [0x04, 0x20, 0x00, 0x1A, 0x06, 0x00, 0x00]
        || !(1..=100).contains(&raw[8])
        || raw[9] > 2
    {
        return None;
    }
    Some((raw[8], raw[9] != 0))
}

pub fn build_xtrfy_m50_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0xA0;
    req[1] = 0x02;
    req
}

pub fn parse_xtrfy_m50_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() < 23
        || raw[0..2] != [0xA1, 0x02]
        || raw[20..22] != [0x02, 0x25]
        || !(1..=100).contains(&raw[22])
    {
        return None;
    }
    Some(raw[22])
}

pub(crate) fn probe_cherry(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut matched: Vec<(u8, CherryProtocol, &HidDevice)> = Vec::new();
    for d in devices {
        if let Some(proto) = match_cherry_collection(d) {
            let rank = match proto {
                CherryProtocol::Sum16_03 { is_cable: true }
                | CherryProtocol::Mx20s06 { is_cable: true } => 0,
                _ => 1,
            };
            matched.push((rank, proto, d));
        }
    }
    if matched.is_empty() {
        return Vec::new();
    }
    matched.sort_by_key(|&(rank, _, _)| rank);

    let mut answered_pairs: HashSet<&'static str> = HashSet::new();
    let mut result = Vec::new();

    for (_, proto, device) in matched {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        if let Some(pk) = cherry_pair_key(device.pid)
            && answered_pairs.contains(pk)
        {
            seen.insert(device.id("hid"));
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };

        let (kind, parsed) = match proto {
            CherryProtocol::Sum16_03 { .. } => {
                let req = build_cherry_03_request();
                let mut buf = [0u8; 64];
                let mut found = None;
                for _ in 0..2 {
                    if budget.expired(cancel) {
                        break;
                    }
                    if let Some(n) = session.transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 220).max(50),
                        |p| parse_cherry_03_reply(p).is_some(),
                        cancel,
                    ) && let Some(v) = parse_cherry_03_reply(&buf[..n])
                    {
                        found = Some(v);
                        break;
                    }
                }
                (WirelessDeviceKind::Keyboard, found)
            }
            CherryProtocol::Mx20s06 { .. } => {
                let req = build_cherry_mx20s_request();
                let mut buf = [0u8; 64];
                let found = session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 280).max(50),
                        |p| parse_cherry_mx20s_reply(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_cherry_mx20s_reply(&buf[..n]));
                (WirelessDeviceKind::Keyboard, found)
            }
            CherryProtocol::XtrfyM50 => {
                let req = build_xtrfy_m50_request();
                let mut buf = [0u8; 64];
                let found = session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 250).max(50),
                        |p| parse_xtrfy_m50_reply(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_xtrfy_m50_reply(&buf[..n]))
                    .map(|pct| (pct, false));
                (WirelessDeviceKind::Mouse, found)
            }
            CherryProtocol::XtrfyCompX17 => {
                let req = build_compx_request();
                let mut buf = [0u8; COMPX_REPORT_LEN];
                let id = device.id("kbd24g");
                let name = if device.product.trim().is_empty() {
                    "CHERRY XTRFY Wireless Mouse"
                } else {
                    device.product.trim()
                };
                let found = session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| parse_compx17(p, &id, name).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_compx17(&buf[..n], &id, name))
                    .map(|r| (r.level.clamp(0, 100) as u8, r.charging));
                (WirelessDeviceKind::Mouse, found)
            }
        };

        if let Some((pct, chg)) = parsed {
            seen.insert(device.id("hid"));
            let id = if let Some(pk) = cherry_pair_key(device.pid) {
                answered_pairs.insert(pk);
                pk.to_owned()
            } else {
                device.id("kbd24g")
            };
            let name = if device.product.trim().is_empty() {
                if kind == WirelessDeviceKind::Mouse {
                    "CHERRY XTRFY Wireless Mouse".to_owned()
                } else {
                    "CHERRY Wireless Keyboard".to_owned()
                }
            } else {
                device.product.trim().to_owned()
            };
            result.push(reading_with_meta(
                id,
                name,
                percent_01(i32::from(pct)),
                true,
                chg,
                BatterySource::Keyboard24gHid,
                kind,
                None,
            ));
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_cherry_reserved_device(device) {
        return;
    }
    let res = match match_cherry_collection(device) {
        Some(CherryProtocol::Sum16_03 { .. }) => Ok("cherry_sum16_03"),
        Some(CherryProtocol::Mx20s06 { .. }) => Ok("cherry_mx20s_06"),
        Some(CherryProtocol::XtrfyM50) => Ok("xtrfy_m50"),
        Some(CherryProtocol::XtrfyCompX17) => Ok("xtrfy_compx17"),
        None => Err("usage_page_iface_or_length"),
    };
    probe("CHERRY", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cherry_spec_414_vectors_mx30s_mx20s_and_xtrfy_m50() {
        assert_eq!(
            &build_cherry_03_request()[..8],
            &[0x04, 0x72, 0x00, 0x1A, 0x03, 0x00, 0x00, 0x55]
        );
        assert_eq!(
            parse_cherry_03_reply(&[0x04, 0x00, 0x00, 0x1A, 0, 0, 0, 0, 88, 1]),
            Some((88, true))
        );
        assert_eq!(parse_cherry_03_reply(&build_cherry_03_request()), None);

        // MX 2.0S vector: 04 20 00 1A 06 00 00 00 41 01 -> 65%, chg
        assert_eq!(
            &build_cherry_mx20s_request()[..5],
            &[0x04, 0x20, 0x00, 0x1A, 0x06]
        );
        assert_eq!(
            parse_cherry_mx20s_reply(&[0x04, 0x20, 0x00, 0x1A, 0x06, 0x00, 0x00, 0x00, 0x41, 0x01]),
            Some((65, true))
        );
        // Asleep (r[3]==0xFF) rejected
        assert_eq!(
            parse_cherry_mx20s_reply(&[0x04, 0x20, 0x00, 0xFF, 0x06, 0x00, 0x00, 0x00, 0x41, 0x00]),
            None
        );

        // XTRFY M50 vector -> 99%
        let m50 = [
            0xA1, 0x02, 0x04, 0x01, 0x18, 0x00, 0x02, 0x11, 0x6A, 0x04, 0xD2, 0x01, 0x02, 0x13,
            0x57, 0x2B, 0x05, 0xA6, 0x82, 0xC5, 0x02, 0x25, 0x63,
        ];
        assert_eq!(parse_xtrfy_m50_reply(&m50), Some(99));
        assert_eq!(parse_xtrfy_m50_reply(&m50[..22]), None);
    }
}
