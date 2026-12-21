//! BIGBIGWON / MOJHON wireless controllers (`413D:2104`, `E2B7:122C`).
//!
//! Implements wire specification §5.5 (HID readers `413D:2104` and `E2B7:122C`;
//! unpaired 3 s BLE advertisement scanning for `045E:0B12` Armor X Pro is left out to keep
//! polling bounded within the 800 ms gamepad budget and avoid adding extra WinRT dependencies).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{remaining_budget_ms, sum8};
use crate::wireless_battery::vendors::*;

pub const BIGBIGWON_VID: u16 = 0x413D;
pub const BIGBIGWON_ACTIVE_PID: u16 = 0x2104;
pub const MOJHON_VID: u16 = 0xE2B7;
pub const MOJHON_STORM2_PID: u16 = 0x122C;

pub fn is_bigbigwon_collection(device: &HidDevice) -> bool {
    if device.vid == BIGBIGWON_VID && device.pid == BIGBIGWON_ACTIVE_PID {
        return device.usage_page == 0xFF7A
            && device.usage == 0x0001
            && matches!(device.input_len, 64 | 65)
            && matches!(device.output_len, 64 | 65);
    }
    if device.vid == MOJHON_VID && device.pid == MOJHON_STORM2_PID {
        return device.usage_page == 0xFFAB && device.input_len == 65 && device.output_len == 65;
    }
    false
}

pub fn build_bigbigwon_request(cmd: u8, out_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; out_len.max(65)];
    req[0] = 0x00;
    req[1] = 0xA5;
    req[2] = 0x04;
    req[3] = cmd;
    req[4] = sum8(&req[1..4]);
    req
}

fn strip_a5_prefix(raw: &[u8]) -> &[u8] {
    if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0xA5 {
        &raw[1..]
    } else {
        raw
    }
}

/// Parses BIGBIGWON (`413D:2104`) / MOJHON (`E2B7:122C`) battery reply:
/// `A5 <len>=5..=64> 04 <pct 0..=100> <chg==1> ... <sum8>`.
pub fn parse_bigbigwon_battery_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let r = strip_a5_prefix(raw);
    if r.len() < 6 || r[0] != 0xA5 || r[2] != 0x04 {
        return None;
    }
    let frame_len = usize::from(r[1]);
    if frame_len < 6 || frame_len > r.len() {
        return None;
    }
    if sum8(&r[..frame_len - 1]) != r[frame_len - 1] {
        return None;
    }
    let pct = r[3];
    if pct > 100 {
        return None;
    }
    let chg = r[4] == 1;
    Some((pct, chg))
}

/// Parses optional BIGBIGWON model reply (`0xE2`): `A5 <len> E2 <prefix> <ascii> <sum8>`.
pub fn parse_bigbigwon_model_reply(raw: &[u8]) -> Option<String> {
    let r = strip_a5_prefix(raw);
    if r.len() < 6 || r[0] != 0xA5 || r[2] != 0xE2 {
        return None;
    }
    let frame_len = usize::from(r[1]);
    if frame_len < 6 || frame_len > r.len() || sum8(&r[..frame_len - 1]) != r[frame_len - 1] {
        return None;
    }
    let text = std::str::from_utf8(&r[4..frame_len - 1])
        .ok()?
        .trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!text.is_empty()).then(|| text.to_owned())
}

pub(crate) fn probe_bigbigwon(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if policy.listen_only {
        return Vec::new();
    }
    let has_any = devices
        .iter()
        .any(|d| !policy.is_vid_disabled(d.vid, &d.product) && is_bigbigwon_collection(d));
    if !has_any {
        return Vec::new();
    }

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_bigbigwon_collection(device)
            || policy.is_vid_disabled(device.vid, &device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let req = build_bigbigwon_request(0x04, usize::from(device.output_len));
        let mut buf = vec![0u8; usize::from(device.input_len).max(65)];
        let timeout = remaining_budget_ms(budget, 240).max(50);
        if let Some(n) = session.transact(
            &req,
            &mut buf,
            timeout,
            |pkt| parse_bigbigwon_battery_reply(pkt).is_some(),
            cancel,
        ) && let Some((pct, chg)) = parse_bigbigwon_battery_reply(&buf[..n])
        {
            let mut name = if !device.product.trim().is_empty() {
                device.product.trim().to_owned()
            } else if device.vid == MOJHON_VID {
                "MOJHON Storm 2".to_owned()
            } else {
                "BIGBIGWON Controller".to_owned()
            };
            if device.vid == BIGBIGWON_VID && !budget.expired(cancel) {
                let model_req = build_bigbigwon_request(0xE2, usize::from(device.output_len));
                let m_timeout = remaining_budget_ms(budget, 120).max(50);
                if let Some(mn) = session.transact(
                    &model_req,
                    &mut buf,
                    m_timeout,
                    |pkt| parse_bigbigwon_model_reply(pkt).is_some(),
                    cancel,
                ) && let Some(model) = parse_bigbigwon_model_reply(&buf[..mn])
                {
                    name = format!("BIGBIGWON {model}");
                }
            }
            seen.insert(device.id("hid"));
            result.push(reading_with_meta(
                device.id("gamepad"),
                name,
                percent_01(i32::from(pct)),
                true,
                chg,
                BatterySource::GamepadHid,
                WirelessDeviceKind::Gamepad,
                None,
            ));
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !matches!(device.vid, BIGBIGWON_VID | MOJHON_VID) {
        return;
    }
    let res = if is_bigbigwon_collection(device) {
        Ok("a5_sum8")
    } else if (device.vid == BIGBIGWON_VID && device.pid != BIGBIGWON_ACTIVE_PID)
        || (device.vid == MOJHON_VID && device.pid != MOJHON_STORM2_PID)
    {
        Err("pid")
    } else {
        Err("usage_page_or_length")
    };
    probe("BIGBIGWON", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bigbigwon_mojhon_spec_55_vectors_and_negative_cases() {
        // Spec vector: req A5 04 04 AD (prefixed with 0x00)
        let req = build_bigbigwon_request(0x04, 65);
        assert_eq!(&req[..5], &[0x00, 0xA5, 0x04, 0x04, 0xAD]);
        let model_req = build_bigbigwon_request(0xE2, 65);
        assert_eq!(&model_req[..5], &[0x00, 0xA5, 0x04, 0xE2, 0x8B]);

        // Spec vector: reply A5 06 04 53 01 03 -> 83%, charging=true
        assert_eq!(
            parse_bigbigwon_battery_reply(&[0xA5, 0x06, 0x04, 0x53, 0x01, 0x03]),
            Some((83, true))
        );
        // With leading 0x00
        assert_eq!(
            parse_bigbigwon_battery_reply(&[0x00, 0xA5, 0x06, 0x04, 0x64, 0x00, 0x13]),
            Some((100, false))
        );
        // Wrong checksum / >100 / wrong echo / short rejected
        assert_eq!(
            parse_bigbigwon_battery_reply(&[0xA5, 0x06, 0x04, 0x53, 0x01, 0x04]),
            None
        );
        assert_eq!(
            parse_bigbigwon_battery_reply(&[0xA5, 0x06, 0x04, 0x65, 0x00, 0x14]),
            None
        );
        assert_eq!(
            parse_bigbigwon_battery_reply(&[0xA5, 0x06, 0x05, 0x53, 0x01, 0x04]),
            None
        );
        assert_eq!(
            parse_bigbigwon_battery_reply(&[0xA5, 0x06, 0x04, 0x53, 0x01]),
            None
        );
    }
}
