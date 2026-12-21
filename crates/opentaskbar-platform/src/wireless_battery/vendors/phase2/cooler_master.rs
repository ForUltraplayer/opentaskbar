//! Cooler Master wireless mice (`2516:01B7` receiver, `0169` MM712 cable, `0167` MM731 cable).
//!
//! Implements wire specification §4.26 (3 `implement` entries):
//! - `iface 3, 0xFF0A`, `Output >= 4 && Input >= 13`.
//! - Request: `[0x00, 0x46, 0x81, 0x00, 0...]` padded to `OutputReportByteLength` (fallback 32B).
//! - Reply: `r.len >= 13 && r[0..2] == [0x47, 0x81]`, `r[2]` model (`0x50` MM712, `0x70` MM731),
//!   `r[10] <= 100` percent, `charging = (r[12] != 0) || is_cable`.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const COOLER_MASTER_VID: u16 = 0x2516;
pub const CM_RECEIVER_PID: u16 = 0x01B7;
pub const CM_MM712_CABLE_PID: u16 = 0x0169;
pub const CM_MM731_CABLE_PID: u16 = 0x0167;

pub fn is_cooler_master_reserved_device(device: &HidDevice) -> bool {
    device.vid == COOLER_MASTER_VID
        && matches!(
            device.pid,
            CM_RECEIVER_PID | CM_MM712_CABLE_PID | CM_MM731_CABLE_PID
        )
}

pub fn is_cooler_master_collection(device: &HidDevice) -> bool {
    is_cooler_master_reserved_device(device)
        && device.usage_page == 0xFF0A
        && device.output_len >= 4
        && device.input_len >= 13
        && path_matches_interface(&device.path, 3)
}

pub fn build_cooler_master_request(out_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; out_len.max(32)];
    req[..4].copy_from_slice(&[0x00, 0x46, 0x81, 0x00]);
    req
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoolerMasterBattery {
    pub model_code: u8,
    pub model_name: &'static str,
    pub model_key: &'static str,
    pub percent: u8,
    pub charging: bool,
}

pub fn parse_cooler_master_reply(raw: &[u8], is_cable: bool) -> Option<CoolerMasterBattery> {
    let r = if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0x47 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 13 || r[0] != 0x47 || r[1] != 0x81 || r[10] > 100 {
        return None;
    }
    let (model_name, model_key) = match r[2] {
        0x50 => ("Cooler Master MM712", "cm:2516:MM712"),
        0x70 => ("Cooler Master MM731", "cm:2516:MM731"),
        _ => ("Cooler Master Wireless Mouse", "cm:2516:MOUSE"),
    };
    Some(CoolerMasterBattery {
        model_code: r[2],
        model_name,
        model_key,
        percent: r[10],
        charging: r[12] != 0 || is_cable,
    })
}

pub(crate) fn probe_cooler_master(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut matched: Vec<(u8, &HidDevice)> = devices
        .iter()
        .filter(|d| is_cooler_master_collection(d))
        .map(|d| (u8::from(d.pid == CM_RECEIVER_PID), d))
        .collect();
    if matched.is_empty() {
        return Vec::new();
    }
    matched.sort_by_key(|&(rank, _)| rank);

    let mut answered_models: HashSet<&'static str> = HashSet::new();
    let mut result = Vec::new();

    for (_, device) in matched {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let is_cable = device.pid != CM_RECEIVER_PID;
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let req = build_cooler_master_request(usize::from(device.output_len));
        let mut buf = vec![0u8; usize::from(device.input_len).max(32)];
        for _ in 0..2 {
            if budget.expired(cancel) {
                break;
            }
            if let Some(n) = session.transact(
                &req,
                &mut buf,
                remaining_budget_ms(budget, 240).max(50),
                |p| parse_cooler_master_reply(p, is_cable).is_some(),
                cancel,
            ) && let Some(parsed) = parse_cooler_master_reply(&buf[..n], is_cable)
            {
                seen.insert(device.id("hid"));
                if answered_models.insert(parsed.model_key) {
                    result.push(reading_with_meta(
                        parsed.model_key.to_owned(),
                        parsed.model_name.to_owned(),
                        percent_01(i32::from(parsed.percent)),
                        true,
                        parsed.charging,
                        BatterySource::Keyboard24gHid,
                        WirelessDeviceKind::Mouse,
                        None,
                    ));
                }
                break;
            }
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_cooler_master_reserved_device(device) {
        return;
    }
    let res = if is_cooler_master_collection(device) {
        Ok("cooler_master_4681")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("CoolerMaster", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooler_master_spec_426_vectors() {
        // Spec vector: 47 81 50 00 00 00 00 00 00 00 58 00 01 -> MM712 88%, charging=true
        let rep = [
            0x47, 0x81, 0x50, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x58, 0x00, 0x01,
        ];
        assert_eq!(
            parse_cooler_master_reply(&rep, false),
            Some(CoolerMasterBattery {
                model_code: 0x50,
                model_name: "Cooler Master MM712",
                model_key: "cm:2516:MM712",
                percent: 88,
                charging: true,
            })
        );
        let mut mm731 = rep;
        mm731[2] = 0x70;
        mm731[12] = 0x00;
        assert_eq!(
            parse_cooler_master_reply(&mm731, false),
            Some(CoolerMasterBattery {
                model_code: 0x70,
                model_name: "Cooler Master MM731",
                model_key: "cm:2516:MM731",
                percent: 88,
                charging: false,
            })
        );
        mm731[10] = 101;
        assert_eq!(parse_cooler_master_reply(&mm731, false), None);
        assert_eq!(parse_cooler_master_reply(&rep[..12], false), None);
    }
}
