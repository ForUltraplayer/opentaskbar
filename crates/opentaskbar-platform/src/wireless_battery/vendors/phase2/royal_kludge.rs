//! Royal Kludge / RK wireless mice (`2E3C` QiWang MG6 Pro & `372E` BeiYing RK M3).
//!
//! Implements wire specification §4.10 (6 `implement` entries):
//! 1. QiWang MG6 Pro (`2E3C:00A6/00E6` rx on `FF00:0001`, `00A5/00E5` cables on `FFF2:0001`, 65B)
//! 2. BeiYing Feature 3 (`372E:1019` RK M3 rx, `372E:102A` cable, `FF00:0001`, 64B Feature `0x03`).
//!    BeiYing helpers are shared with `machenike.rs` (`372E:101F/1020/104F`).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{remaining_budget_ms, sleep_capped, sum8};
use crate::wireless_battery::vendors::*;

pub const QIWANG_VID: u16 = 0x2E3C;
pub const QIWANG_RX_PIDS: &[u16] = &[0x00A6, 0x00E6];
pub const QIWANG_CABLE_PIDS: &[u16] = &[0x00A5, 0x00E5];

pub const BEIYING_VID: u16 = 0x372E;
pub const RK_M3_RX_PID: u16 = 0x1019;
pub const RK_M3_CABLE_PID: u16 = 0x102A;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoyalKludgeProtocol {
    QiWangMg6 { is_cable: bool },
    BeiYingM3 { is_cable: bool },
}

pub fn is_rk_reserved_device(device: &HidDevice) -> bool {
    (device.vid == QIWANG_VID
        && (QIWANG_RX_PIDS.contains(&device.pid) || QIWANG_CABLE_PIDS.contains(&device.pid)))
        || (device.vid == BEIYING_VID && matches!(device.pid, RK_M3_RX_PID | RK_M3_CABLE_PID))
}

pub fn match_rk_collection(device: &HidDevice) -> Option<RoyalKludgeProtocol> {
    if device.vid == QIWANG_VID && device.input_len == 65 && device.output_len == 65 {
        if QIWANG_RX_PIDS.contains(&device.pid)
            && device.usage_page == 0xFF00
            && device.usage == 0x0001
        {
            return Some(RoyalKludgeProtocol::QiWangMg6 { is_cable: false });
        }
        if QIWANG_CABLE_PIDS.contains(&device.pid)
            && device.usage_page == 0xFFF2
            && device.usage == 0x0001
        {
            return Some(RoyalKludgeProtocol::QiWangMg6 { is_cable: true });
        }
    }
    if device.vid == BEIYING_VID
        && matches!(device.pid, RK_M3_RX_PID | RK_M3_CABLE_PID)
        && device.usage_page == 0xFF00
        && device.usage == 0x0001
        && device.feature_len >= 64
    {
        return Some(RoyalKludgeProtocol::BeiYingM3 {
            is_cable: device.pid == RK_M3_CABLE_PID,
        });
    }
    None
}

// ---------------------------------------------------------------------------
// Pure builders & parsers
// ---------------------------------------------------------------------------

pub fn build_qiwang_request() -> [u8; 65] {
    let mut req = [0u8; 65];
    req[..5].copy_from_slice(&[0x00, 0x01, 0x01, 0x02, 0x01]);
    req
}

/// Parses QiWang MG6 Pro reply (ID stripped):
/// `(r[0] & 0x1F) == 1 && (r[1] & 0x0F) == 1 && r[2] == 2`, `(r[3] & 0x10) != 0` online,
/// `mv = LE16(r[4..6])` in `3000..=4500`, `percent = LE16(r[6..8]) <= 100`, `chg = r[10] != 0 || is_cable`.
pub fn parse_qiwang_reply(raw: &[u8], is_cable: bool) -> Option<(u8, bool)> {
    let r = if raw.len() == 65 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 11
        || (r[0] & 0x1F) != 0x01
        || (r[1] & 0x0F) != 0x01
        || r[2] != 0x02
        || (r[3] & 0x10) == 0
    {
        return None;
    }
    let mv = u16::from_le_bytes([r[4], r[5]]);
    let pct = u16::from_le_bytes([r[6], r[7]]);
    if !(3000..=4500).contains(&mv) || pct > 100 {
        return None;
    }
    Some((pct as u8, r[10] != 0 || is_cable))
}

pub fn build_beiying_link_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0x03;
    req[2] = 0x50;
    req[5] = 0x47;
    req[1] = sum8(&req[2..]); // 0x97
    req
}

pub fn build_beiying_battery_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0x03;
    req[2] = 0x50;
    req[4] = 0x02;
    req[5] = 0x4F;
    req[6] = 0x81;
    req[1] = sum8(&req[2..]); // 0x22
    req
}

pub fn parse_beiying_link_reply(raw: &[u8]) -> Option<bool> {
    if raw.len() < 7 || raw[0] != 0x03 || raw[2] != 0x00 {
        return None;
    }
    Some(raw[6] == 1)
}

pub fn parse_beiying_battery_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 7 || raw[0] != 0x03 || raw[2] != 0x00 {
        return None;
    }
    let pct = raw[6] & 0x7F;
    if pct > 100 {
        return None;
    }
    Some((pct, (raw[6] & 0x80) != 0))
}

pub(crate) fn query_beiying_feature3(
    device: &HidDevice,
    is_cable: bool,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<(u8, bool)> {
    let session = HidSession::open(&device.path, true)?;
    let feat_len = usize::from(device.feature_len).max(64);
    let mut rep = vec![0u8; feat_len];

    if !is_cable {
        let mut link_req = vec![0u8; feat_len];
        link_req[..64].copy_from_slice(&build_beiying_link_request());
        if !session.set_feature(&link_req) {
            return None;
        }
        if !sleep_capped(20, budget, cancel) {
            return None;
        }
        rep.fill(0);
        rep[0] = 0x03;
        if !session.get_feature(&mut rep) || parse_beiying_link_reply(&rep) != Some(true) {
            return None;
        }
    }

    let mut bat_req = vec![0u8; feat_len];
    bat_req[..64].copy_from_slice(&build_beiying_battery_request());
    if !session.set_feature(&bat_req) || !sleep_capped(20, budget, cancel) {
        return None;
    }
    rep.fill(0);
    rep[0] = 0x03;
    if session.get_feature(&mut rep) {
        parse_beiying_battery_reply(&rep)
    } else {
        None
    }
}

pub(crate) fn probe_royal_kludge(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut matched: Vec<(u8, RoyalKludgeProtocol, &HidDevice)> = Vec::new();
    for d in devices {
        if let Some(proto) = match_rk_collection(d) {
            let rank = match proto {
                RoyalKludgeProtocol::QiWangMg6 { is_cable: true }
                | RoyalKludgeProtocol::BeiYingM3 { is_cable: true } => 0,
                _ => 1,
            };
            matched.push((rank, proto, d));
        }
    }
    if matched.is_empty() {
        return Vec::new();
    }
    matched.sort_by_key(|&(rank, _, _)| rank);

    let mut qiwang_done = false;
    let mut m3_done = false;
    let mut result = Vec::new();

    for (_, proto, device) in matched {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        match proto {
            RoyalKludgeProtocol::QiWangMg6 { is_cable } => {
                if qiwang_done {
                    seen.insert(device.id("hid"));
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_qiwang_request();
                let mut buf = [0u8; 65];
                for _ in 0..3 {
                    if budget.expired(cancel) {
                        break;
                    }
                    if let Some(n) = session.transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 200).max(50),
                        |p| parse_qiwang_reply(p, is_cable).is_some(),
                        cancel,
                    ) && let Some((pct, chg)) = parse_qiwang_reply(&buf[..n], is_cable)
                    {
                        qiwang_done = true;
                        seen.insert(device.id("hid"));
                        result.push(reading_with_meta(
                            "rk:2E3C:MG6PRO".to_owned(),
                            "Royal Kludge MG6 Pro".to_owned(),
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
            RoyalKludgeProtocol::BeiYingM3 { is_cable } => {
                if m3_done {
                    seen.insert(device.id("hid"));
                    continue;
                }
                if let Some((pct, chg)) = query_beiying_feature3(device, is_cable, cancel, budget) {
                    m3_done = true;
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        "rk:372E:RKM3".to_owned(),
                        "Royal Kludge M3".to_owned(),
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
    if !is_rk_reserved_device(device) {
        return;
    }
    let res = match match_rk_collection(device) {
        Some(RoyalKludgeProtocol::QiWangMg6 { .. }) => Ok("qiwang_mg6"),
        Some(RoyalKludgeProtocol::BeiYingM3 { .. }) => Ok("beiying_feat3"),
        None => Err("usage_page_or_length"),
    };
    probe("RoyalKludge", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn royal_kludge_spec_410_qiwang_and_beiying_vectors() {
        // QiWang vector: 01 01 02 11 A0 0F 50 00 00 00 01 -> 80%, 4000 mV, charging=true
        let qw = [
            0x01, 0x01, 0x02, 0x11, 0xA0, 0x0F, 0x50, 0x00, 0x00, 0x00, 0x01,
        ];
        assert_eq!(parse_qiwang_reply(&qw, false), Some((80, true)));
        // Asleep (bit 4 of r[3] == 0) -> None
        let mut qw_sleep = qw;
        qw_sleep[3] = 0x01;
        assert_eq!(parse_qiwang_reply(&qw_sleep, false), None);

        // BeiYing Feature 3 vectors
        let link_req = build_beiying_link_request();
        assert_eq!(&link_req[..7], &[0x03, 0x97, 0x50, 0x00, 0x00, 0x47, 0x00]);
        let bat_req = build_beiying_battery_request();
        assert_eq!(&bat_req[..7], &[0x03, 0x22, 0x50, 0x00, 0x02, 0x4F, 0x81]);
        assert_eq!(
            parse_beiying_battery_reply(&[0x03, 0x00, 0x00, 0x01, 0x00, 0x00, 0xD2]),
            Some((82, true))
        );
        assert_eq!(
            parse_beiying_link_reply(&[0x03, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01]),
            Some(true)
        );
        assert_eq!(
            parse_beiying_link_reply(&[0x03, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00]),
            Some(false)
        );
    }
}
