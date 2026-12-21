//! Dark Project / Red Square Gsky (`342D:E411` receiver, `342D:E410` Onionite cable).
//!
//! Implements wire specification §4.16 (2 `implement` entries):
//! - `0xFF60:0x0061, In >= 9 && Out >= 33` (33B).
//! - `"RSQ_20055_2.4G"` writes report ID `0x07`; Dark Project `"ONIONITE87_2.4G"` writes `0x00`.
//! - Reply (strip `0x00`/`0x07` before `0x05`): `05 A1 01 0A 07 8B .. [8]=pct (1..=100)`.
//! - Charging: inferred `true` ONLY when Onionite cable `342D:E410` is enumerated; else `false`.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::remaining_budget_ms;
use crate::wireless_battery::vendors::*;

pub const GSKY_VID: u16 = 0x342D;
pub const GSKY_RX_PID: u16 = 0xE411;
pub const GSKY_ONIONITE_CABLE_PID: u16 = 0xE410;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GskyModel {
    Onionite87,
    RedSquareAlumix,
}

pub fn is_dark_project_reserved_device(device: &HidDevice) -> bool {
    device.vid == GSKY_VID && matches!(device.pid, GSKY_RX_PID | GSKY_ONIONITE_CABLE_PID)
}

pub fn match_gsky_collection(device: &HidDevice) -> Option<GskyModel> {
    if device.vid != GSKY_VID
        || device.pid != GSKY_RX_PID
        || device.usage_page != 0xFF60
        || device.usage != 0x0061
        || device.input_len < 9
        || device.output_len < 33
    {
        return None;
    }
    let prod = device.product.trim();
    if prod.eq_ignore_ascii_case("RSQ_20055_2.4G") {
        Some(GskyModel::RedSquareAlumix)
    } else if prod.eq_ignore_ascii_case("ONIONITE87_2.4G") || prod.is_empty() {
        Some(GskyModel::Onionite87)
    } else {
        None
    }
}

pub fn build_gsky_request(model: GskyModel) -> [u8; 33] {
    let mut req = [0u8; 33];
    req[0] = match model {
        GskyModel::RedSquareAlumix => 0x07,
        GskyModel::Onionite87 => 0x00,
    };
    req[1..7].copy_from_slice(&[0x05, 0x01, 0x01, 0x0A, 0x07, 0x8B]);
    req
}

pub fn parse_gsky_reply(raw: &[u8]) -> Option<u8> {
    let r = if raw.len() >= 2 && matches!(raw[0], 0x00 | 0x07) && raw[1] == 0x05 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 9 || r[0..6] != [0x05, 0xA1, 0x01, 0x0A, 0x07, 0x8B] || !(1..=100).contains(&r[8])
    {
        return None;
    }
    Some(r[8])
}

pub(crate) fn probe_dark_project(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices.iter().any(|d| match_gsky_collection(d).is_some()) {
        return Vec::new();
    }
    let onionite_cable_present = devices
        .iter()
        .any(|d| d.vid == GSKY_VID && d.pid == GSKY_ONIONITE_CABLE_PID);

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(model) = match_gsky_collection(device) else {
            continue;
        };
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let req = build_gsky_request(model);
        let mut buf = vec![0u8; usize::from(device.input_len).max(33)];
        if let Some(n) = session.transact(
            &req,
            &mut buf,
            remaining_budget_ms(budget, 250).max(50),
            |p| parse_gsky_reply(p).is_some(),
            cancel,
        ) && let Some(pct) = parse_gsky_reply(&buf[..n])
        {
            seen.insert(device.id("hid"));
            let (name, charging) = match model {
                GskyModel::Onionite87 => (
                    "Dark Project ALU87A Onionite".to_owned(),
                    onionite_cable_present,
                ),
                GskyModel::RedSquareAlumix => ("Red Square Alumix TKL".to_owned(), false),
            };
            result.push(reading_with_meta(
                device.id("kbd24g"),
                name,
                percent_01(i32::from(pct)),
                true,
                charging,
                BatterySource::Keyboard24gHid,
                WirelessDeviceKind::Keyboard,
                None,
            ));
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_dark_project_reserved_device(device) {
        return;
    }
    let res = if device.pid == GSKY_ONIONITE_CABLE_PID {
        Err("cable_charge_presence_only")
    } else if match_gsky_collection(device).is_some() {
        Ok("gsky_05a1")
    } else {
        Err("usage_page_product_or_length")
    };
    probe("DarkProject", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_project_gsky_spec_416_vectors() {
        assert_eq!(build_gsky_request(GskyModel::RedSquareAlumix)[0], 0x07);
        assert_eq!(build_gsky_request(GskyModel::Onionite87)[0], 0x00);
        // Spec vector: 05 A1 01 0A 07 8B 05 02 4E 37 -> 78%
        assert_eq!(
            parse_gsky_reply(&[0x05, 0xA1, 0x01, 0x0A, 0x07, 0x8B, 0x05, 0x02, 0x4E, 0x37]),
            Some(78)
        );
        assert_eq!(
            parse_gsky_reply(&[0x07, 0x05, 0xA1, 0x01, 0x0A, 0x07, 0x8B, 0x05, 0x02, 0x4E]),
            Some(78)
        );
        assert_eq!(
            parse_gsky_reply(&[0x05, 0xA1, 0x01, 0x0A, 0x07, 0x8B, 0x05, 0x02, 0x00]),
            None
        );
    }
}
