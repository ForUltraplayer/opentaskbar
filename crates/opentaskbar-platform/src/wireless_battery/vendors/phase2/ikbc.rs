//! iKBC Holtek wireless keyboards (`1A81:1202` — W200 / W210).
//!
//! Implements wire specification §4.18 (1 `implement` entry):
//! - Strict descriptor gate (shared Holtek PID): `iface 1, 0xFF02:0x0002, Feature == 8 && Input == 0 && Output == 0`.
//! - Read-only zero-access `GetFeature(0x06, 8)` (NO `SetFeature`!).
//! - Valid when `r.len == 8 && r[7] in 1..=127` -> `percent = min(r[7], 100)` (no charging flag).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::path_matches_interface;
use crate::wireless_battery::vendors::*;

pub const IKBC_VID: u16 = 0x1A81;
pub const IKBC_1202_PID: u16 = 0x1202;

pub fn is_ikbc_collection(device: &HidDevice) -> bool {
    device.vid == IKBC_VID
        && device.pid == IKBC_1202_PID
        && device.usage_page == 0xFF02
        && device.usage == 0x0002
        && device.feature_len == 8
        && device.input_len == 0
        && device.output_len == 0
        && path_matches_interface(&device.path, 1)
}

pub fn parse_ikbc_feature_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() != 8 || !(1..=127).contains(&raw[7]) {
        return None;
    }
    Some(raw[7].min(100))
}

pub(crate) fn probe_ikbc(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices.iter().any(is_ikbc_collection) {
        return Vec::new();
    }
    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_ikbc_collection(device) || seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, true) else {
            continue;
        };
        let mut buf = [0u8; 8];
        buf[0] = 0x06;
        if session.get_feature(&mut buf)
            && let Some(pct) = parse_ikbc_feature_reply(&buf)
        {
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                "iKBC Wireless Keyboard".to_owned()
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
                WirelessDeviceKind::Keyboard,
                None,
            ));
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if device.vid != IKBC_VID || device.pid != IKBC_1202_PID {
        return;
    }
    let res = if is_ikbc_collection(device) {
        Ok("ikbc_get_feature6")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("iKBC", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ikbc_spec_418_vectors() {
        assert_eq!(
            parse_ikbc_feature_reply(&[0, 0, 0, 0, 0, 0, 0, 0x66]),
            Some(100)
        );
        assert_eq!(
            parse_ikbc_feature_reply(&[0, 0, 0, 0, 0, 0, 0, 0x4B]),
            Some(75)
        );
        assert_eq!(parse_ikbc_feature_reply(&[0, 0, 0, 0, 0, 0, 0, 0x80]), None);
        assert_eq!(parse_ikbc_feature_reply(&[0, 0, 0, 0, 0, 0, 0, 0x00]), None);
        assert_eq!(parse_ikbc_feature_reply(&[0, 0, 0, 0, 0, 0, 0x4B]), None);
    }
}
