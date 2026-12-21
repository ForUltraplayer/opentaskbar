//! VGN and ATK wireless keyboards (`258A`, `391D`, `373B`).
//!
//! Implements wire specification §4.5 (28 `implement` entries, plus wire §4.5 HFD/YOGO fallback
//! on `373B:111F/1151/11FF` if SONiX `20 01` did not answer):
//! 1. BY 20B (`FF02:0002`, `In==20 && Out==20`): `258A:024F/027F/027B/01BB`, `391D:2A01/2A02`
//! 2. ATK HFD (`FF60:0061`, `out>=6, in>=11`): `373B:111E/114D/114E/1152/1231` (+ `111F/1151`)
//! 3. VGN/ATK Bytech (`FF60:0061`, `out>=64, in>=11`): `373B:1242/1244/124B/1255`,
//!    `391D:2A03/2A04/2A06/2A08/2A0A/200B/200C/201C/2015/2018`
//! 4. ATK YOGO (`FF60:0061`, `out>=33, in>=11`): `373B:1200/119C/119B` (+ `11FF`).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{
    is_user_idle_for_wake_guard, remaining_budget_ms, sleep_capped, sum8,
};
use crate::wireless_battery::vendors::*;

pub const VGN_BY_VID_PIDS: &[(u16, u16)] = &[
    (0x258A, 0x024F),
    (0x258A, 0x027F),
    (0x258A, 0x027B),
    (0x258A, 0x01BB),
    (0x391D, 0x2A01),
    (0x391D, 0x2A02),
];

pub const ATK_HFD_CABLE_PIDS: &[u16] = &[0x111E, 0x114D, 0x1231];
pub const ATK_HFD_RX_PIDS: &[u16] = &[0x114E, 0x1152, 0x111F, 0x1151];

pub const BYTECH_RX_VID_PIDS: &[(u16, u16)] = &[
    (0x373B, 0x1242),
    (0x373B, 0x1244),
    (0x373B, 0x124B),
    (0x373B, 0x1255),
    (0x391D, 0x2A03),
    (0x391D, 0x2A04),
    (0x391D, 0x2A06),
    (0x391D, 0x2A08),
    (0x391D, 0x2A0A),
];
pub const BYTECH_CABLE_VID_PIDS: &[(u16, u16)] = &[
    (0x391D, 0x200B),
    (0x391D, 0x200C),
    (0x391D, 0x201C),
    (0x391D, 0x2015),
    (0x391D, 0x2018),
];

pub const ATK_YOGO_RX_PIDS: &[u16] = &[0x1200, 0x11FF];
pub const ATK_YOGO_CABLE_PIDS: &[u16] = &[0x119C, 0x119B];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VgnAtkProtocol {
    By20,
    AtkHfd { is_cable: bool },
    Bytech { is_cable: bool },
    AtkYogo { is_cable: bool },
}

pub fn is_vgn_atk_reserved_device(device: &HidDevice) -> bool {
    VGN_BY_VID_PIDS.contains(&(device.vid, device.pid))
        || (device.vid == 0x373B
            && (ATK_HFD_CABLE_PIDS.contains(&device.pid)
                || ATK_HFD_RX_PIDS.contains(&device.pid)
                || ATK_YOGO_RX_PIDS.contains(&device.pid)
                || ATK_YOGO_CABLE_PIDS.contains(&device.pid)))
        || BYTECH_RX_VID_PIDS.contains(&(device.vid, device.pid))
        || BYTECH_CABLE_VID_PIDS.contains(&(device.vid, device.pid))
}

pub fn match_vgn_atk_collection(device: &HidDevice) -> Option<VgnAtkProtocol> {
    if VGN_BY_VID_PIDS.contains(&(device.vid, device.pid)) {
        return (device.usage_page == 0xFF02
            && device.usage == 0x0002
            && device.input_len == 20
            && device.output_len == 20)
            .then_some(VgnAtkProtocol::By20);
    }

    if device.usage_page != 0xFF60 || device.usage != 0x0061 {
        return None;
    }

    if device.vid == 0x373B && device.output_len >= 6 && device.input_len >= 11 {
        if ATK_HFD_CABLE_PIDS.contains(&device.pid) {
            return Some(VgnAtkProtocol::AtkHfd { is_cable: true });
        }
        if ATK_HFD_RX_PIDS.contains(&device.pid) {
            return Some(VgnAtkProtocol::AtkHfd { is_cable: false });
        }
    }

    if device.output_len >= 64 && device.input_len >= 11 {
        if BYTECH_CABLE_VID_PIDS.contains(&(device.vid, device.pid)) {
            return Some(VgnAtkProtocol::Bytech { is_cable: true });
        }
        if BYTECH_RX_VID_PIDS.contains(&(device.vid, device.pid)) {
            return Some(VgnAtkProtocol::Bytech { is_cable: false });
        }
    }

    if device.vid == 0x373B && device.output_len >= 33 && device.input_len >= 11 {
        if ATK_YOGO_CABLE_PIDS.contains(&device.pid) {
            return Some(VgnAtkProtocol::AtkYogo { is_cable: true });
        }
        if ATK_YOGO_RX_PIDS.contains(&device.pid) {
            return Some(VgnAtkProtocol::AtkYogo { is_cable: false });
        }
    }

    None
}

// ---------------------------------------------------------------------------
// Pure frame builders & parsers
// ---------------------------------------------------------------------------

pub fn build_atk_hfd_request(out_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; out_len.max(6)];
    req[..4].copy_from_slice(&[0x00, 0x02, 0x96, 0x24]);
    req
}

pub fn parse_atk_hfd_reply(raw: &[u8], is_cable: bool) -> Option<(u8, bool)> {
    let r = if raw.len() >= 6 && raw[0] == 0x00 && raw[1] == 0x02 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 5 || r[0..3] != [0x02, 0x96, 0x24] || !(1..=100).contains(&r[3]) {
        return None;
    }
    Some((r[3], r[4] != 0 || is_cable))
}

pub fn build_bytech_request(report_id: u8) -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = report_id;
    req[1] = 0x87;
    req[4] = 0x01;
    req[63] = 0xFFu8.wrapping_sub(sum8(&req[..63]));
    req
}

pub fn parse_bytech_reply(raw: &[u8], is_cable: bool) -> Option<(u8, bool)> {
    if raw.len() < 9 || raw[1] != 0x87 || !(1..=100).contains(&raw[7]) {
        return None;
    }
    Some((raw[7], (raw[8] & 0xF0) != 0 || is_cable))
}

pub fn build_yogo_step1(out_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; out_len.max(33)];
    req[..7].copy_from_slice(&[0x00, 0xAA, 0x10, 0x00, 0x00, 0x00, 0x01]);
    req
}

pub fn build_yogo_step2(out_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; out_len.max(33)];
    req[..7].copy_from_slice(&[0x00, 0xAA, 0x30, 0x00, 0x00, 0x00, 0x02]);
    req
}

pub fn parse_yogo_reply(raw: &[u8], is_cable: bool) -> Option<(u8, bool)> {
    let r = if raw.len() >= 11 && raw[0] == 0x00 && raw[1] == 0xAA {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 10
        || r[0] != 0xAA
        || r[2] == 0xFF
        || r[5] != 0x02
        || r[6] != 0x00
        || !(1..=100).contains(&r[8])
    {
        return None;
    }
    Some((r[8], r[9] == 2 || is_cable))
}

// ---------------------------------------------------------------------------
// Live probe
// ---------------------------------------------------------------------------

pub(crate) fn probe_vgn_atk(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let has_any = devices
        .iter()
        .any(|d| match_vgn_atk_collection(d).is_some());
    if !has_any {
        return Vec::new();
    }

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(proto) = match_vgn_atk_collection(device) else {
            continue;
        };
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };

        let parsed = match proto {
            VgnAtkProtocol::By20 => {
                if is_user_idle_for_wake_guard() {
                    continue;
                }
                let req = build_by20_request(0x01);
                let mut buf = [0u8; 20];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 220).max(50),
                        |p| parse_by20_reply(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_by20_reply(&buf[..n]))
            }
            VgnAtkProtocol::AtkHfd { is_cable } => {
                let req = build_atk_hfd_request(usize::from(device.output_len));
                let mut buf = vec![0u8; usize::from(device.input_len).max(33)];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| parse_atk_hfd_reply(p, is_cable).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_atk_hfd_reply(&buf[..n], is_cable))
            }
            VgnAtkProtocol::Bytech { is_cable } => {
                let req = build_bytech_request(0x09);
                let mut buf = vec![0u8; usize::from(device.input_len).max(64)];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| parse_bytech_reply(p, is_cable).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_bytech_reply(&buf[..n], is_cable))
            }
            VgnAtkProtocol::AtkYogo { is_cable } => {
                let step1 = build_yogo_step1(usize::from(device.output_len));
                if !(session.write_report(&step1, 100) || session.set_output_report(&step1)) {
                    continue;
                }
                if !sleep_capped(50, budget, cancel) {
                    continue;
                }
                let step2 = build_yogo_step2(usize::from(device.output_len));
                let mut buf = vec![0u8; usize::from(device.input_len).max(33)];
                session
                    .transact(
                        &step2,
                        &mut buf,
                        remaining_budget_ms(budget, 250).max(50),
                        |p| parse_yogo_reply(p, is_cable).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_yogo_reply(&buf[..n], is_cable))
            }
        };

        if let Some((pct, chg)) = parsed {
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                "VGN / ATK Wireless Keyboard".to_owned()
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
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_vgn_atk_reserved_device(device) {
        return;
    }
    let res = match match_vgn_atk_collection(device) {
        Some(VgnAtkProtocol::By20) => Ok("vgn_by20"),
        Some(VgnAtkProtocol::AtkHfd { .. }) => Ok("atk_hfd"),
        Some(VgnAtkProtocol::Bytech { .. }) => Ok("bytech"),
        Some(VgnAtkProtocol::AtkYogo { .. }) => Ok("atk_yogo"),
        None => Err("usage_page_or_length"),
    };
    probe("VgnAtk", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vgn_atk_spec_45_vectors_bytech_hfd_and_yogo() {
        // Bytech req (id=0x09 -> chk 0x6E) & reply 09 87 00 00 01 00 02 52 10 -> 82%, chg
        let breq = build_bytech_request(0x09);
        assert_eq!(breq[63], 0x6E);
        assert_eq!(
            parse_bytech_reply(&[0x09, 0x87, 0, 0, 1, 0, 2, 0x52, 0x10], false),
            Some((82, true))
        );
        assert_eq!(
            parse_bytech_reply(&[0x09, 0x87, 0, 0, 1, 0, 2, 0x00, 0x00], false),
            None
        );

        // ATK HFD: 02 96 24 4B 00 -> 75%, discharging
        assert_eq!(
            parse_atk_hfd_reply(&[0x02, 0x96, 0x24, 0x4B, 0x00], false),
            Some((75, false))
        );
        assert_eq!(
            parse_atk_hfd_reply(&[0x00, 0x02, 0x96, 0x24, 0x4B, 0x00], true),
            Some((75, true))
        );
        assert_eq!(
            parse_atk_hfd_reply(&[0x02, 0x96, 0x24, 0x65, 0x00], false),
            None
        );

        // ATK YOGO: AA 30 01 00 00 02 00 00 60 02 -> 96%, chg
        assert_eq!(
            parse_yogo_reply(
                &[0xAA, 0x30, 0x01, 0x00, 0x00, 0x02, 0x00, 0x00, 0x60, 0x02],
                false
            ),
            Some((96, true))
        );
        assert_eq!(
            parse_yogo_reply(
                &[0xAA, 0x30, 0xFF, 0x00, 0x00, 0x02, 0x00, 0x00, 0x60, 0x02],
                false
            ),
            None
        );
    }
}
