//! AKKO / MonsGeek / Rongyuan / EPOMAKER (`3151`, `38EE`, and full 90-ID Rongyuan OEM table).
//!
//! Implements wire specification §4.6 (14 CSV rows covering all 90 Rongyuan dual-slot receivers,
//! cable `3151:5030` `0x82` charging + cable presence for `4015`/`5030`, and 4 Akko 8K receivers):
//! - Rongyuan dual-slot receivers (`iface 2, 0xFFFF:0x0002`, 65B Feature `0x00`, `0xF7 ... 0x08`)
//! - Rongyuan cable `3151:5030` charging presence + standalone Feature `0x82 ... 0x7D`
//! - Akko 8K mice (`38EE:000C/000F/0024/0028`, `0xFF1C:0x0092`, 64B report `0x04`).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};

use crate::wireless_battery::vendors::phase2::{
    path_matches_interface, remaining_budget_ms, sleep_capped,
};
use crate::wireless_battery::vendors::*;

pub const RONGYUAN_5038_RX_PID: u16 = 0x5038;
pub const RONGYUAN_5030_CABLE_PID: u16 = 0x5030;
pub const AKKO_8K_VID: u16 = 0x38EE;
pub const AKKO_8K_PIDS: &[u16] = &[0x000C, 0x000F, 0x0024, 0x0028];

/// Complete 90-receiver Rongyuan OEM dual-slot catalog (spec §4.6).
pub const RONGYUAN_OEM_VID_PIDS: &[(u16, u16)] = &[
    (0x0DB0, 0x197E),
    (0x0DB0, 0x8E9A),
    (0x145F, 0x0376),
    (0x145F, 0x038D),
    (0x14A5, 0xC045),
    (0x25AA, 0x2008),
    (0x25AA, 0x4008),
    (0x25AA, 0x4018),
    (0x3151, 0x4011),
    (0x3151, 0x4014),
    (0x3151, 0x4017),
    (0x3151, 0x4021),
    (0x3151, 0x4027),
    (0x3151, 0x402D),
    (0x3151, 0x4038),
    (0x3151, 0x5006),
    (0x3151, 0x5007),
    (0x3151, 0x5008),
    (0x3151, 0x5020),
    (0x3151, 0x5026),
    (0x3151, 0x502B),
    (0x3151, 0x5031),
    (0x3151, 0x5037),
    (0x3151, 0x5038),
    (0x3151, 0x503D),
    (0x3151, 0x503F),
    (0x3151, 0x5040),
    (0x3151, 0x5042),
    (0x3151, 0x5045),
    (0x3151, 0x504B),
    (0x3151, 0x504E),
    (0x3151, 0x5050),
    (0x3151, 0x5052),
    (0x3151, 0x5055),
    (0x3151, 0x505A),
    (0x342D, 0xE3E0),
    (0x342D, 0xE3E1),
    (0x342D, 0xE3E2),
    (0x342D, 0xE3E6),
    (0x342D, 0xE3E7),
    (0x342D, 0xE3E8),
    (0x342D, 0xE3F5),
    (0x342D, 0xE3F6),
    (0x342D, 0xE3F7),
    (0x342D, 0xE3FB),
    (0x342D, 0xE3FC),
    (0x342D, 0xE3FD),
    (0x347A, 0xA302),
    (0x347A, 0xA305),
    (0x374A, 0xA205),
    (0x374A, 0xA217),
    (0x374A, 0xA220),
    (0x374A, 0xA223),
    (0x374A, 0xA226),
    (0x374A, 0xA229),
    (0x374A, 0xA234),
    (0x374A, 0xA237),
    (0x374A, 0xA251),
    (0x374A, 0xA263),
    (0x374A, 0xA268),
    (0x374A, 0xA311),
    (0x374A, 0xA314),
    (0x374A, 0xA319),
    (0x374A, 0xA322),
    (0x374A, 0xA329),
    (0x374A, 0xA355),
    (0x379A, 0x1803),
    (0x379A, 0x1804),
    (0x379A, 0x1807),
    (0x38A9, 0x0002),
    (0x38EE, 0x0000),
    (0x38EE, 0x0002),
    (0x38EE, 0x0004),
    (0x38EE, 0x0039),
    (0x391D, 0x1A04),
    (0x391D, 0x1A08),
    (0x391D, 0x1A0E),
    (0x391D, 0x1A13),
    (0x391D, 0x1A25),
    (0x391D, 0x1A2B),
    (0x391D, 0x1A34),
    (0x391D, 0x2017),
    (0x391D, 0x2A05),
    (0x391D, 0x2A07),
    (0x39AB, 0x7000),
    (0x39AB, 0x7003),
    (0x39AB, 0x7006),
    (0x39AB, 0x7007),
    (0x39AB, 0x7008),
    (0x39AB, 0x7009),
];

static RONGYUAN_EXT_CACHE: OnceLock<Mutex<HashMap<String, u8>>> = OnceLock::new();

fn rongyuan_ext_cache() -> &'static Mutex<HashMap<String, u8>> {
    RONGYUAN_EXT_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AkkoRongyuanProtocol {
    RongyuanDualSlot,
    RongyuanCable5030,
    Akko8kMouse { sum16_03_55: bool },
}

pub fn is_akko_rongyuan_reserved_device(device: &HidDevice) -> bool {
    RONGYUAN_OEM_VID_PIDS.contains(&(device.vid, device.pid))
        || (device.vid == RONGYUAN_VID && device.pid == RONGYUAN_5030_CABLE_PID)
        || (device.vid == AKKO_8K_VID && AKKO_8K_PIDS.contains(&device.pid))
}

pub fn match_akko_rongyuan_collection(device: &HidDevice) -> Option<AkkoRongyuanProtocol> {
    if RONGYUAN_OEM_VID_PIDS.contains(&(device.vid, device.pid))
        && device.usage_page == RONGYUAN_USAGE_PAGE
        && device.usage == RONGYUAN_USAGE
        && device.feature_len >= 9
        && path_matches_interface(&device.path, 2)
    {
        return Some(AkkoRongyuanProtocol::RongyuanDualSlot);
    }
    if device.vid == RONGYUAN_VID
        && device.pid == RONGYUAN_5030_CABLE_PID
        && device.usage_page == RONGYUAN_USAGE_PAGE
        && device.usage == RONGYUAN_USAGE
        && device.feature_len >= 9
    {
        return Some(AkkoRongyuanProtocol::RongyuanCable5030);
    }
    if device.vid == AKKO_8K_VID
        && AKKO_8K_PIDS.contains(&device.pid)
        && device.usage_page == 0xFF1C
        && device.usage == 0x0092
        && device.input_len == 64
        && device.output_len == 64
    {
        return Some(AkkoRongyuanProtocol::Akko8kMouse {
            sum16_03_55: device.pid != 0x0024,
        });
    }
    None
}

// ---------------------------------------------------------------------------
// Pure builders & parsers
// ---------------------------------------------------------------------------

/// Builds Rongyuan cable `0x82` charging request (`[0x00, 0x82, 0..0, 0x7D, 0..]`).
pub fn build_rongyuan_82_request(feature_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; feature_len.max(65)];
    req[0] = 0x00;
    req[1] = 0x82;
    req[8] = 0x7D; // (0xFF - 0x82) & 0xFF
    req
}

/// Parses Rongyuan cable `0x82` reply: returns `Some((charging, full))`.
pub fn parse_rongyuan_82_reply(raw: &[u8]) -> Option<(bool, bool)> {
    if raw.len() < 4 || raw[0] != 0x00 || raw[1] != 0x82 {
        return None;
    }
    let charging = raw[3] == 1;
    let full = raw[3] != 1;
    Some((charging, full))
}

pub fn build_akko_8k_request(sum16_03_55: bool) -> [u8; 64] {
    let mut req = [0u8; 64];
    if sum16_03_55 {
        req[..8].copy_from_slice(&[0x04, 0x72, 0x00, 0x1A, 0x03, 0x00, 0x00, 0x55]);
    } else {
        req[..5].copy_from_slice(&[0x04, 0x00, 0x00, 0x1A, 0x06]);
    }
    req
}

/// Parses Akko 8K (`38EE:000C/000F/0024/0028`) reply: rejects `r[8] == 0` echo.
pub fn parse_akko_8k_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 10 || raw[0] != 0x04 || raw[3] != 0x1A || !(1..=100).contains(&raw[8]) {
        return None;
    }
    Some((raw[8], raw[9] != 0))
}

// ---------------------------------------------------------------------------
// Live probe
// ---------------------------------------------------------------------------

pub(crate) fn probe_akko_rongyuan(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let has_any = devices
        .iter()
        .any(|d| match_akko_rongyuan_collection(d).is_some());
    if !has_any {
        return Vec::new();
    }

    let cable_5030_present = devices
        .iter()
        .any(|d| d.vid == RONGYUAN_VID && d.pid == RONGYUAN_5030_CABLE_PID);
    let mut result = Vec::new();

    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) || is_rongyuan_phase1_pid(device.vid, device.pid) {
            continue;
        }
        let Some(proto) = match_akko_rongyuan_collection(device) else {
            continue;
        };
        match proto {
            AkkoRongyuanProtocol::RongyuanDualSlot => {
                // 3151:4011 is handled by phase1_keyboards.rs first (already in `seen` if answered).
                let Some(session) = HidSession::open(&device.path, true) else {
                    continue;
                };
                let feat_len = usize::from(device.feature_len).max(65);
                let req = build_rongyuan_f7_request(feat_len);
                if !session.set_feature(&req) {
                    continue;
                }
                let mut reply = vec![0u8; feat_len];
                let mut got_nonzero = false;
                for _ in 0..3 {
                    if !sleep_capped(20, budget, cancel) {
                        break;
                    }
                    reply.fill(0);
                    if session.get_feature(&mut reply)
                        && reply.len() >= 8
                        && reply[2..=6].iter().any(|&b| b != 0)
                    {
                        got_nonzero = true;
                        break;
                    }
                }
                if !got_nonzero {
                    continue;
                }
                let (kb_opt, mouse_opt) = parse_rongyuan_f7_reply(&reply);
                if kb_opt.is_some() || mouse_opt.is_some() {
                    seen.insert(device.id("hid"));
                }
                let base_id = device.id("kbd24g");
                let paired_cable = device.vid == RONGYUAN_VID
                    && device.pid == RONGYUAN_5038_RX_PID
                    && cable_5030_present;
                if let Some(kb_pct) = kb_opt {
                    let kb_id = format!("{base_id}:KB");
                    let name = if device.product.trim().is_empty() {
                        "Rongyuan Wireless Keyboard".to_owned()
                    } else {
                        device.product.trim().to_owned()
                    };
                    if paired_cable {
                        let cached_pct = {
                            let guard = rongyuan_ext_cache()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            guard.get(&kb_id).copied()
                        };
                        let mut r = reading_with_meta(
                            kb_id,
                            name,
                            cached_pct.map_or(0.0, |pct| percent_01(i32::from(pct))),
                            true,
                            true,
                            BatterySource::Keyboard24gHid,
                            WirelessDeviceKind::Keyboard,
                            None,
                        );
                        if cached_pct.is_none() {
                            r.level_01 = -1.0;
                        }
                        result.push(r);
                    } else {
                        {
                            let mut guard = rongyuan_ext_cache()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            guard.insert(kb_id.clone(), kb_pct);
                        }
                        result.push(reading_with_meta(
                            kb_id,
                            name,
                            percent_01(i32::from(kb_pct)),
                            true,
                            false,
                            BatterySource::Keyboard24gHid,
                            WirelessDeviceKind::Keyboard,
                            None,
                        ));
                    }
                }
                if let Some(mouse_pct) = mouse_opt {
                    result.push(reading_with_meta(
                        format!("{base_id}:MS"),
                        "Rongyuan Wireless Mouse".to_owned(),
                        percent_01(i32::from(mouse_pct)),
                        true,
                        false,
                        BatterySource::Keyboard24gHid,
                        WirelessDeviceKind::Mouse,
                        None,
                    ));
                }
            }
            AkkoRongyuanProtocol::RongyuanCable5030 => {
                // Standalone 3151:5030 read-only 0x82 charging query when 5038 receiver is absent.
                let has_5038 = devices
                    .iter()
                    .any(|d| d.vid == RONGYUAN_VID && d.pid == RONGYUAN_5038_RX_PID);
                if has_5038 {
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, true) else {
                    continue;
                };
                let feat_len = usize::from(device.feature_len).max(65);
                let req = build_rongyuan_82_request(feat_len);
                if !session.set_feature(&req) {
                    continue;
                }
                let mut reply = vec![0u8; feat_len];
                for _ in 0..3 {
                    if !sleep_capped(20, budget, cancel) {
                        break;
                    }
                    reply.fill(0);
                    if session.get_feature(&mut reply)
                        && let Some((chg, full)) = parse_rongyuan_82_reply(&reply)
                    {
                        seen.insert(device.id("hid"));
                        let name = if device.product.trim().is_empty() {
                            "EPOMAKER Wireless Keyboard".to_owned()
                        } else {
                            device.product.trim().to_owned()
                        };
                        let mut r = reading_with_meta(
                            device.id("kbd24g"),
                            name,
                            if full { 1.0 } else { 0.0 },
                            true,
                            chg || full,
                            BatterySource::Keyboard24gHid,
                            WirelessDeviceKind::Keyboard,
                            None,
                        );
                        if !full {
                            r.level_01 = -1.0;
                        }
                        result.push(r);
                        break;
                    }
                }
            }
            AkkoRongyuanProtocol::Akko8kMouse { sum16_03_55 } => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_akko_8k_request(sum16_03_55);
                let mut buf = [0u8; 64];
                for _ in 0..2 {
                    if budget.expired(cancel) {
                        break;
                    }
                    if let Some(n) = session.transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| parse_akko_8k_reply(p).is_some(),
                        cancel,
                    ) && let Some((pct, chg)) = parse_akko_8k_reply(&buf[..n])
                    {
                        seen.insert(device.id("hid"));
                        let name = if device.product.trim().is_empty() {
                            "Akko 8K Wireless Mouse".to_owned()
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
                            WirelessDeviceKind::Mouse,
                            None,
                        ));
                        break;
                    }
                }
            }
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_akko_rongyuan_reserved_device(device) || is_rongyuan_phase1_pid(device.vid, device.pid) {
        return;
    }
    let res = match match_akko_rongyuan_collection(device) {
        Some(AkkoRongyuanProtocol::RongyuanDualSlot) => Ok("rongyuan_oem_f7"),
        Some(AkkoRongyuanProtocol::RongyuanCable5030) => Ok("rongyuan_cable_82"),
        Some(AkkoRongyuanProtocol::Akko8kMouse { .. }) => Ok("akko_8k_04"),
        None => Err("usage_page_iface_or_length"),
    };
    probe("AkkoRongyuan", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn akko_rongyuan_spec_46_90_ids_cable_82_and_akko_8k_vectors() {
        assert_eq!(RONGYUAN_OEM_VID_PIDS.len(), 90);

        // Cable 0x82 req: 00 82 00 00 00 00 00 00 7D
        let req82 = build_rongyuan_82_request(65);
        assert_eq!(&req82[..9], &[0x00, 0x82, 0, 0, 0, 0, 0, 0, 0x7D]);
        assert_eq!(
            parse_rongyuan_82_reply(&[0x00, 0x82, 0x00, 0x01]),
            Some((true, false))
        );
        assert_eq!(
            parse_rongyuan_82_reply(&[0x00, 0x82, 0x00, 0x00]),
            Some((false, true))
        );

        // Akko 8K req: 04 72 00 1A 03 00 00 55; reply 04 00 00 1A 00 00 00 00 5F 00 -> 95%
        let akko_req = build_akko_8k_request(true);
        assert_eq!(
            &akko_req[..8],
            &[0x04, 0x72, 0x00, 0x1A, 0x03, 0x00, 0x00, 0x55]
        );
        assert_eq!(
            parse_akko_8k_reply(&[0x04, 0x00, 0x00, 0x1A, 0, 0, 0, 0, 0x5F, 0x00]),
            Some((95, false))
        );
        // Echo with r[8] == 0 rejected
        assert_eq!(
            parse_akko_8k_reply(&[0x04, 0x72, 0x00, 0x1A, 0x03, 0, 0, 0x55, 0x00, 0x00]),
            None
        );
    }
}
