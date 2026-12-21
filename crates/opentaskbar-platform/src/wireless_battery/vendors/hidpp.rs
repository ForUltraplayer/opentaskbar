use crate::wireless_battery::vendors::*;

pub fn hidpp_root_request(device_index: u8, feature: u16, report_len: usize) -> Vec<u8> {
    hidpp_feature_request(
        device_index,
        0x00,
        0x00,
        &[(feature >> 8) as u8, feature as u8, 0],
        report_len,
    )
}

pub fn hidpp_feature_request(
    device_index: u8,
    feature_index: u8,
    function: u8,
    params: &[u8; 3],
    report_len: usize,
) -> Vec<u8> {
    let mut packet = vec![0u8; report_len];
    packet[0] = if report_len == 7 {
        HIDPP_SHORT_REPORT
    } else {
        HIDPP_LONG_REPORT
    };
    packet[1] = device_index;
    packet[2] = feature_index;
    packet[3] = ((function & 0x0F) << 4) | (HIDPP_SOFTWARE_ID & 0x0F);
    packet[4..7].copy_from_slice(params);
    packet
}

pub fn hidpp_is_error(reply: &[u8]) -> bool {
    reply.len() >= 4
        && matches!(reply[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
        && matches!(reply[2], 0x8F | 0xFF)
}

pub fn hidpp_parse_feature_index(reply: &[u8], device_index: u8) -> Option<u8> {
    if reply.len() < 5
        || !matches!(reply[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
        || reply[1] != device_index
        || reply[2] != 0
        || (reply[3] & 0x0F) != (HIDPP_SOFTWARE_ID & 0x0F)
    {
        return None;
    }
    let index = reply[4];
    if index == 0 { None } else { Some(index) }
}

pub fn hidpp_parse_unified(
    reply: &[u8],
    device_index: u8,
    feature_index: u8,
) -> Option<(f32, bool)> {
    if reply.len() < 7
        || !matches!(reply[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
        || reply[1] != device_index
        || reply[2] != feature_index
    {
        return None;
    }
    let soc = i32::from(reply[4]);
    let coarse = reply[5];
    let charging_status = reply[6];
    let percent = if (1..=100).contains(&soc) {
        soc
    } else if coarse != 0 {
        if coarse & 0x08 != 0 {
            90
        } else if coarse & 0x04 != 0 {
            50
        } else if coarse & 0x02 != 0 {
            20
        } else if coarse & 0x01 != 0 {
            5
        } else {
            return None;
        }
    } else if soc == 0 && (1..=4).contains(&charging_status) {
        0
    } else {
        return None;
    };
    Some((percent_01(percent), (1..=4).contains(&charging_status)))
}

pub fn hidpp_parse_status(
    reply: &[u8],
    device_index: u8,
    feature_index: u8,
) -> Option<(f32, bool)> {
    hidpp_parse_status_v2(reply, device_index, feature_index)
}

pub fn estimate_percent_from_voltage_mv(mv: i32) -> i32 {
    logitech_voltage_to_percent(mv)
}

pub fn hidpp_parse_voltage(
    reply: &[u8],
    device_index: u8,
    feature_index: u8,
) -> Option<(f32, bool, i32)> {
    hidpp_parse_voltage_v2(reply, device_index, feature_index)
}

pub fn hidpp_headset_default_name(pid: u16) -> Option<&'static str> {
    match pid {
        0x0A5B => Some("Logitech G933"),
        0x0A66 => Some("Logitech G533"),
        0x0A87 => Some("Logitech G935"),
        0x0AB5 | 0x0AFE => Some("Logitech G733"),
        0x0ABA => Some("Logitech G PRO X Wireless"),
        0x0AC4 => Some("Logitech G535"),
        _ => None,
    }
}

pub fn hidpp_is_adc_headset(pid: u16) -> bool {
    matches!(
        pid,
        0x0A5B | 0x0A66 | 0x0A87 | 0x0AB5 | 0x0AFE | 0x0ABA | 0x0AC4
    )
}

pub fn hidpp_is_headset_pid(pid: u16) -> bool {
    hidpp_headset_default_name(pid).is_some()
}

fn interpolate_mv_curve(mv: i32, curve: &[(i32, i32)]) -> i32 {
    if mv <= curve[0].0 {
        return curve[0].1;
    }
    for pair in curve.windows(2) {
        let ((v0, p0), (v1, p1)) = (pair[0], pair[1]);
        if mv <= v1 && v1 > v0 {
            let num = (mv - v0) * (p1 - p0);
            let den = v1 - v0;
            return (p0 + (num + den / 2) / den).clamp(0, 100);
        }
    }
    curve[curve.len() - 1].1
}

/// Converts a HID++ 2.0 `0x1F20` ADC Measurement reading (millivolts) into a battery
/// percentage using the per-model piecewise linear curve.
pub fn hidpp_adc_percent_from_mv(pid: u16, mv: i32) -> i32 {
    // G933 / G935 / G733 (0A5B, 0A87, 0AB5, 0AFE) 8-point calibration table.
    const CURVE_G935: [(i32, i32); 8] = [
        (3150, 0),
        (3300, 5),
        (3500, 10),
        (3650, 20),
        (3750, 40),
        (3850, 60),
        (3950, 80),
        (4100, 100),
    ];
    // G533 (0A66) 6-point calibration table.
    const CURVE_G533: [(i32, i32); 6] = [
        (3330, 0),
        (3680, 5),
        (3750, 20),
        (3790, 30),
        (3850, 50),
        (4200, 100),
    ];
    // G535 (0AC4) 6-point calibration table.
    const CURVE_G535: [(i32, i32); 6] = [
        (3310, 0),
        (3664, 5),
        (3730, 20),
        (3766, 30),
        (3817, 50),
        (4175, 100),
    ];
    // G PRO X Wireless (0ABA) 6-point calibration table.
    const CURVE_PRO_X: [(i32, i32); 6] = [
        (3320, 0),
        (3670, 5),
        (3740, 20),
        (3780, 30),
        (3830, 50),
        (4150, 100),
    ];

    match pid {
        0x0A5B | 0x0A87 | 0x0AB5 | 0x0AFE => interpolate_mv_curve(mv, &CURVE_G935),
        0x0A66 => interpolate_mv_curve(mv, &CURVE_G533),
        0x0AC4 => interpolate_mv_curve(mv, &CURVE_G535),
        0x0ABA => interpolate_mv_curve(mv, &CURVE_PRO_X),
        _ => estimate_percent_from_voltage_mv(mv),
    }
}

/// Parses a HID++ 2.0 feature `0x1F20` (ADC Measurement) reply: bytes 4..6 = big-endian mV,
/// byte 6 = status (`0x01` discharging, `0x03` charging, `0x07` full/charged, `0x00`/`0xFF`
/// = headset off/asleep).
pub fn hidpp_parse_adc(
    reply: &[u8],
    device_index: u8,
    feature_index: u8,
    pid: u16,
) -> Option<(f32, bool, i32)> {
    if reply.len() < 7
        || !matches!(reply[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
        || reply[1] != device_index
        || reply[2] != feature_index
    {
        return None;
    }
    let mv = (i32::from(reply[4]) << 8) | i32::from(reply[5]);
    let min_mv = if pid == 0x0A66 { 3330 } else { 2500 };
    match reply[6] {
        0x01 => {
            if !(min_mv..=4600).contains(&mv) {
                return None;
            }
            Some((percent_01(hidpp_adc_percent_from_mv(pid, mv)), false, mv))
        }
        0x03 => {
            if !(min_mv..=4600).contains(&mv) {
                return None;
            }
            Some((percent_01(hidpp_adc_percent_from_mv(pid, mv)), true, mv))
        }
        0x07 => Some((percent_01(100), false, mv)),
        _ => None,
    }
}

pub fn hidpp_headset_matches(device: &HidDevice) -> bool {
    if device.vid != 0x046D || is_logitech_webcam(device.pid) {
        return false;
    }
    // Gaming headsets expose HID++ long (20 B) reports on 0xFF43:0202 or (G535) 0x000C:0001 iface 3.
    let long_20 = device.input_len == 20 || device.output_len == 20;
    if !long_20 {
        return false;
    }
    if device.pid == 0x0A66 {
        return device.usage_page == 0xFF43
            && device.usage == 0x0202
            && hid_interface_number(&device.path).is_none_or(|mi| mi == 3);
    }
    if matches!(
        device.pid,
        0x0A5B | 0x0A87 | 0x0AB5 | 0x0AFE | 0x0ABA | 0x0AC4
    ) && device.usage_page == 0xFF43
        && device.usage == 0x0202
    {
        return true;
    }
    device.pid == 0x0AC4
        && device.usage_page == 0x000C
        && device.usage == 0x0001
        && hid_interface_number(&device.path) == Some(3)
}

pub fn hidpp_matches(device: &HidDevice) -> bool {
    logitech_hidpp_matches(device) || hidpp_headset_matches(device)
}

pub fn hidpp_transact(
    session: &HidSession,
    request: &[u8],
    response: &mut [u8],
    device_index: u8,
    expected_feature: u8,
    _budget: &Budget,
    cancel: &AtomicBool,
) -> Option<usize> {
    let validator = |packet: &[u8]| {
        packet.len() >= 4
            && matches!(packet[0], HIDPP_SHORT_REPORT | HIDPP_LONG_REPORT)
            && packet[1] == device_index
            && ((packet[2] == expected_feature && packet[3] == request[3])
                || (hidpp_is_error(packet) && packet.get(3..5) == request.get(2..4)))
    };
    let len = session.transact(request, response, 180, validator, cancel)?;
    if hidpp_is_error(&response[..len]) {
        None
    } else {
        Some(len)
    }
}

pub fn hidpp_resolve_feature(
    session: &HidSession,
    device_index: u8,
    feature: u16,
    report_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<u8> {
    let request = hidpp_root_request(device_index, feature, report_len);
    let mut response = vec![0u8; report_len.max(20)];
    let len = hidpp_transact(
        session,
        &request,
        &mut response,
        device_index,
        0x00,
        budget,
        cancel,
    )?;
    hidpp_parse_feature_index(&response[..len], device_index)
}

#[allow(clippy::too_many_arguments)]
pub fn hidpp_query_feature<T>(
    session: &HidSession,
    device_index: u8,
    feature: u16,
    function: u8,
    report_len: usize,
    response_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
    parse: impl FnOnce(&[u8], u8, u8) -> Option<T>,
) -> Option<T> {
    let index = hidpp_resolve_feature(session, device_index, feature, report_len, budget, cancel)?;
    let request = hidpp_feature_request(device_index, index, function, &[0, 0, 0], report_len);
    let mut response = vec![0u8; response_len];
    let len = hidpp_transact(
        session,
        &request,
        &mut response,
        device_index,
        index,
        budget,
        cancel,
    )?;
    parse(&response[..len], device_index, index)
}

/// HID++ 2.0 feature `0x0005` (DeviceName): function 0 returns the name length, function 1
/// returns the next chunk starting at the given character index.
pub fn hidpp_query_name(
    session: &HidSession,
    device_index: u8,
    report_len: usize,
    response_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<String> {
    let index = hidpp_resolve_feature(
        session,
        device_index,
        HIDPP_FEATURE_DEVICE_NAME,
        report_len,
        budget,
        cancel,
    )?;
    let mut response = vec![0u8; response_len.max(report_len)];
    let request = hidpp_feature_request(device_index, index, 0x00, &[0, 0, 0], report_len);
    let len = hidpp_transact(
        session,
        &request,
        &mut response,
        device_index,
        index,
        budget,
        cancel,
    )?;
    if len < 5 {
        return None;
    }
    let count = usize::from(response[4]).min(64);
    let mut bytes = Vec::with_capacity(count);
    while bytes.len() < count {
        if budget.expired(cancel) {
            return None;
        }
        let request = hidpp_feature_request(
            device_index,
            index,
            0x01,
            &[bytes.len() as u8, 0, 0],
            report_len,
        );
        let len = hidpp_transact(
            session,
            &request,
            &mut response,
            device_index,
            index,
            budget,
            cancel,
        )?;
        let chunk = response.get(4..len)?;
        if chunk.is_empty() {
            break;
        }
        let take = (count - bytes.len()).min(chunk.len());
        bytes.extend_from_slice(&chunk[..take]);
    }
    let name = String::from_utf8_lossy(&bytes)
        .trim_matches(char::from(0))
        .trim()
        .to_owned();
    (!name.is_empty()).then_some(name)
}

fn probe_logitech_headsets_with_budget(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
) -> Vec<WirelessReading> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for device in devices
        .iter()
        .filter(|d| hidpp_is_headset_pid(d.pid) && hidpp_headset_matches(d))
    {
        if budget.expired(cancel) {
            break;
        }
        let report_len = if device.output_len == 20 || device.input_len == 20 {
            20
        } else {
            7
        };
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        for &device_index in &[0xFFu8, 0x01u8] {
            if budget.expired(cancel) {
                break;
            }
            let key = (device.id("receiver"), device_index);
            if seen.contains(&key) {
                continue;
            }
            let response_len = device.input_len.max(report_len as u16) as usize;
            let pid = device.pid;
            let query_adc = || {
                hidpp_query_feature(
                    &session,
                    device_index,
                    HIDPP_FEATURE_ADC_MEASUREMENT,
                    0x00,
                    report_len,
                    response_len,
                    budget,
                    cancel,
                    |reply, dev_idx, feat_idx| hidpp_parse_adc(reply, dev_idx, feat_idx, pid),
                )
                .map(|(percent, is_charging, _)| (percent, is_charging))
            };
            let query_standard = || {
                hidpp_query_feature(
                    &session,
                    device_index,
                    HIDPP_FEATURE_UNIFIED_BATTERY,
                    0x01,
                    report_len,
                    response_len,
                    budget,
                    cancel,
                    hidpp_parse_unified,
                )
                .or_else(|| {
                    hidpp_query_feature(
                        &session,
                        device_index,
                        HIDPP_FEATURE_BATTERY_STATUS,
                        0x00,
                        report_len,
                        response_len,
                        budget,
                        cancel,
                        hidpp_parse_status,
                    )
                })
                .or_else(|| {
                    hidpp_query_feature(
                        &session,
                        device_index,
                        HIDPP_FEATURE_BATTERY_VOLTAGE,
                        0x00,
                        report_len,
                        response_len,
                        budget,
                        cancel,
                        hidpp_parse_voltage,
                    )
                    .map(|(percent, is_charging, _)| (percent, is_charging))
                })
            };
            let query_adc_fixed = || -> Option<(f32, bool)> {
                let (feat_idx, fnsw) = match pid {
                    0x0A66 => (0x07u8, 0x01u8),
                    0x0AC4 => (0x05u8, 0x0Du8),
                    _ => return None,
                };
                let mut req = vec![0u8; report_len.max(20)];
                req[0] = HIDPP_LONG_REPORT;
                req[1] = device_index;
                req[2] = feat_idx;
                req[3] = fnsw;
                let mut resp = vec![0u8; response_len.max(20)];
                let len = hidpp_transact(
                    &session,
                    &req,
                    &mut resp,
                    device_index,
                    feat_idx,
                    budget,
                    cancel,
                )?;
                hidpp_parse_adc(&resp[..len], device_index, feat_idx, pid)
                    .map(|(percent, is_charging, _)| (percent, is_charging))
            };
            let level = if hidpp_is_adc_headset(pid) {
                query_adc().or_else(query_adc_fixed).or_else(query_standard)
            } else {
                query_standard().or_else(query_adc)
            };
            if let Some((percent, is_charging)) = level {
                seen.insert(key);
                let paired_name = hidpp_query_name(
                    &session,
                    device_index,
                    report_len,
                    response_len,
                    budget,
                    cancel,
                );
                let name = paired_name.unwrap_or_else(|| {
                    if !device.product.trim().is_empty() {
                        device.product.trim().to_owned()
                    } else if let Some(default) = hidpp_headset_default_name(pid) {
                        default.to_owned()
                    } else {
                        "Logitech Wireless".to_owned()
                    }
                });
                let id = format!("{}:{device_index:02X}", device.id("logitech"));
                let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
                    device.vid,
                    device.pid,
                    &name,
                    BatterySource::LogitechHidPlusPlus,
                    &id,
                );
                result.push(reading_with_meta(
                    id,
                    name,
                    percent,
                    true,
                    is_charging,
                    BatterySource::LogitechHidPlusPlus,
                    kind,
                    None,
                ));
            }
        }
    }
    result
}

pub(crate) fn probe_logitech_with_budget(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
) -> Vec<WirelessReading> {
    let mut result = probe_logitech_hidpp_with_budget(devices, budget, cancel);
    if !budget.expired(cancel) {
        result.extend(probe_logitech_headsets_with_budget(devices, budget, cancel));
    }
    result
}

pub fn probe_logitech(devices: &[HidDevice], cancel: &AtomicBool) -> Vec<WirelessReading> {
    let budget = Budget::new(950);
    probe_logitech_with_budget(devices, &budget, cancel)
}

// ---------------------------------------------------------------------------
// Sağlayıcı 4: Razer 90 bayt feature report
// ---------------------------------------------------------------------------
