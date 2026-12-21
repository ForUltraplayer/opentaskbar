//! Machenike wireless mice (`248A:FF4C/FF4E` L7 Mix/Arctic, `372E:101F/1020/104F` L9 X1 8K).
//!
//! Implements wire specification §4.22 (5 `implement` entries):
//! 1. L7 Mix / L7 Arctic (`248A:FF4C` rx iface 1, `248A:FF4E` cable iface 2):
//!    `0x008C:0x0001, In==33, Out==33`, Feature `0x51` (21B), product contains `"L7"`.
//! 2. L9 X1 8K (`372E:101F` rx, `1020`/`104F` cables): BeiYing Feature `0x03` (`royal_kludge`).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::royal_kludge::query_beiying_feature3;
use crate::wireless_battery::vendors::phase2::{path_matches_interface, sleep_capped};
use crate::wireless_battery::vendors::*;

pub const MACHENIKE_L7_VID: u16 = 0x248A;
pub const MACHENIKE_L7_RX_PID: u16 = 0xFF4C;
pub const MACHENIKE_L7_CABLE_PID: u16 = 0xFF4E;
pub const MACHENIKE_L9_VID: u16 = 0x372E;
pub const MACHENIKE_L9_RX_PID: u16 = 0x101F;
pub const MACHENIKE_L9_CABLE_PIDS: &[u16] = &[0x1020, 0x104F];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MachenikeProtocol {
    L7Feature51 { is_cable: bool },
    L9BeiYing { is_cable: bool },
}

pub fn is_machenike_reserved_device(device: &HidDevice) -> bool {
    (device.vid == MACHENIKE_L7_VID
        && matches!(device.pid, MACHENIKE_L7_RX_PID | MACHENIKE_L7_CABLE_PID))
        || (device.vid == MACHENIKE_L9_VID
            && (device.pid == MACHENIKE_L9_RX_PID || MACHENIKE_L9_CABLE_PIDS.contains(&device.pid)))
}

pub fn match_machenike_collection(device: &HidDevice) -> Option<MachenikeProtocol> {
    if device.vid == MACHENIKE_L7_VID
        && matches!(device.pid, MACHENIKE_L7_RX_PID | MACHENIKE_L7_CABLE_PID)
    {
        let is_cable = device.pid == MACHENIKE_L7_CABLE_PID;
        let expected_iface = if is_cable { 2 } else { 1 };
        let prod_ok =
            device.product.trim().is_empty() || device.product.to_ascii_lowercase().contains("l7");
        if prod_ok
            && device.usage_page == 0x008C
            && device.usage == 0x0001
            && device.input_len == 33
            && device.output_len == 33
            && device.feature_len >= 21
            && path_matches_interface(&device.path, expected_iface)
        {
            return Some(MachenikeProtocol::L7Feature51 { is_cable });
        }
        return None;
    }

    if device.vid == MACHENIKE_L9_VID
        && (device.pid == MACHENIKE_L9_RX_PID || MACHENIKE_L9_CABLE_PIDS.contains(&device.pid))
        && device.usage_page == 0xFF00
        && device.usage == 0x0001
        && device.feature_len >= 64
    {
        return Some(MachenikeProtocol::L9BeiYing {
            is_cable: device.pid != MACHENIKE_L9_RX_PID,
        });
    }

    None
}

pub fn build_l7_feature_request(feat_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; feat_len.max(21)];
    req[0] = 0x51;
    req[1] = 0x06;
    req
}

/// Parses Machenike L7 Feature `0x51` reply:
/// `r[0..2] == [0x51, 0x06] && r[4..8] == [0x8A, 0x24, 0x4E, 0xFF] && (r[10] & 7) == (!is_cable)`,
/// wireless linked when `(r[10] & 8) != 0`, `r[11] <= 100`, `charging = r[12] == 1`.
pub fn parse_l7_feature_reply(raw: &[u8], is_cable: bool) -> Option<(u8, bool)> {
    if raw.len() < 13
        || raw[0] != 0x51
        || raw[1] != 0x06
        || raw[4..8] != [0x8A, 0x24, 0x4E, 0xFF]
        || (raw[10] & 0x07) != u8::from(!is_cable)
        || raw[11] > 100
    {
        return None;
    }
    if !is_cable && (raw[10] & 0x08) == 0 {
        return None;
    }
    Some((raw[11], raw[12] == 1))
}

pub(crate) fn probe_machenike(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut matched: Vec<(u8, MachenikeProtocol, &HidDevice)> = Vec::new();
    for d in devices {
        if let Some(proto) = match_machenike_collection(d) {
            let rank = match proto {
                MachenikeProtocol::L7Feature51 { is_cable: true }
                | MachenikeProtocol::L9BeiYing { is_cable: true } => 0,
                _ => 1,
            };
            matched.push((rank, proto, d));
        }
    }
    if matched.is_empty() {
        return Vec::new();
    }
    matched.sort_by_key(|&(rank, _, _)| rank);

    let mut l7_done = false;
    let mut l9_done = false;
    let mut result = Vec::new();

    for (_, proto, device) in matched {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        match proto {
            MachenikeProtocol::L7Feature51 { is_cable } => {
                if l7_done {
                    seen.insert(device.id("hid"));
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, true) else {
                    continue;
                };
                let feat_len = usize::from(device.feature_len).max(21);
                let req = build_l7_feature_request(feat_len);
                if !session.set_feature(&req) {
                    continue;
                }
                let mut rep = vec![0u8; feat_len];
                for _ in 0..5 {
                    if !sleep_capped(30, budget, cancel) {
                        break;
                    }
                    rep.fill(0);
                    rep[0] = 0x51;
                    if session.get_feature(&mut rep)
                        && let Some((pct, chg)) = parse_l7_feature_reply(&rep, is_cable)
                    {
                        l7_done = true;
                        seen.insert(device.id("hid"));
                        let name = if device.product.trim().is_empty() {
                            "Machenike L7 Wireless".to_owned()
                        } else {
                            device.product.trim().to_owned()
                        };
                        result.push(reading_with_meta(
                            "machenike:248A:L7".to_owned(),
                            name,
                            percent_01(i32::from(pct)),
                            true,
                            chg,
                            BatterySource::Keyboard24gHid,
                            WirelessDeviceKind::Mouse,
                            None,
                        ));
                        break;
                    }
                }
            }
            MachenikeProtocol::L9BeiYing { is_cable } => {
                if l9_done {
                    seen.insert(device.id("hid"));
                    continue;
                }
                if let Some((pct, chg)) = query_beiying_feature3(device, is_cable, cancel, budget) {
                    l9_done = true;
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        "machenike:372E:L9X1".to_owned(),
                        "Machenike L9 X1 8K".to_owned(),
                        percent_01(i32::from(pct)),
                        true,
                        chg || is_cable,
                        BatterySource::Keyboard24gHid,
                        WirelessDeviceKind::Mouse,
                        None,
                    ));
                }
            }
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_machenike_reserved_device(device) {
        return;
    }
    let res = match match_machenike_collection(device) {
        Some(MachenikeProtocol::L7Feature51 { .. }) => Ok("machenike_l7_51"),
        Some(MachenikeProtocol::L9BeiYing { .. }) => Ok("machenike_l9_beiying"),
        None => Err("usage_page_iface_or_length"),
    };
    probe("Machenike", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machenike_spec_422_l7_vectors() {
        let mut rep = [0u8; 21];
        rep[..13].copy_from_slice(&[
            0x51, 0x06, 0x00, 0x00, 0x8A, 0x24, 0x4E, 0xFF, 0x00, 0x00, 0x09, 77, 1,
        ]);
        // Wireless (mode bit=1, linked bit=8 -> 0x09)
        assert_eq!(parse_l7_feature_reply(&rep, false), Some((77, true)));
        // Unlinked (bit 8 clear -> 0x01) -> None
        rep[10] = 0x01;
        assert_eq!(parse_l7_feature_reply(&rep, false), None);
        // Cable (mode bit=0 -> 0x00)
        rep[10] = 0x00;
        assert_eq!(parse_l7_feature_reply(&rep, true), Some((77, true)));
        // Wrong VID/PID signature -> None
        rep[4] = 0x00;
        assert_eq!(parse_l7_feature_reply(&rep, true), None);
    }
}
