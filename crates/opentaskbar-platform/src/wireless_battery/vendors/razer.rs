#![allow(clippy::undocumented_unsafe_blocks)]
use crate::wireless_battery::vendors::*;

pub const RAZER_PAYLOAD_LEN: usize = 90;
pub const RAZER_BUFFER_LEN: usize = 91;
pub const RAZER_STATUS_SUCCESS: u8 = 0x02;
pub const RAZER_COMMAND_CLASS_POWER: u8 = 0x07;
pub const RAZER_CMD_BATTERY: u8 = 0x80;
pub const RAZER_CMD_CHARGING: u8 = 0x84;

pub fn razer_xor_crc(payload: &[u8]) -> u8 {
    let payload = razer_normalize(payload);
    if payload.len() < RAZER_PAYLOAD_LEN {
        return 0;
    }
    let mut crc = 0u8;
    for &byte in &payload[2..=87] {
        crc ^= byte;
    }
    crc
}

pub fn razer_normalize(raw: &[u8]) -> &[u8] {
    if raw.len() >= RAZER_BUFFER_LEN && raw[0] == 0 && matches!(raw[1], 0x00..=0x03) {
        &raw[1..RAZER_BUFFER_LEN]
    } else if raw.len() >= RAZER_PAYLOAD_LEN {
        &raw[..RAZER_PAYLOAD_LEN]
    } else {
        raw
    }
}

pub fn razer_build_command(command: u8, transaction_id: u8, include_report_id: bool) -> Vec<u8> {
    let mut payload = vec![0u8; RAZER_PAYLOAD_LEN];
    payload[0] = 0x00;
    payload[1] = transaction_id;
    payload[5] = 0x02;
    payload[6] = RAZER_COMMAND_CLASS_POWER;
    payload[7] = command;
    payload[88] = razer_xor_crc(&payload);
    if !include_report_id {
        return payload;
    }
    let mut framed = vec![0u8; RAZER_BUFFER_LEN];
    framed[1..].copy_from_slice(&payload);
    framed
}

pub fn razer_parse_reply(raw: &[u8], expected_command: u8) -> Option<u8> {
    let payload = razer_normalize(raw);
    if payload.len() < RAZER_PAYLOAD_LEN
        || payload[0] != RAZER_STATUS_SUCCESS
        || payload[6] != RAZER_COMMAND_CLASS_POWER
        || payload[7] != expected_command
        || payload[88] != razer_xor_crc(payload)
    {
        return None;
    }
    Some(payload[9])
}

pub fn razer_reply_tx_id(raw: &[u8]) -> Option<u8> {
    let payload = razer_normalize(raw);
    (payload.len() >= RAZER_PAYLOAD_LEN).then_some(payload[1])
}

pub fn razer_level_01(raw: u8) -> f32 {
    clamp01(f32::from(raw) / 255.0)
}

// -- SteelSeries ------------------------------------------------------------

/// One correlated Razer feature exchange: the reply must carry the request's transaction id,
/// the power command class, the requested command, success status and a valid CRC.
pub fn razer_query(
    session: &HidSession,
    command: u8,
    transaction_id: u8,
    buffer_len: usize,
) -> Option<u8> {
    let mut request = razer_build_command(command, transaction_id, buffer_len >= RAZER_BUFFER_LEN);
    request.resize(buffer_len, 0);
    if !session.set_feature(&request) {
        return None;
    }
    unsafe { Sleep(15) };
    let mut response = vec![0u8; buffer_len];
    if !session.get_feature(&mut response) {
        return None;
    }
    if razer_reply_tx_id(&response)? != transaction_id {
        return None;
    }
    razer_parse_reply(&response, command)
}

pub fn probe_razer(devices: &[HidDevice], cancel: &AtomicBool) -> Vec<WirelessReading> {
    let mut result = Vec::new();
    // Keyed by physical identity: several Razer collections of one device (or a dongle
    // answering for every transaction id) never produce duplicate rows.
    let mut seen: HashSet<String> = HashSet::new();
    for device in devices
        .iter()
        .filter(|d| d.vid == 0x1532 && d.feature_len >= 90)
    {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let id = device.id("razer");
        if seen.contains(&id) {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, true) else {
            continue;
        };
        let buffer_len = (device.feature_len as usize).max(RAZER_BUFFER_LEN);
        // The transaction id selects the device slot (wired / HyperSpeed dongle variants);
        // the first slot that answers a correlated reply is this device's reading.
        for transaction_id in [0x1Fu8, 0x3F, 0xFF, 0x7F, 0x00] {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let Some(raw_level) =
                razer_query(&session, RAZER_CMD_BATTERY, transaction_id, buffer_len)
            else {
                continue;
            };
            let charging = razer_query(&session, RAZER_CMD_CHARGING, transaction_id, buffer_len)
                .is_some_and(|value| value != 0);
            let name = if device.product.trim().is_empty() {
                "Razer Wireless".to_owned()
            } else {
                device.product.trim().to_owned()
            };
            let kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
                device.vid,
                device.pid,
                &name,
                BatterySource::RazerHid,
                &id,
            );
            seen.insert(id.clone());
            // A successful, CRC-valid reply of 0 is a genuine empty battery (0%).
            result.push(reading_with_meta(
                id.clone(),
                name,
                razer_level_01(raw_level),
                true,
                charging,
                BatterySource::RazerHid,
                kind,
                None,
            ));
            break;
        }
    }
    result
}

// ---------------------------------------------------------------------------
// Sağlayıcı 5: SteelSeries HID
// ---------------------------------------------------------------------------
