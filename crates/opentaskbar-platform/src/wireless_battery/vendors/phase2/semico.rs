//! SEMICO Tri-Mode Keyboards (`1A2C:8FFF` dongle, `1A2C:A034` / `A036` cables).
//!
//! Implements wire specification §4.13 (3 `implement` entries):
//! - `iface 0, 0xFF02:0x0002, Input >= 7 && Output >= 6` (65B frame).
//! - Request: `[0x00, 0xAA, 0x55, 0xCC, 0x33, 0x0E, 0...]`.
//! - Reply (strip `0x00`): `AA 55 CC 33 0E <pct 0..=100> <online 0..=3>`.
//! - Charging rule: infer `charging = true` ONLY when cable `A034` or `A036` is present.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const SEMICO_VID: u16 = 0x1A2C;
pub const SEMICO_DONGLE_PID: u16 = 0x8FFF;
pub const SEMICO_CABLE_PIDS: &[u16] = &[0xA034, 0xA036];

pub fn is_semico_reserved_device(device: &HidDevice) -> bool {
    device.vid == SEMICO_VID
        && (device.pid == SEMICO_DONGLE_PID || SEMICO_CABLE_PIDS.contains(&device.pid))
}

pub fn is_semico_collection(device: &HidDevice) -> bool {
    is_semico_reserved_device(device)
        && device.usage_page == 0xFF02
        && device.usage == 0x0002
        && device.input_len >= 7
        && device.output_len >= 6
        && path_matches_interface(&device.path, 0)
}

pub fn build_semico_request(out_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; out_len.max(65)];
    req[..6].copy_from_slice(&[0x00, 0xAA, 0x55, 0xCC, 0x33, 0x0E]);
    req
}

/// Parses SEMICO reply: returns `Some((percent, online))`.
pub fn parse_semico_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let r = if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0xAA {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 7 || r[0..5] != [0xAA, 0x55, 0xCC, 0x33, 0x0E] || r[5] > 100 || r[6] > 3 {
        return None;
    }
    Some((r[5], r[6] != 0))
}

pub(crate) fn probe_semico(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut matched: Vec<(u8, &HidDevice)> = devices
        .iter()
        .filter(|d| is_semico_collection(d))
        .map(|d| (u8::from(d.pid != SEMICO_DONGLE_PID), d))
        .collect();
    if matched.is_empty() {
        return Vec::new();
    }
    matched.sort_by_key(|&(rank, _)| rank);
    let cable_present = devices
        .iter()
        .any(|d| d.vid == SEMICO_VID && SEMICO_CABLE_PIDS.contains(&d.pid));

    let mut result = Vec::new();
    for (_, device) in matched {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let req = build_semico_request(usize::from(device.output_len));
        let mut buf = vec![0u8; usize::from(device.input_len).max(65)];
        if let Some(n) = session.transact(
            &req,
            &mut buf,
            remaining_budget_ms(budget, 250).max(50),
            |p| parse_semico_reply(p).is_some(),
            cancel,
        ) && let Some((pct, online)) = parse_semico_reply(&buf[..n])
        {
            if !online {
                continue;
            }
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                "SEMICO Tri-Mode Keyboard".to_owned()
            } else {
                device.product.trim().to_owned()
            };
            result.push(reading_with_meta(
                device.id("kbd24g"),
                name,
                percent_01(i32::from(pct)),
                true,
                cable_present,
                BatterySource::Keyboard24gHid,
                WirelessDeviceKind::Keyboard,
                None,
            ));
            // Query dongle first; stop once a live reading is obtained for this pair.
            break;
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_semico_reserved_device(device) {
        return;
    }
    let res = if is_semico_collection(device) {
        Ok("semico_aa55")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("SEMICO", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semico_spec_413_vectors() {
        let req = build_semico_request(65);
        assert_eq!(&req[..6], &[0x00, 0xAA, 0x55, 0xCC, 0x33, 0x0E]);
        assert_eq!(
            parse_semico_reply(&[0xAA, 0x55, 0xCC, 0x33, 0x0E, 0x55, 0x01]),
            Some((85, true))
        );
        assert_eq!(
            parse_semico_reply(&[0xAA, 0x55, 0xCC, 0x33, 0x0E, 0x55, 0x00]),
            Some((85, false))
        );
        assert_eq!(
            parse_semico_reply(&[0x00, 0xAA, 0x55, 0xCC, 0x33, 0x0E, 0x65, 0x01]),
            None
        );
    }
}
