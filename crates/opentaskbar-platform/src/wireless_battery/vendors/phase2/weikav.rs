//! WEIKAV NUT108 custom SignalRGB firmware (`342D:E554`).
//!
//! Implements wire specification §4.9 (1 `implement` entry):
//! - `iface 2, 0xFF60:0x0061, In == 33 && Out == 33`.
//! - Request: 33B `[0x00, 0x2E, 0...]`.
//! - Reply (strip `0x00`): `r[0] == 0x2E && r[1] == 0x00 && r[2] <= 100 && r[3] == 6 (2.4G) &&`
//!   `r[4] == 2 (wireless) && r[5] == 2 (connected)`. `charging = (r[6] & 0x01) != 0` (`2` = full).
//!   Rejects USB mode (`r[3] == 0`) where firmware returns dummy `100`.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const WEIKAV_VID: u16 = 0x342D;
pub const WEIKAV_NUT108_PID: u16 = 0xE554;

pub fn is_weikav_reserved_device(device: &HidDevice) -> bool {
    device.vid == WEIKAV_VID && device.pid == WEIKAV_NUT108_PID
}

pub fn is_weikav_nut108_collection(device: &HidDevice) -> bool {
    is_weikav_reserved_device(device)
        && device.usage_page == 0xFF60
        && device.usage == 0x0061
        && device.input_len == 33
        && device.output_len == 33
        && path_matches_interface(&device.path, 2)
}

pub fn build_weikav_nut108_request() -> [u8; 33] {
    let mut req = [0u8; 33];
    req[1] = 0x2E;
    req
}

pub fn parse_weikav_nut108_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let r = if raw.len() == 33 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 7
        || r[0] != 0x2E
        || r[1] != 0x00
        || r[2] > 100
        || r[3] != 6
        || r[4] != 2
        || r[5] != 2
    {
        return None;
    }
    Some((r[2], (r[6] & 0x01) != 0))
}

pub(crate) fn probe_weikav(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices.iter().any(is_weikav_nut108_collection) {
        return Vec::new();
    }
    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_weikav_nut108_collection(device) || seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let req = build_weikav_nut108_request();
        let mut buf = [0u8; 33];
        if let Some(n) = session.transact(
            &req,
            &mut buf,
            remaining_budget_ms(budget, 250).max(50),
            |p| parse_weikav_nut108_reply(p).is_some(),
            cancel,
        ) && let Some((pct, chg)) = parse_weikav_nut108_reply(&buf[..n])
        {
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                "WEIKAV NUT108".to_owned()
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
    if !is_weikav_reserved_device(device) {
        return;
    }
    let res = if is_weikav_nut108_collection(device) {
        Ok("nut108_2e")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("WEIKAV", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weikav_nut108_spec_49_vectors_and_usb_rejection() {
        // 2E 00 48 06 02 02 01 -> 72%, charging=true
        assert_eq!(
            parse_weikav_nut108_reply(&[0x2E, 0x00, 0x48, 0x06, 0x02, 0x02, 0x01]),
            Some((72, true))
        );
        // 2E 00 64 06 02 02 02 -> 100%, charging=false (full)
        assert_eq!(
            parse_weikav_nut108_reply(&[0x2E, 0x00, 0x64, 0x06, 0x02, 0x02, 0x02]),
            Some((100, false))
        );
        // USB mode (r[3]==0) -> reject
        assert_eq!(
            parse_weikav_nut108_reply(&[0x2E, 0x00, 0x64, 0x00, 0x01, 0x03, 0x00]),
            None
        );
        // Stock firmware 0xFF / short -> reject
        assert_eq!(
            parse_weikav_nut108_reply(&[0x2E, 0x00, 0xFF, 0x06, 0x02, 0x02, 0x00]),
            None
        );
        assert_eq!(
            parse_weikav_nut108_reply(&[0x2E, 0x00, 0x48, 0x06, 0x02, 0x02]),
            None
        );
    }
}
