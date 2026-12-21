//! ENDORFY wireless mice (`3299:006A/006C/006E` split-collection CompX, `3299:00A7` LIV Plus).
//!
//! Implements wire specification §4.23 (4 `implement` entries; Celeris 1800 `3738:00BB` is in
//! `evision.rs`; Viro headset `3738:0072` excluded):
//! - `3299:006A/006C/006E` (Lix Plus / Onix / Receiver): `iface 1`, require exact 1 feature
//!   collection (`FF02:0002`, `Feat==17`) and exact 1 input collection (`FF01:0000`, `In==17`).
//!   `SetFeature([08, 04, 0..0, 49])` -> read `09 04 00 ... [6]=pct [7]=chg`.
//! - `3299:00A7` (LIV Plus Wireless): standard single-collection 17B CompX (`FF02:0002`).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const ENDORFY_VID: u16 = 0x3299;
pub const ENDORFY_SPLIT_PIDS: &[u16] = &[0x006A, 0x006C, 0x006E];
pub const ENDORFY_LIV_PLUS_PID: u16 = 0x00A7;

pub fn is_endorfy_reserved_device(device: &HidDevice) -> bool {
    device.vid == ENDORFY_VID
        && (ENDORFY_SPLIT_PIDS.contains(&device.pid) || device.pid == ENDORFY_LIV_PLUS_PID)
}

pub fn is_endorfy_split_feature(device: &HidDevice) -> bool {
    device.vid == ENDORFY_VID
        && ENDORFY_SPLIT_PIDS.contains(&device.pid)
        && device.usage_page == 0xFF02
        && device.usage == 0x0002
        && device.feature_len == 17
        && path_matches_interface(&device.path, 1)
}

pub fn is_endorfy_split_input(device: &HidDevice) -> bool {
    device.vid == ENDORFY_VID
        && ENDORFY_SPLIT_PIDS.contains(&device.pid)
        && device.usage_page == 0xFF01
        && device.usage == 0x0000
        && device.input_len == 17
        && path_matches_interface(&device.path, 1)
}

pub fn is_endorfy_liv_plus_collection(device: &HidDevice) -> bool {
    device.vid == ENDORFY_VID
        && device.pid == ENDORFY_LIV_PLUS_PID
        && device.usage_page == 0xFF02
        && device.usage == 0x0002
        && usize::from(device.input_len) == COMPX_REPORT_LEN
        && usize::from(device.output_len) == COMPX_REPORT_LEN
}

/// Parses ENDORFY split-collection CompX reply (`17B`, `r[0..3] == [0x09, 0x04, 0x00]`, `r[6] <= 100`).
pub fn parse_endorfy_split_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() != 17 || raw[0] != 0x09 || raw[1] != 0x04 || raw[2] != 0x00 || raw[6] > 100 {
        return None;
    }
    Some((raw[6], raw[7] != 0))
}

pub(crate) fn probe_endorfy(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices.iter().any(is_endorfy_reserved_device) {
        return Vec::new();
    }
    let mut result = Vec::new();

    // 1. Split-collection CompX (`006A`, `006C`, `006E`): require exact 1 feature + 1 input per PID
    for &pid in ENDORFY_SPLIT_PIDS {
        if budget.expired(cancel) {
            break;
        }
        let feats: Vec<&HidDevice> = devices
            .iter()
            .filter(|d| d.pid == pid && is_endorfy_split_feature(d))
            .collect();
        let inputs: Vec<&HidDevice> = devices
            .iter()
            .filter(|d| d.pid == pid && is_endorfy_split_input(d))
            .collect();
        if feats.len() != 1 || inputs.len() != 1 {
            continue;
        }
        let (feat_dev, in_dev) = (feats[0], inputs[0]);
        if seen.contains(&feat_dev.id("hid")) {
            continue;
        }
        let Some(reader) = HidSession::open_read_only(&in_dev.path) else {
            continue;
        };
        let Some(writer) = HidSession::open(&feat_dev.path, true) else {
            continue;
        };
        let req = build_compx_request();
        if !writer.set_feature(&req) {
            continue;
        }
        let mut buf = [0u8; 17];
        for _ in 0..16 {
            if budget.expired(cancel) {
                break;
            }
            let Some(n) = reader.read_report(&mut buf, remaining_budget_ms(budget, 60).max(50))
            else {
                break;
            };
            if let Some((pct, chg)) = parse_endorfy_split_reply(&buf[..n]) {
                seen.insert(feat_dev.id("hid"));
                seen.insert(in_dev.id("hid"));
                let name = if feat_dev.product.trim().is_empty() {
                    "ENDORFY Lix Plus Wireless".to_owned()
                } else {
                    feat_dev.product.trim().to_owned()
                };
                result.push(reading_with_meta(
                    feat_dev.id("kbd24g"),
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

    // 2. Single-collection CompX (`3299:00A7` LIV Plus Wireless)
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_endorfy_liv_plus_collection(device) || seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let req = build_compx_request();
        let mut buf = [0u8; COMPX_REPORT_LEN];
        let id = device.id("kbd24g");
        let name = if device.product.trim().is_empty() {
            "ENDORFY LIV Plus Wireless"
        } else {
            device.product.trim()
        };
        if let Some(n) = session.transact(
            &req,
            &mut buf,
            remaining_budget_ms(budget, 240).max(50),
            |p| parse_compx17(p, &id, name).is_some(),
            cancel,
        ) && let Some(parsed) = parse_compx17(&buf[..n], &id, name)
        {
            seen.insert(device.id("hid"));
            result.push(reading_with_meta(
                parsed.id,
                parsed.name,
                percent_01(parsed.level),
                parsed.connected,
                parsed.charging,
                BatterySource::Keyboard24gHid,
                WirelessDeviceKind::Mouse,
                None,
            ));
        }
    }

    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_endorfy_reserved_device(device) {
        return;
    }
    let res = if is_endorfy_split_feature(device) {
        Ok("endorfy_split_feat")
    } else if is_endorfy_split_input(device) {
        Ok("endorfy_split_in")
    } else if is_endorfy_liv_plus_collection(device) {
        Ok("endorfy_compx17")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("ENDORFY", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endorfy_spec_423_split_compx_vectors() {
        let mut rep = [0u8; 17];
        rep[..8].copy_from_slice(&[0x09, 0x04, 0x00, 0, 0, 0, 84, 1]);
        assert_eq!(parse_endorfy_split_reply(&rep), Some((84, true)));
        rep[6] = 101;
        assert_eq!(parse_endorfy_split_reply(&rep), None);
        rep[6] = 50;
        rep[0] = 0x08;
        assert_eq!(parse_endorfy_split_reply(&rep), None);
        assert_eq!(parse_endorfy_split_reply(&rep[..16]), None);
    }
}
