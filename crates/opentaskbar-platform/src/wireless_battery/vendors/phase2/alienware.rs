//! Alienware wireless keyboard and mouse (`413C:211D` Pro Keyboard, `0461:4EC0/4E9D` AW610M).
//!
//! Implements wire specification §4.24 (3 `implement` entries; AW920H `413C:A515` headset excluded):
//! 1. Pro Wireless Gaming Keyboard (`413C:211D`): `iface 1, FF00:0001`, 65B `SetFeature([00, 0E, A1])`
//!    -> input `0E A1 <pct 1..=100> <04=chg>`.
//! 2. AW610M Mouse (`0461:4EC0` rx, `0461:4E9D` cable): `FF00:0001`, 65B `[00, C0, 0A]` (retry on `r[2]==3`)
//!    -> `C0 0A 04 ... [6]=chg [10]=pct (1..=100)`. Cable polled first.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const ALIENWARE_KB_VID: u16 = 0x413C;
pub const ALIENWARE_PRO_KB_PID: u16 = 0x211D;
pub const ALIENWARE_MOUSE_VID: u16 = 0x0461;
pub const ALIENWARE_AW610M_RX_PID: u16 = 0x4EC0;
pub const ALIENWARE_AW610M_CABLE_PID: u16 = 0x4E9D;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlienwareProtocol {
    ProKeyboard,
    Aw610mMouse { is_cable: bool },
}

pub fn is_alienware_reserved_device(device: &HidDevice) -> bool {
    (device.vid == ALIENWARE_KB_VID && device.pid == ALIENWARE_PRO_KB_PID)
        || (device.vid == ALIENWARE_MOUSE_VID
            && matches!(
                device.pid,
                ALIENWARE_AW610M_RX_PID | ALIENWARE_AW610M_CABLE_PID
            ))
}

pub fn match_alienware_collection(device: &HidDevice) -> Option<AlienwareProtocol> {
    if device.vid == ALIENWARE_KB_VID
        && device.pid == ALIENWARE_PRO_KB_PID
        && device.usage_page == 0xFF00
        && device.usage == 0x0001
        && device.feature_len == 65
        && device.input_len == 65
        && path_matches_interface(&device.path, 1)
    {
        return Some(AlienwareProtocol::ProKeyboard);
    }
    if device.vid == ALIENWARE_MOUSE_VID
        && matches!(
            device.pid,
            ALIENWARE_AW610M_RX_PID | ALIENWARE_AW610M_CABLE_PID
        )
        && device.usage_page == 0xFF00
        && device.usage == 0x0001
        && device.input_len == 65
        && device.output_len == 65
    {
        return Some(AlienwareProtocol::Aw610mMouse {
            is_cable: device.pid == ALIENWARE_AW610M_CABLE_PID,
        });
    }
    None
}

pub fn build_pro_kb_feature_request() -> [u8; 65] {
    let mut req = [0u8; 65];
    req[1] = 0x0E;
    req[2] = 0xA1;
    req
}

pub fn parse_pro_kb_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let r = if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0x0E {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 3 || r[0] != 0x0E || r[1] != 0xA1 || !(1..=100).contains(&r[2]) {
        return None;
    }
    let chg = r.len() >= 4 && r[3] == 0x04;
    Some((r[2], chg))
}

pub fn build_aw610m_request() -> [u8; 65] {
    let mut req = [0u8; 65];
    req[1] = 0xC0;
    req[2] = 0x0A;
    req
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aw610mReply {
    Battery(u8, bool),
    Retry,
}

pub fn parse_aw610m_reply(raw: &[u8]) -> Option<Aw610mReply> {
    let r = if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0xC0 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 3 || r[0] != 0xC0 || r[1] != 0x0A {
        return None;
    }
    if r[2] == 0x03 {
        return Some(Aw610mReply::Retry);
    }
    if r.len() < 11 || r[2] != 0x04 || r[6] > 1 || !(1..=100).contains(&r[10]) {
        return None;
    }
    Some(Aw610mReply::Battery(r[10], r[6] == 1))
}

pub(crate) fn probe_alienware(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut matched: Vec<(u8, AlienwareProtocol, &HidDevice)> = Vec::new();
    for d in devices {
        if let Some(proto) = match_alienware_collection(d) {
            let rank = u8::from(!matches!(
                proto,
                AlienwareProtocol::Aw610mMouse { is_cable: true }
            ));
            matched.push((rank, proto, d));
        }
    }
    if matched.is_empty() {
        return Vec::new();
    }
    matched.sort_by_key(|&(rank, _, _)| rank);

    let mut aw610m_done = false;
    let mut result = Vec::new();

    for (_, proto, device) in matched {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        match proto {
            AlienwareProtocol::ProKeyboard => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_pro_kb_feature_request();
                if !session.set_feature(&req) {
                    continue;
                }
                let mut buf = [0u8; 65];
                for _ in 0..6 {
                    if budget.expired(cancel) {
                        break;
                    }
                    let Some(n) =
                        session.read_report(&mut buf, remaining_budget_ms(budget, 120).max(50))
                    else {
                        break;
                    };
                    if let Some((pct, chg)) = parse_pro_kb_reply(&buf[..n]) {
                        seen.insert(device.id("hid"));
                        let name = if device.product.trim().is_empty() {
                            "Alienware Pro Wireless Keyboard".to_owned()
                        } else {
                            device.product.trim().to_owned()
                        };
                        result.push(reading_with_meta(
                            device.id("kbd24g"),
                            name,
                            percent_01(i32::from(pct)),
                            true,
                            chg,
                            BatterySource::Keyboard24gHid,
                            WirelessDeviceKind::Keyboard,
                            None,
                        ));
                        break;
                    }
                }
            }
            AlienwareProtocol::Aw610mMouse { .. } => {
                if aw610m_done {
                    seen.insert(device.id("hid"));
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_aw610m_request();
                let mut buf = [0u8; 65];
                for _ in 0..3 {
                    if budget.expired(cancel) {
                        break;
                    }
                    let Some(n) = session.transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 220).max(50),
                        |p| parse_aw610m_reply(p).is_some(),
                        cancel,
                    ) else {
                        break;
                    };
                    match parse_aw610m_reply(&buf[..n]) {
                        Some(Aw610mReply::Battery(pct, chg)) => {
                            aw610m_done = true;
                            seen.insert(device.id("hid"));
                            result.push(reading_with_meta(
                                "alienware:0461:AW610M".to_owned(),
                                "Alienware AW610M".to_owned(),
                                percent_01(i32::from(pct)),
                                true,
                                chg,
                                BatterySource::Keyboard24gHid,
                                WirelessDeviceKind::Mouse,
                                None,
                            ));
                            break;
                        }
                        Some(Aw610mReply::Retry) => {}
                        None => break,
                    }
                }
            }
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_alienware_reserved_device(device) {
        return;
    }
    let res = match match_alienware_collection(device) {
        Some(AlienwareProtocol::ProKeyboard) => Ok("alienware_pro_kb"),
        Some(AlienwareProtocol::Aw610mMouse { .. }) => Ok("alienware_aw610m"),
        None => Err("usage_page_iface_or_length"),
    };
    probe("Alienware", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alienware_spec_424_vectors() {
        // 413C:211D reply 0E A1 25 04 -> 37%, charging=true
        assert_eq!(
            parse_pro_kb_reply(&[0x0E, 0xA1, 0x25, 0x04]),
            Some((37, true))
        );
        assert_eq!(
            parse_pro_kb_reply(&[0x00, 0x0E, 0xA1, 0x25, 0x00]),
            Some((37, false))
        );
        assert_eq!(parse_pro_kb_reply(&[0x0E, 0xA1, 0x00, 0x04]), None);

        // AW610M reply 00 C0 0A 04 00 01 46 01 00 E2 02 43 -> 67%, charging=true
        let aw = [
            0x00, 0xC0, 0x0A, 0x04, 0x00, 0x01, 0x46, 0x01, 0x00, 0xE2, 0x02, 0x43,
        ];
        assert_eq!(
            parse_aw610m_reply(&aw),
            Some(Aw610mReply::Battery(67, true))
        );
        assert_eq!(
            parse_aw610m_reply(&[0x00, 0xC0, 0x0A, 0x03]),
            Some(Aw610mReply::Retry)
        );
    }
}
