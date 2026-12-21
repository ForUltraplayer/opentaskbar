//! NVIDIA SHIELD Controller 2017 (`0955:7214`, BT or USB).
//!
//! Implements wire specification §5.7 (1 `implement` entry):
//! - 33B output report `0x04`: `[0x04, cmd, 0...]`.
//! - Replies (`33B` or `65B`): `r[0] == 0x03 && r[1] == cmd && r[2] == 0x00`.
//!   - `cmd = 0x07` battery -> `r[14]` (`<= 100`)
//!   - `cmd = 0x3A` charger -> `r[3] <= 1 && r[4] <= 2 && r[5] in {0,1,2,3,8} && !(r[3]!=0 && r[5]==0)`,
//!     `charging = (r[3] != 0 && r[5] == 2)`
//!   - `cmd = 0x10` board serial -> `r[5..19]` (14B hex, re-read every poll to detect USB swap).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::remaining_budget_ms;
use crate::wireless_battery::vendors::*;

pub const NVIDIA_VID: u16 = 0x0955;
pub const SHIELD_2017_PID: u16 = 0x7214;

pub fn is_shield_collection(device: &HidDevice) -> bool {
    device.vid == NVIDIA_VID
        && device.pid == SHIELD_2017_PID
        && device.output_len >= 33
        && device.input_len >= 33
}

pub fn build_shield_request(cmd: u8, out_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; out_len.max(33)];
    req[0] = 0x04;
    req[1] = cmd;
    req
}

pub fn parse_shield_battery_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() <= 14 || raw[0] != 0x03 || raw[1] != 0x07 || raw[2] != 0x00 || raw[14] > 100 {
        return None;
    }
    Some(raw[14])
}

pub fn parse_shield_charger_reply(raw: &[u8]) -> Option<bool> {
    if raw.len() <= 5 || raw[0] != 0x03 || raw[1] != 0x3A || raw[2] != 0x00 {
        return None;
    }
    if raw[3] > 1
        || raw[4] > 2
        || !matches!(raw[5], 0 | 1 | 2 | 3 | 8)
        || (raw[3] != 0 && raw[5] == 0)
    {
        return None;
    }
    Some(raw[3] != 0 && raw[5] == 2)
}

pub fn parse_shield_serial_reply(raw: &[u8]) -> Option<String> {
    if raw.len() < 19 || raw[0] != 0x03 || raw[1] != 0x10 || raw[2] != 0x00 {
        return None;
    }
    if !raw[5..19].iter().any(|&b| b != 0) {
        return None;
    }
    let mut hex = String::with_capacity(28);
    for &b in &raw[5..19] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02X}");
    }
    Some(hex)
}

pub(crate) fn probe_nvidia_shield(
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
        .any(|d| !policy.is_vid_disabled(d.vid, &d.product) && is_shield_collection(d));
    if !has_any {
        return Vec::new();
    }

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_shield_collection(device)
            || policy.is_vid_disabled(device.vid, &device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let out_len = usize::from(device.output_len).max(33);
        let in_len = usize::from(device.input_len).max(65);
        let mut buf = vec![0u8; in_len];

        let bat_req = build_shield_request(0x07, out_len);
        let Some(bn) = session.transact(
            &bat_req,
            &mut buf,
            remaining_budget_ms(budget, 250).max(50),
            |pkt| parse_shield_battery_reply(pkt).is_some(),
            cancel,
        ) else {
            continue;
        };
        let Some(pct) = parse_shield_battery_reply(&buf[..bn]) else {
            continue;
        };

        let mut charging = false;
        if !budget.expired(cancel) {
            let chg_req = build_shield_request(0x3A, out_len);
            if let Some(cn) = session.transact(
                &chg_req,
                &mut buf,
                remaining_budget_ms(budget, 200).max(50),
                |pkt| parse_shield_charger_reply(pkt).is_some(),
                cancel,
            ) && let Some(c) = parse_shield_charger_reply(&buf[..cn])
            {
                charging = c;
            }
        }

        let mut id = device.id("gamepad");
        if !budget.expired(cancel) {
            let ser_req = build_shield_request(0x10, out_len);
            if let Some(sn) = session.transact(
                &ser_req,
                &mut buf,
                remaining_budget_ms(budget, 200).max(50),
                |pkt| parse_shield_serial_reply(pkt).is_some(),
                cancel,
            ) && let Some(serial) = parse_shield_serial_reply(&buf[..sn])
            {
                id = build_device_id(
                    "gamepad",
                    NVIDIA_VID,
                    SHIELD_2017_PID,
                    &serial,
                    &device.path,
                );
            }
        }

        seen.insert(device.id("hid"));
        let name = if device.product.trim().is_empty() {
            "NVIDIA SHIELD Controller".to_owned()
        } else {
            device.product.trim().to_owned()
        };
        result.push(reading_with_meta(
            id,
            name,
            percent_01(i32::from(pct)),
            true,
            charging,
            BatterySource::GamepadHid,
            WirelessDeviceKind::Gamepad,
            None,
        ));
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if device.vid != NVIDIA_VID || device.pid != SHIELD_2017_PID {
        return;
    }
    let res = if is_shield_collection(device) {
        Ok("shield_2017")
    } else {
        Err("report_length")
    };
    probe("NvidiaShield", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidia_shield_spec_57_vectors_and_edge_cases() {
        let req = build_shield_request(0x07, 33);
        assert_eq!(req.len(), 33);
        assert_eq!(&req[..3], &[0x04, 0x07, 0x00]);

        // Spec vector: battery 03 07 00 ... [14]=4E -> 78%
        let mut bat = [0u8; 33];
        bat[0] = 0x03;
        bat[1] = 0x07;
        bat[14] = 0x4E;
        assert_eq!(parse_shield_battery_reply(&bat), Some(78));
        bat[14] = 0;
        assert_eq!(parse_shield_battery_reply(&bat), Some(0));
        bat[14] = 100;
        assert_eq!(parse_shield_battery_reply(&bat), Some(100));
        bat[14] = 101;
        assert_eq!(parse_shield_battery_reply(&bat), None);
        bat[14] = 50;
        bat[2] = 0x01; // non-zero status
        assert_eq!(parse_shield_battery_reply(&bat), None);
        assert_eq!(parse_shield_battery_reply(&bat[..14]), None);

        // Spec vector: charger 03 3A 00 01 01 02 ... -> charging=true
        let mut chg = [0u8; 33];
        chg[..6].copy_from_slice(&[0x03, 0x3A, 0x00, 0x01, 0x01, 0x02]);
        assert_eq!(parse_shield_charger_reply(&chg), Some(true));
        chg[5] = 0x03; // full / not actively charging
        assert_eq!(parse_shield_charger_reply(&chg), Some(false));
        chg[5] = 0x00; // invalid combination (r[3]!=0 && r[5]==0)
        assert_eq!(parse_shield_charger_reply(&chg), None);
        chg[3] = 0;
        assert_eq!(parse_shield_charger_reply(&chg), Some(false));

        // Board serial 03 10 00 ... [5..19]
        let mut ser = [0u8; 33];
        ser[..6].copy_from_slice(&[0x03, 0x10, 0x00, 0x00, 0x00, 0xAB]);
        let s = parse_shield_serial_reply(&ser).expect("serial");
        assert_eq!(s.len(), 28);
        assert!(s.starts_with("AB"));
    }
}
