//! Sinowealth 2.4 GHz receiver (`258A:002F` — Redragon M602-KS / M690 Pro).
//!
//! Implements wire specification §4.12 (1 `implement` entry):
//! - Strict descriptor gate (widely shared PID): `iface 1, 0xFF00:0x0001, Feature == 8 && Input == 0 && Output == 0`.
//! - Link check: `SetFeature([0x05, 0x80, 0..])` -> `GetFeature(0x05, 8)`: `05 80 01 ...`
//! - Battery: `SetFeature([0x05, 0x90, 0..])` -> `GetFeature(0x05, 8)`: `05 90 11 <pct 0..=100>` (no charging flag).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{path_matches_interface, sleep_capped};
use crate::wireless_battery::vendors::*;

pub const SINOWEALTH_VID: u16 = 0x258A;
pub const SINOWEALTH_002F_PID: u16 = 0x002F;

pub fn is_sinowealth_002f_collection(device: &HidDevice) -> bool {
    device.vid == SINOWEALTH_VID
        && device.pid == SINOWEALTH_002F_PID
        && device.usage_page == 0xFF00
        && device.usage == 0x0001
        && device.feature_len == 8
        && device.input_len == 0
        && device.output_len == 0
        && path_matches_interface(&device.path, 1)
}

pub fn build_sinowealth_feature_request(cmd: u8) -> [u8; 8] {
    [0x05, cmd, 0, 0, 0, 0, 0, 0]
}

pub fn parse_sinowealth_link(raw: &[u8]) -> Option<bool> {
    if raw.len() < 3 || raw[0] != 0x05 || raw[1] != 0x80 {
        return None;
    }
    Some(raw[2] == 0x01)
}

pub fn parse_sinowealth_battery(raw: &[u8]) -> Option<u8> {
    if raw.len() < 4 || raw[0] != 0x05 || raw[1] != 0x90 || raw[2] != 0x11 || raw[3] > 100 {
        return None;
    }
    Some(raw[3])
}

pub(crate) fn probe_sinowealth(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices.iter().any(is_sinowealth_002f_collection) {
        return Vec::new();
    }
    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_sinowealth_002f_collection(device) || seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, true) else {
            continue;
        };
        let link_req = build_sinowealth_feature_request(0x80);
        if !session.set_feature(&link_req) || !sleep_capped(100, budget, cancel) {
            continue;
        }
        let mut rep = [0u8; 8];
        rep[0] = 0x05;
        if !session.get_feature(&mut rep) || parse_sinowealth_link(&rep) != Some(true) {
            continue;
        }

        let bat_req = build_sinowealth_feature_request(0x90);
        if !session.set_feature(&bat_req) || !sleep_capped(100, budget, cancel) {
            continue;
        }
        rep = [0u8; 8];
        rep[0] = 0x05;
        if session.get_feature(&mut rep)
            && let Some(pct) = parse_sinowealth_battery(&rep)
        {
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                "Sinowealth Wireless Mouse".to_owned()
            } else {
                device.product.trim().to_owned()
            };
            result.push(reading_with_meta(
                device.id("kbd24g"),
                name,
                percent_01(i32::from(pct)),
                true,
                false,
                BatterySource::Keyboard24gHid,
                WirelessDeviceKind::Mouse,
                None,
            ));
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if device.vid != SINOWEALTH_VID || device.pid != SINOWEALTH_002F_PID {
        return;
    }
    let res = if is_sinowealth_002f_collection(device) {
        Ok("sinowealth_feat8")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("Sinowealth", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sinowealth_spec_412_vectors() {
        assert_eq!(
            parse_sinowealth_link(&[0x05, 0x80, 0x01, 0, 0, 0, 0, 0]),
            Some(true)
        );
        assert_eq!(
            parse_sinowealth_link(&[0x05, 0x80, 0x00, 0, 0, 0, 0, 0]),
            Some(false)
        );
        assert_eq!(
            parse_sinowealth_battery(&[0x05, 0x90, 0x11, 0x46, 0, 0, 0, 0]),
            Some(70)
        );
        assert_eq!(
            parse_sinowealth_battery(&[0x05, 0x90, 0x11, 0x65, 0, 0, 0, 0]),
            None
        );
        assert_eq!(
            parse_sinowealth_battery(&[0x05, 0x90, 0x10, 0x46, 0, 0, 0, 0]),
            None
        );
    }
}
