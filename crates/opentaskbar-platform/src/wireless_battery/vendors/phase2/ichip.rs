//! I-CHIP 2.4 GHz keyboard receiver (`056D:C077` — Yunzii B87, MageGee Light87).
//!
//! Implements wire specification §4.17 (1 `implement` entry):
//! - `iface 1, 0xFF00:0x0001, In == 64 && Out == 64 && Feature == 0`.
//! - Request: 64B `[0x0A, 0x05, 0...]`.
//! - Reply: `r.len > 15 && r[0..2] == [0x0A, 0x05] && r[14] in 1..=100` (no charging flag).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const ICHIP_VID: u16 = 0x056D;
pub const ICHIP_C077_PID: u16 = 0xC077;

pub fn is_ichip_collection(device: &HidDevice) -> bool {
    device.vid == ICHIP_VID
        && device.pid == ICHIP_C077_PID
        && device.usage_page == 0xFF00
        && device.usage == 0x0001
        && device.input_len == 64
        && device.output_len == 64
        && device.feature_len == 0
        && path_matches_interface(&device.path, 1)
}

pub fn build_ichip_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0x0A;
    req[1] = 0x05;
    req
}

pub fn parse_ichip_reply(raw: &[u8]) -> Option<(u8, u16)> {
    if raw.len() <= 15 || raw[0] != 0x0A || raw[1] != 0x05 || !(1..=100).contains(&raw[14]) {
        return None;
    }
    Some((raw[14], u16::from(raw[15]) * 100))
}

pub(crate) fn probe_ichip(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices.iter().any(is_ichip_collection) {
        return Vec::new();
    }
    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_ichip_collection(device) || seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let req = build_ichip_request();
        let mut buf = [0u8; 64];
        if let Some(n) = session.transact(
            &req,
            &mut buf,
            remaining_budget_ms(budget, 250).max(50),
            |p| parse_ichip_reply(p).is_some(),
            cancel,
        ) && let Some((pct, _mv)) = parse_ichip_reply(&buf[..n])
        {
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                "I-CHIP Wireless Keyboard".to_owned()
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
    if device.vid != ICHIP_VID || device.pid != ICHIP_C077_PID {
        return;
    }
    let res = if is_ichip_collection(device) {
        Ok("ichip_0a05")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("ICHIP", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ichip_spec_417_vectors() {
        let mut rep = [0u8; 64];
        rep[0] = 0x0A;
        rep[1] = 0x05;
        rep[14] = 0x50;
        rep[15] = 0x28;
        assert_eq!(parse_ichip_reply(&rep), Some((80, 4000)));
        rep[14] = 0;
        assert_eq!(parse_ichip_reply(&rep), None);
        rep[14] = 101;
        assert_eq!(parse_ichip_reply(&rep), None);
        assert_eq!(parse_ichip_reply(&rep[..15]), None);
    }
}
