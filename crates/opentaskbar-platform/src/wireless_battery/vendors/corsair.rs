//! Corsair Bragi v1 (single-slot, cables, bare-framing receivers, SLIPSTREAM multi-slot hubs),
//! SLIPSTREAM v2 / SABRE v3 (`2B1B/2B0F/2B21/2B1C/2B42/2B43`), and CompX SABRE v2 PRO protocol
//! implementation (Bugs C1-C5 + wire addendum §3.4; headsets `FFC5`/`FFC2` are handled separately).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::*;

pub const BRAGI_USAGE: u16 = 0x0001;
pub const BRAGI_PROPERTY_PAIRED_PID: u16 = 0x0012;
pub const BRAGI_PROPERTY_LINKED_SLOTS: u16 = 0x0036;

/// Deferred PID: excluded from active probing; used only as property `0x12` paired name lookup.
pub const CORSAIR_DARK_CORE_PRO_SE_CABLE_DEFERRED_PID: u16 = 0x1B7E;

/// Katar Pro Wireless (AA cells): never query charge-state property `0x10` (wire §3.4).
pub const CORSAIR_KATAR_PRO_RX_PID: u16 = 0x1B94;

/// SLIPSTREAM v2 & SABRE v3 PIDs on `0xFF42:0x0001` (Bug C1 + wire §3.4).
pub const CORSAIR_SLIPSTREAM_V2_RX_PID: u16 = 0x2B1B;
pub const CORSAIR_SABRE_V3_RX_PID: u16 = 0x2B42;
pub const CORSAIR_SABRE_V3_CABLE_PID: u16 = 0x2B43;
const CORSAIR_SLIPSTREAM_V2_CABLE_PIDS: &[u16] = &[0x2B0F, 0x2B21, 0x2B1C];

/// SLIPSTREAM multi-slot hub receivers supporting property `0x36` bitmap and slots `1..=7`.
const CORSAIR_SLIPSTREAM_HUB_PIDS: &[u16] = &[0x1BA6, 0x1BDC, 0x2B00];

/// Bragi v1 receivers requiring bare 64-byte request framing and double-header reply stripping (C4).
const CORSAIR_BRAGI_BARE_RECEIVER_PIDS: &[u16] = &[0x1B7F, 0x2B07];

/// Bragi v1 single-slot wireless receivers.
const CORSAIR_BRAGI_SINGLE_RECEIVER_PIDS: &[u16] = &[0x1B62, 0x1B65, 0x1B66, 0x1B81, 0x1B94];

/// Bragi v1 USB-cabled wireless mice and keyboards (excludes deferred `0x1B7E`).
const CORSAIR_BRAGI_CABLE_PIDS: &[u16] = &[
    0x1B4C, 0x1B5E, 0x1B6E, 0x1B80, 0x1B98, 0x1BAB, 0x1BB2, 0x1BB5, 0x1BB6, 0x1BB8, 0x1BD3, 0x1BD6,
    0x1BDB, 0x1BF1, 0x1BF2, 0x2B02, 0x2B04, 0x2B08, 0x2B10, 0x2B11, 0x2B22, 0x2B23, 0x2B2E, 0x2B32,
];

/// Corsair SABRE v2 PRO mice and receivers using 17-byte CompX on `FF02:0002` (Bug C1).
const CORSAIR_COMPX_PIDS: &[u16] = &[0x2B2A, 0x2B28, 0x2B34, 0x2B29, 0x2B35, 0x2B25];

/// Headset PID ranges explicitly excluded from mouse/keyboard Bragi probing.
pub fn is_corsair_excluded_headset_pid(pid: u16) -> bool {
    corsair_headset_profile(pid).is_some()
        || (0x0A3D..=0x0A97).contains(&pid)
        || (0x2A02..=0x2A1A).contains(&pid)
        || (0x1B23..=0x1B2A).contains(&pid)
}

pub fn is_corsair_slipstream_hub_pid(pid: u16) -> bool {
    CORSAIR_SLIPSTREAM_HUB_PIDS.contains(&pid)
}

pub fn is_corsair_bragi_bare_pid(pid: u16) -> bool {
    CORSAIR_BRAGI_BARE_RECEIVER_PIDS.contains(&pid)
}

pub fn is_corsair_bragi_v1_pid(pid: u16) -> bool {
    if pid == CORSAIR_DARK_CORE_PRO_SE_CABLE_DEFERRED_PID || is_corsair_excluded_headset_pid(pid) {
        return false;
    }
    CORSAIR_SLIPSTREAM_HUB_PIDS.contains(&pid)
        || CORSAIR_BRAGI_BARE_RECEIVER_PIDS.contains(&pid)
        || CORSAIR_BRAGI_SINGLE_RECEIVER_PIDS.contains(&pid)
        || CORSAIR_BRAGI_CABLE_PIDS.contains(&pid)
}

pub fn is_corsair_compx_pid(pid: u16) -> bool {
    CORSAIR_COMPX_PIDS.contains(&pid)
}

pub fn is_corsair_slipstream_v2_pid(pid: u16) -> bool {
    matches!(
        pid,
        CORSAIR_SLIPSTREAM_V2_RX_PID | CORSAIR_SABRE_V3_RX_PID | CORSAIR_SABRE_V3_CABLE_PID
    ) || CORSAIR_SLIPSTREAM_V2_CABLE_PIDS.contains(&pid)
}

pub fn is_corsair_bragi_v1_collection(device: &HidDevice) -> bool {
    device.vid == CORSAIR_VID
        && is_corsair_bragi_v1_pid(device.pid)
        && device.usage_page == BRAGI_USAGE_PAGE
        && device.usage == BRAGI_USAGE
        && matches!(device.input_len, 64 | 65)
        && matches!(device.output_len, 64 | 65)
}

/// Wire addendum §3.4 collection matching for SLIPSTREAM v2 (`2B1B` 65B, cables `2B0F/2B21/2B1C`
/// default 1025B) and SABRE v3 (`2B42` 513B, `2B43` 65B) on `0xFF42:0x0001` only.
pub fn is_corsair_slipstream_v2_collection(device: &HidDevice) -> bool {
    if device.vid != CORSAIR_VID
        || !is_corsair_slipstream_v2_pid(device.pid)
        || device.usage_page != BRAGI_USAGE_PAGE
        || device.usage != BRAGI_USAGE
    {
        return false;
    }
    match device.pid {
        CORSAIR_SLIPSTREAM_V2_RX_PID | CORSAIR_SABRE_V3_CABLE_PID => {
            matches!(device.output_len, 64 | 65) && device.input_len >= 64
        }
        CORSAIR_SABRE_V3_RX_PID => device.output_len >= 513 && device.input_len >= 64,
        _ => device.output_len >= 65 && device.input_len >= 64,
    }
}

pub fn is_corsair_compx_collection(device: &HidDevice) -> bool {
    device.vid == CORSAIR_VID
        && is_corsair_compx_pid(device.pid)
        && device.usage_page == 0xFF02
        && device.usage == 0x0002
        && usize::from(device.input_len) == COMPX_REPORT_LEN
        && usize::from(device.output_len) == COMPX_REPORT_LEN
}

/// Model name and device kind for Corsair paired cable PIDs (property `0x12`), receivers, and CompX.
pub fn corsair_model_info(pid: u16) -> Option<(&'static str, WirelessDeviceKind)> {
    match pid {
        // Cables (also returned by property 0x12 for paired SLIPSTREAM devices)
        0x1B4C => Some(("Corsair Ironclaw RGB Wireless", WirelessDeviceKind::Mouse)),
        0x1B5E => Some(("Corsair Harpoon RGB Wireless", WirelessDeviceKind::Mouse)),
        0x1B6E => Some(("Corsair K57 RGB Wireless", WirelessDeviceKind::Keyboard)),
        0x1B7E => Some(("Corsair Dark Core RGB Pro SE", WirelessDeviceKind::Mouse)),
        0x1B80 => Some(("Corsair Dark Core RGB Pro", WirelessDeviceKind::Mouse)),
        0x1B98 => Some(("Corsair Sabre RGB Pro Wireless", WirelessDeviceKind::Mouse)),
        0x1BAB => Some(("Corsair K100 Air Wireless", WirelessDeviceKind::Keyboard)),
        0x1BB2 => Some(("Corsair Darkstar Wireless", WirelessDeviceKind::Mouse)),
        0x1BB5 | 0x1BD6 => Some(("Corsair M65 RGB Ultra Wireless", WirelessDeviceKind::Mouse)),
        0x1BB6 | 0x1BD3 => Some((
            "Corsair K70 Pro Mini Wireless",
            WirelessDeviceKind::Keyboard,
        )),
        0x1BB8 => Some(("Corsair Nightsabre Wireless", WirelessDeviceKind::Mouse)),
        0x1BDB => Some((
            "Corsair Scimitar RGB Elite Wireless",
            WirelessDeviceKind::Mouse,
        )),
        0x1BF1 | 0x1BFB | 0x2B08 => Some(("Corsair M75 Wireless", WirelessDeviceKind::Mouse)),
        0x1BF2 => Some(("Corsair M75 Air", WirelessDeviceKind::Mouse)),
        0x2B02 => Some((
            "Corsair K70 Core TKL Wireless",
            WirelessDeviceKind::Keyboard,
        )),
        0x2B04 => Some(("Corsair MAKR 75", WirelessDeviceKind::Keyboard)),
        0x2B10 | 0x2B11 | 0x2B23 => {
            Some(("Corsair K65 PLUS Wireless", WirelessDeviceKind::Keyboard))
        }
        0x2B22 => Some((
            "Corsair Scimitar Elite Wireless SE",
            WirelessDeviceKind::Mouse,
        )),
        0x2B2E => Some(("Corsair Harpoon V2 Wireless", WirelessDeviceKind::Mouse)),
        0x2B32 => Some(("Corsair Ironclaw Wireless SE", WirelessDeviceKind::Mouse)),
        // Receivers
        0x1B62 => Some(("Corsair K57 RGB Wireless", WirelessDeviceKind::Keyboard)),
        0x1B65 => Some(("Corsair Harpoon RGB Wireless", WirelessDeviceKind::Mouse)),
        0x1B66 => Some(("Corsair Ironclaw RGB Wireless", WirelessDeviceKind::Mouse)),
        0x1B7F => Some(("Corsair Dark Core RGB Pro SE", WirelessDeviceKind::Mouse)),
        0x1B81 => Some(("Corsair Dark Core RGB Pro", WirelessDeviceKind::Mouse)),
        0x1B94 => Some(("Corsair Katar Pro Wireless", WirelessDeviceKind::Mouse)),
        0x1BA6 => Some(("Corsair M65 RGB Ultra Wireless", WirelessDeviceKind::Mouse)),
        0x1BDC => Some(("Corsair M75 Wireless", WirelessDeviceKind::Mouse)),
        0x2B00 => Some((
            "Corsair Scimitar Elite Wireless SE",
            WirelessDeviceKind::Mouse,
        )),
        0x2B07 => Some(("Corsair K65 PLUS Wireless", WirelessDeviceKind::Keyboard)),
        // SLIPSTREAM v2 & SABRE v3 (wire §3.4)
        0x2B0F => Some(("Corsair VANGUARD 96 Wireless", WirelessDeviceKind::Keyboard)),
        0x2B1B => Some(("Corsair SLIPSTREAM v2 Receiver", WirelessDeviceKind::Other)),
        0x2B1C => Some(("Corsair NIGHTSWORD V2 Wireless", WirelessDeviceKind::Mouse)),
        0x2B21 => Some((
            "Corsair VANGUARD 99 AIR Wireless",
            WirelessDeviceKind::Keyboard,
        )),
        0x2B42 | 0x2B43 => Some(("Corsair SABRE v3 PRO Ultralight", WirelessDeviceKind::Mouse)),
        // CompX SABRE v2 PRO
        0x2B2A | 0x2B28 => Some(("Corsair SABRE v2 PRO Ultralight", WirelessDeviceKind::Mouse)),
        0x2B34 | 0x2B29 => Some(("Corsair SABRE v2 PRO MG", WirelessDeviceKind::Mouse)),
        0x2B35 | 0x2B25 => Some(("Corsair SABRE v2 PRO CF", WirelessDeviceKind::Mouse)),
        _ => None,
    }
}

/// Strips Corsair Bragi framing headers (Bug C4):
/// 1. Double-header `[0x00, 0x01, slot_or_route, 0x02, ...]` (`1B7F`, `2B07`, slots `0..=7`)
/// 2. Single-header `[0x00..=0x02, slot_or_route, 0x02, ...]` (slots `0..=7`, routes `0x08..=0x0F`)
/// 3. Legacy `00 C9 ...` / `00 64 00 ...`
/// 4. Bare `[slot_or_route, 0x02, ...]`
pub fn corsair_framing_v2(reply: &[u8]) -> &[u8] {
    if reply.len() >= 6 && reply[0] == 0x00 && reply[1] == 0x64 {
        return &reply[1..];
    }
    if reply.len() >= 8
        && reply[0] == 0x00
        && reply[1] == 0x01
        && matches!(reply[2], 0x00..=0x0F)
        && reply[3] == 0x02
        && (reply[2] != 0x02 || reply[4] == 0x00)
    {
        return &reply[2..];
    }
    if reply.len() >= 7 {
        let routed = matches!(reply[0], 0x00..=0x02)
            && matches!(reply[1], 0x00..=0x0F)
            && reply[2] == 0x02
            && (reply[1] != 0x02 || reply[3] == 0x00);
        let legacy = reply[0] == 0x00 && reply[1] == 0xC9;
        if routed || legacy {
            return &reply[1..];
        }
    }
    reply
}

/// Builds a bare 64-byte Bragi v1 request without a leading `0x00` report ID (`1B7F`/`2B07` or
/// fallback when 65-byte numbered write is refused).
pub fn build_bragi_bare_request(endpoint: u8, property: u16, report_len: usize) -> Vec<u8> {
    let len = report_len.max(64);
    let mut packet = vec![0u8; len];
    packet[0] = endpoint;
    packet[1] = 0x02;
    packet[2] = (property & 0xFF) as u8;
    packet[3] = (property >> 8) as u8;
    packet
}

/// Extracts a 32-bit LE Bragi v1 property value (`r[3..7]`, wire §3.4) after stripping headers.
pub fn parse_bragi_u32(reply: &[u8], endpoint: u8) -> Option<u32> {
    let r = corsair_framing_v2(reply);
    if r.len() < 7
        || !(r[0] == endpoint || r[0] == endpoint.wrapping_sub(0x08))
        || r[1] != 0x02
        || r[2] != 0x00
    {
        return None;
    }
    Some(u32::from_le_bytes([r[3], r[4], r[5], r[6]]))
}

/// Builds a SLIPSTREAM v2 / SABRE v3 routed Bragi GET request (wire addendum §3.4):
/// - `2B1B` (rx): 65 B, `[00, 01, 01, 01, 02, prop, 0..]`
/// - `2B42` (SABRE v3 rx): 513 B, `[00, 01, 01, 01, 02, prop, 0..]`
/// - `2B43` (SABRE v3 cable): 65 B, `[00, 00, 01, 01, 02, prop, 0..]`
/// - `2B0F/2B21/2B1C` (SLIPSTREAM v2 cables): `output_len` (default 1025 B),
///   `[00, 00, 01, 00, 02, prop, 0..]` (byte 3 is `0x00`).
pub fn build_slipstream_v2_request(pid: u16, property: u8, output_len: usize) -> Vec<u8> {
    let (len, ep, byte3) = match pid {
        CORSAIR_SLIPSTREAM_V2_RX_PID => (65usize, 0x01u8, 0x01u8),
        CORSAIR_SABRE_V3_RX_PID => (output_len.max(513), 0x01, 0x01),
        CORSAIR_SABRE_V3_CABLE_PID => (65, 0x00, 0x01),
        _ => (if output_len >= 65 { output_len } else { 1025 }, 0x00, 0x00),
    };
    let mut pkt = vec![0u8; len];
    pkt[0] = 0x00;
    pkt[1] = ep;
    pkt[2] = 0x01;
    pkt[3] = byte3;
    pkt[4] = 0x02;
    pkt[5] = property;
    pkt
}

pub fn slipstream_v2_endpoint(pid: u16) -> u8 {
    match pid {
        CORSAIR_SLIPSTREAM_V2_RX_PID | CORSAIR_SABRE_V3_RX_PID => 0x01,
        _ => 0x00,
    }
}

/// Validates a SLIPSTREAM v2 / SABRE v3 reply and returns the payload slice `r[start+5..]`
/// (wire addendum §3.4): checks `start = 0`, then `start = 1` if `r[0] == 0x00`.
pub fn parse_slipstream_v2_payload(raw: &[u8], expected_ep: u8) -> Option<&[u8]> {
    let check_at = |start: usize| -> Option<&[u8]> {
        if raw.len() >= start + 5
            && raw[start] == expected_ep
            && raw[start + 3] == 0x02
            && raw[start + 4] == 0x00
        {
            Some(&raw[start + 5..])
        } else {
            None
        }
    };
    check_at(0).or_else(|| (raw.first() == Some(&0x00)).then(|| check_at(1)).flatten())
}

/// SLIPSTREAM v2 `0x0F` battery level: `10 <= v <= 1000` -> `floor(v / 10)` (`1..=100%`).
pub fn parse_slipstream_v2_level(raw: &[u8], expected_ep: u8) -> Option<u8> {
    let data = parse_slipstream_v2_payload(raw, expected_ep)?;
    if data.len() < 2 {
        return None;
    }
    let v = u16::from_le_bytes([data[0], data[1]]);
    (10..=1000).contains(&v).then_some((v / 10) as u8)
}

/// SLIPSTREAM v2 `0x10` charge state: `1 -> true`, `2 | 3 -> false`, else `None` (wire §3.4).
pub fn parse_slipstream_v2_charging(raw: &[u8], expected_ep: u8) -> Option<bool> {
    let data = parse_slipstream_v2_payload(raw, expected_ep)?;
    match *data.first()? {
        1 => Some(true),
        2 | 3 => Some(false),
        _ => None,
    }
}

/// SLIPSTREAM v2 `0x12` paired PID (`LE16`, non-zero).
pub fn parse_slipstream_v2_paired_pid(raw: &[u8], expected_ep: u8) -> Option<u16> {
    let data = parse_slipstream_v2_payload(raw, expected_ep)?;
    if data.len() < 2 {
        return None;
    }
    let pid = u16::from_le_bytes([data[0], data[1]]);
    (pid != 0).then_some(pid)
}

/// Evaluates two consecutive Bragi `0x000F` raw tenth-of-percent readings (Bug C5 + wire §3.4):
/// accepts when readings agree within `<= 10` tenths (`1%`).
pub fn confirm_bragi_level_pair(raw1: u16, raw2: u16) -> Option<u32> {
    let _ = bragi_level_percent(raw1)?;
    let pct2 = bragi_level_percent(raw2)?;
    (raw1.abs_diff(raw2) <= 10).then_some(pct2)
}

/// Evaluates a Bragi `0x0010` charge-state reply with Bug C5 anti-collision guard:
/// rejects if `raw_status` equals either raw `0x000F` value (`1..=3` tenths collision).
pub fn confirm_bragi_charging_state(
    raw_status: u16,
    raw_level1: u16,
    raw_level2: u16,
) -> Option<bool> {
    if raw_status == raw_level1 || raw_status == raw_level2 {
        return None;
    }
    bragi_charging_state(raw_status)
}

/// Decodes SLIPSTREAM hub property `0x0036` linked-slot bitmap into child slot numbers `1..=7`.
pub fn slipstream_linked_slots(bitmap: u32) -> Vec<u8> {
    (1u8..=7)
        .filter(|&slot| ((bitmap >> slot) & 1) != 0)
        .collect()
}

trait CorsairIo {
    fn drain(&mut self, in_len: usize);
    fn transact(
        &mut self,
        request: &[u8],
        in_len: usize,
        timeout_ms: u32,
        cancel: &AtomicBool,
        validator: &dyn Fn(&[u8]) -> bool,
    ) -> Option<Vec<u8>>;
}

struct HidCorsairIo {
    session: HidSession,
}

impl CorsairIo for HidCorsairIo {
    fn drain(&mut self, in_len: usize) {
        drain_input_reports(&self.session, in_len);
    }

    fn transact(
        &mut self,
        request: &[u8],
        in_len: usize,
        timeout_ms: u32,
        cancel: &AtomicBool,
        validator: &dyn Fn(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        let mut resp = vec![0u8; in_len.max(64)];
        let len = self
            .session
            .transact(request, &mut resp, timeout_ms, validator, cancel)?;
        resp.truncate(len);
        Some(resp)
    }
}

#[allow(clippy::too_many_arguments)]
fn bragi_read_once(
    io: &mut dyn CorsairIo,
    pid: u16,
    endpoint: u8,
    property: u16,
    out_len: usize,
    in_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<u32> {
    if budget.expired(cancel) {
        return None;
    }
    let bare_only = is_corsair_bragi_bare_pid(pid);
    let requests: Vec<Vec<u8>> = if bare_only {
        vec![build_bragi_bare_request(endpoint, property, 64)]
    } else if out_len == 65 {
        vec![
            build_bragi_request(endpoint, property, 65),
            build_bragi_bare_request(endpoint, property, 64),
        ]
    } else {
        vec![build_bragi_bare_request(
            endpoint,
            property,
            out_len.max(64),
        )]
    };

    for req in requests {
        if budget.expired(cancel) {
            return None;
        }
        io.drain(in_len);
        let validator = |pkt: &[u8]| is_bragi_reply_for(pkt, endpoint);
        if let Some(reply) = io.transact(&req, in_len, 180, cancel, &validator)
            && let Some(value) = parse_bragi_u32(&reply, endpoint)
        {
            return Some(value);
        }
    }
    None
}

fn bragi_query_slot_with_io(
    device: &HidDevice,
    io: &mut dyn CorsairIo,
    endpoint: u8,
    slot_suffix: Option<u8>,
    is_receiver_slot: bool,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<WirelessReading> {
    let out_len = (device.output_len as usize).max(64);
    let in_len = (device.input_len as usize).max(64);

    // Wire addendum §3.4: read 0x0F up to 3 times; accept when 2 consecutive valid readings
    // (1..=1000) agree within <= 10 tenths.
    let mut seen_levels: Vec<u16> = Vec::with_capacity(3);
    let mut confirmed_raw: Option<u16> = None;
    for _ in 0..3 {
        let Some(raw) = bragi_read_once(
            io,
            device.pid,
            endpoint,
            BRAGI_PROPERTY_LEVEL,
            out_len,
            in_len,
            budget,
            cancel,
        ) else {
            break;
        };
        if !(1..=1000).contains(&raw) {
            continue;
        }
        let raw16 = raw as u16;
        if let Some(&prev) = seen_levels.last()
            && prev.abs_diff(raw16) <= 10
        {
            seen_levels.push(raw16);
            confirmed_raw = Some(raw16);
            break;
        }
        seen_levels.push(raw16);
    }
    let confirmed_raw = confirmed_raw?;
    let level = bragi_level_percent(confirmed_raw)?;

    // Wire addendum §3.4: Katar Pro Wireless (1B94) uses AA cells — never query 0x10.
    // Otherwise require 2 identical 0x10 reads and reject if equal to any seen raw 0x0F value.
    let raw_status: Option<u16> = if device.pid == CORSAIR_KATAR_PRO_RX_PID {
        None
    } else {
        let s1 = bragi_read_once(
            io,
            device.pid,
            endpoint,
            BRAGI_PROPERTY_STATUS,
            out_len,
            in_len,
            budget,
            cancel,
        )
        .and_then(|v| u16::try_from(v).ok());
        let s2 = bragi_read_once(
            io,
            device.pid,
            endpoint,
            BRAGI_PROPERTY_STATUS,
            out_len,
            in_len,
            budget,
            cancel,
        )
        .and_then(|v| u16::try_from(v).ok());
        match (s1, s2) {
            (Some(a), Some(b)) if a == b && !seen_levels.contains(&a) => Some(a),
            _ => None,
        }
    };
    let charging = raw_status.and_then(bragi_charging_state).unwrap_or(false);
    // Wire addendum §3.4: on USB cables, if raw >= 1000 && state != 3 (not Full),
    // withhold flat 100% level (emit unknown sentinel -1.0 while keeping charging state).
    let is_cable = !is_receiver_slot && CORSAIR_BRAGI_CABLE_PIDS.contains(&device.pid);
    let withhold_flat_100 = is_cable && confirmed_raw >= 1000 && raw_status != Some(3);

    let paired_info = if is_receiver_slot {
        bragi_read_once(
            io,
            device.pid,
            endpoint,
            BRAGI_PROPERTY_PAIRED_PID,
            out_len,
            in_len,
            budget,
            cancel,
        )
        .and_then(|v| (1..=0xFFFE).contains(&v).then_some(v as u16))
        .and_then(corsair_model_info)
    } else {
        None
    };

    let base_info = corsair_model_info(device.pid);
    let (name, kind) = if let Some((paired_name, paired_kind)) = paired_info {
        (paired_name.to_owned(), paired_kind)
    } else if let Some((model_name, model_kind)) = base_info {
        let display = if device.product.trim().is_empty()
            || device.product.to_ascii_lowercase().contains("slipstream")
            || device.product.to_ascii_lowercase().contains("receiver")
            || device.product.to_ascii_lowercase().contains("dongle")
        {
            model_name.to_owned()
        } else {
            device.product.trim().to_owned()
        };
        (display, model_kind)
    } else {
        let display = if device.product.trim().is_empty() {
            "Corsair Wireless".to_owned()
        } else {
            device.product.trim().to_owned()
        };
        let fallback_kind = crate::wireless_vendors_ext::classify_wireless_device_kind(
            device.vid,
            device.pid,
            &display,
            BatterySource::CorsairHid,
            &device.id("corsair"),
        );
        (display, fallback_kind)
    };

    let id = match slot_suffix {
        Some(slot) => format!("{}:S{slot:02X}", device.id("corsair")),
        None => device.id("corsair"),
    };

    let mut reading = reading_with_meta(
        id,
        name,
        if withhold_flat_100 {
            0.0
        } else {
            percent_01(level as i32)
        },
        true,
        charging,
        BatterySource::CorsairHid,
        kind,
        None,
    );
    if withhold_flat_100 {
        reading.level_01 = -1.0;
    }
    Some(reading)
}

fn probe_slipstream_v2_device_with_io(
    device: &HidDevice,
    io: &mut dyn CorsairIo,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<WirelessReading> {
    let ep = slipstream_v2_endpoint(device.pid);
    let out_len = usize::from(device.output_len);
    let in_len = usize::from(device.input_len).max(513);

    // Query 0x0F battery level first (floor(v / 10), 10..=1000).
    let req_level = build_slipstream_v2_request(device.pid, 0x0F, out_len);
    io.drain(in_len);
    let validator = |pkt: &[u8]| parse_slipstream_v2_payload(pkt, ep).is_some();
    let rep_level = io.transact(&req_level, in_len, 220, cancel, &validator)?;
    let level = parse_slipstream_v2_level(&rep_level, ep)?;

    // Query 0x10 charge state.
    let charging = if !budget.expired(cancel) {
        let req_chg = build_slipstream_v2_request(device.pid, 0x10, out_len);
        io.drain(in_len);
        io.transact(&req_chg, in_len, 220, cancel, &validator)
            .and_then(|rep| parse_slipstream_v2_charging(&rep, ep))
            .unwrap_or(false)
    } else {
        false
    };

    // On SLIPSTREAM v2 receiver 2B1B, query 0x12 paired PID for model name and kind.
    let paired_info = if device.pid == CORSAIR_SLIPSTREAM_V2_RX_PID && !budget.expired(cancel) {
        let req_pid = build_slipstream_v2_request(device.pid, 0x12, out_len);
        io.drain(in_len);
        io.transact(&req_pid, in_len, 220, cancel, &validator)
            .and_then(|rep| parse_slipstream_v2_paired_pid(&rep, ep))
            .and_then(corsair_model_info)
    } else {
        None
    };

    let (name, kind) = if let Some((model, k)) = paired_info {
        (model.to_owned(), k)
    } else if let Some((model, k)) = corsair_model_info(device.pid) {
        (model.to_owned(), k)
    } else {
        let fallback = if device.product.trim().is_empty() {
            "Corsair Wireless".to_owned()
        } else {
            device.product.trim().to_owned()
        };
        (fallback, WirelessDeviceKind::Other)
    };

    Some(reading_with_meta(
        device.id("corsair"),
        name,
        percent_01(i32::from(level)),
        true,
        charging,
        BatterySource::CorsairHid,
        kind,
        None,
    ))
}

fn probe_corsair_bragi_device_with_io(
    device: &HidDevice,
    io: &mut dyn CorsairIo,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Vec<WirelessReading> {
    let mut out = Vec::new();
    let out_len = (device.output_len as usize).max(64);
    let in_len = (device.input_len as usize).max(64);

    if is_corsair_slipstream_hub_pid(device.pid) {
        let linked = bragi_read_once(
            io,
            device.pid,
            0x08,
            BRAGI_PROPERTY_LINKED_SLOTS,
            out_len,
            in_len,
            budget,
            cancel,
        )
        .map(slipstream_linked_slots)
        .unwrap_or_default();

        let slots = if linked.is_empty() { vec![1u8] } else { linked };
        for slot in slots {
            if budget.expired(cancel) {
                break;
            }
            let route = 0x08 + slot;
            if let Some(reading) =
                bragi_query_slot_with_io(device, io, route, Some(slot), true, budget, cancel)
            {
                out.push(reading);
            }
        }
        return out;
    }

    if CORSAIR_BRAGI_SINGLE_RECEIVER_PIDS.contains(&device.pid)
        || is_corsair_bragi_bare_pid(device.pid)
    {
        if let Some(reading) =
            bragi_query_slot_with_io(device, io, 0x09, None, true, budget, cancel)
        {
            out.push(reading);
        }
        return out;
    }

    if let Some(reading) = bragi_query_slot_with_io(device, io, 0x08, None, false, budget, cancel) {
        out.push(reading);
    }
    out
}

pub(crate) fn probe_corsair_mice_and_keyboards(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen_ids: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut result = Vec::new();
    // Wire addendum §3.4: prefer non-zero USB interface numbers on 0xFF42:0x0001.
    let mut candidates: Vec<&HidDevice> = devices.iter().filter(|d| d.vid == CORSAIR_VID).collect();
    candidates.sort_by_key(|d| u8::from(hid_interface_index(&d.path) == Some(0)));

    for device in candidates {
        if budget.expired(cancel) {
            break;
        }
        if seen_ids.contains(&device.id("hid")) {
            continue;
        }

        // 1. SLIPSTREAM v2 & SABRE v3 on FF42:0001 (Bug C1 + wire §3.4)
        if is_corsair_slipstream_v2_collection(device) {
            let Some(session) = HidSession::open(&device.path, false) else {
                continue;
            };
            let mut io = HidCorsairIo { session };
            if let Some(reading) =
                probe_slipstream_v2_device_with_io(device, &mut io, budget, cancel)
            {
                seen_ids.insert(device.id("hid"));
                result.push(reading);
            }
            continue;
        }

        // 2. Bragi v1 mice/keyboards/hubs on FF42:0001 (Bugs C2-C5)
        if is_corsair_bragi_v1_collection(device) {
            let Some(session) = HidSession::open(&device.path, false) else {
                continue;
            };
            let mut io = HidCorsairIo { session };
            let readings = probe_corsair_bragi_device_with_io(device, &mut io, budget, cancel);
            if !readings.is_empty() {
                seen_ids.insert(device.id("hid"));
                result.extend(readings);
            }
            continue;
        }

        // 3. CompX SABRE v2 PRO mice/receivers on FF02:0002 17B (Bug C1)
        if is_corsair_compx_collection(device) {
            let Some(session) = HidSession::open(&device.path, false) else {
                continue;
            };
            let req = build_compx_request();
            let mut resp = [0u8; COMPX_REPORT_LEN];
            let id = device.id("corsair");
            let name = corsair_model_info(device.pid)
                .map(|(n, _)| n.to_owned())
                .unwrap_or_else(|| {
                    if device.product.trim().is_empty() {
                        "Corsair SABRE v2 PRO".to_owned()
                    } else {
                        device.product.trim().to_owned()
                    }
                });
            if let Some(bytes) = session.transact(
                &req,
                &mut resp,
                220,
                |pkt| pkt.len() == COMPX_REPORT_LEN && pkt[0] == 0x08 && pkt[1] == COMPX_QUERY_CMD,
                cancel,
            ) && let Some(parsed) = parse_compx17(&resp[..bytes], &id, &name)
            {
                seen_ids.insert(device.id("hid"));
                result.push(reading_with_meta(
                    parsed.id,
                    parsed.name,
                    percent_01(parsed.level),
                    parsed.connected,
                    parsed.charging,
                    BatterySource::CorsairHid,
                    WirelessDeviceKind::Mouse,
                    None,
                ));
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn mock_corsair(pid: u16, page: u16, usage: u16, len: u16, product: &str) -> HidDevice {
        HidDevice {
            path: format!(r"\\?\hid#vid_1b1c&pid_{pid:04x}#7&1"),
            vid: CORSAIR_VID,
            pid,
            usage_page: page,
            usage,
            input_len: len,
            output_len: len,
            feature_len: 0,
            product: product.into(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    struct MockCorsairIo {
        sent: Vec<Vec<u8>>,
        replies: VecDeque<Vec<u8>>,
    }

    impl CorsairIo for MockCorsairIo {
        fn drain(&mut self, _in_len: usize) {}

        fn transact(
            &mut self,
            request: &[u8],
            _in_len: usize,
            _timeout_ms: u32,
            cancel: &AtomicBool,
            validator: &dyn Fn(&[u8]) -> bool,
        ) -> Option<Vec<u8>> {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            self.sent.push(request.to_vec());
            while let Some(pkt) = self.replies.pop_front() {
                if validator(&pkt) {
                    return Some(pkt);
                }
            }
            None
        }
    }

    #[test]
    fn corsair_framing_handles_double_header_bare_and_slots_0_to_7() {
        // Spec vector: 2B07 K65 PLUS double-header 00 01 01 02 00 4C 03 -> 84% (844 tenths)
        let mut dh = vec![0u8; 65];
        dh[..7].copy_from_slice(&[0x00, 0x01, 0x01, 0x02, 0x00, 0x4C, 0x03]);
        assert!(is_bragi_reply_for(&dh, 0x09));
        assert_eq!(parse_bragi_value(&dh, 0x09), Some(0x034C));
        assert_eq!(parse_corsair_bragi_level(&dh), Some(84));

        // Double-header slot 2 (route 0x0A): 00 01 02 02 00 E8 03 -> 100%
        let mut dh2 = vec![0u8; 65];
        dh2[..7].copy_from_slice(&[0x00, 0x01, 0x02, 0x02, 0x00, 0xE8, 0x03]);
        assert!(is_bragi_reply_for(&dh2, 0x0A));
        assert_eq!(parse_bragi_value(&dh2, 0x0A), Some(1000));

        // Single-header slot 7 (route 0x0F): 00 07 02 00 F4 01 -> 50% (500 tenths)
        let mut sh7 = vec![0u8; 65];
        sh7[..6].copy_from_slice(&[0x00, 0x07, 0x02, 0x00, 0xF4, 0x01]);
        assert!(is_bragi_reply_for(&sh7, 0x0F));
        assert_eq!(parse_bragi_value(&sh7, 0x0F), Some(500));

        // Bare slot 1: 01 02 00 03 00 -> Full (charging=true)
        let mut bare_full = vec![0u8; 64];
        bare_full[..5].copy_from_slice(&[0x01, 0x02, 0x00, 0x03, 0x00]);
        assert_eq!(parse_corsair_bragi_charging(&bare_full), Some(true));

        // Error status 0x05 / 0x09 / wrong endpoint / short frame -> rejected
        let mut err05 = dh.clone();
        err05[4] = 0x05;
        assert!(!is_bragi_reply_for(&err05, 0x09));
        assert_eq!(parse_bragi_value(&err05, 0x09), None);
        assert!(!is_bragi_reply_for(&dh, 0x08));
        assert_eq!(parse_bragi_value(&dh[..5], 0x09), None);
    }

    #[test]
    fn corsair_c5_tenth_drift_full_state_and_charge_collision_guard() {
        // Spec vector: state 3 (Full) -> charging=true
        assert_eq!(bragi_charging_state(1), Some(true));
        assert_eq!(bragi_charging_state(2), Some(false));
        assert_eq!(bragi_charging_state(3), Some(true));
        assert_eq!(bragi_charging_state(0), None);
        assert_eq!(bragi_charging_state(4), None);

        // Spec vector: tenth drift 754 (75%) -> 755 (76%) accepted (|75-76| <= 1)
        assert_eq!(confirm_bragi_level_pair(754, 755), Some(76));
        assert_eq!(confirm_bragi_level_pair(0, 5), Some(1));
        assert_eq!(confirm_bragi_level_pair(1000, 1000), Some(100));
        // Large divergence rejected (iCUE pipe collision)
        assert_eq!(confirm_bragi_level_pair(750, 800), None);
        // Out-of-range >1000 rejected
        assert_eq!(confirm_bragi_level_pair(1001, 1001), None);

        // Collision guard: status raw == raw_level1 or raw_level2 -> rejected (unknown)
        assert_eq!(confirm_bragi_charging_state(3, 1000, 1000), Some(true));
        assert_eq!(confirm_bragi_charging_state(2, 2, 3), None);
        assert_eq!(confirm_bragi_charging_state(3, 2, 3), None);
    }

    #[test]
    fn corsair_c1_c2_matching_allowlist_and_compx_sabre_v2_pro() {
        // C2: FF42:0001 matches, FF42:0002 event face MUST NOT match
        let m75 = mock_corsair(0x1BDC, BRAGI_USAGE_PAGE, 0x0001, 65, "SLIPSTREAM");
        let m75_evt = mock_corsair(0x1BDC, BRAGI_USAGE_PAGE, 0x0002, 65, "SLIPSTREAM");
        assert!(is_corsair_bragi_v1_collection(&m75));
        assert!(!is_corsair_bragi_v1_collection(&m75_evt));

        // Deferred 1B7E and excluded headsets must NOT match Bragi v1 or SLIPSTREAM v2
        for pid in [0x1B7E, 0x0A6B, 0x2A05, 0x1B25] {
            let d = mock_corsair(pid, BRAGI_USAGE_PAGE, 0x0001, 65, "Corsair");
            assert!(!is_corsair_bragi_v1_collection(&d), "PID 0x{pid:04X}");
            assert!(!is_corsair_slipstream_v2_collection(&d), "PID 0x{pid:04X}");
        }
        // SLIPSTREAM v2 PIDs match SLIPSTREAM v2 collection (not Bragi v1)
        assert!(is_corsair_slipstream_v2_collection(&mock_corsair(
            0x2B1B,
            BRAGI_USAGE_PAGE,
            0x0001,
            65,
            "SLIPSTREAM v2"
        )));
        assert!(is_corsair_slipstream_v2_collection(&mock_corsair(
            0x2B42,
            BRAGI_USAGE_PAGE,
            0x0001,
            513,
            "SABRE v3"
        )));
        assert!(is_corsair_slipstream_v2_collection(&mock_corsair(
            0x2B0F,
            BRAGI_USAGE_PAGE,
            0x0001,
            1025,
            "VANGUARD 96"
        )));

        // C1: CompX SABRE v2 PRO (6 PIDs) match strictly on FF02:0002 17B
        for pid in [0x2B2A, 0x2B28, 0x2B34, 0x2B29, 0x2B35, 0x2B25] {
            let d = mock_corsair(pid, 0xFF02, 0x0002, 17, "SABRE v2 PRO");
            assert!(is_corsair_compx_collection(&d));
            let wrong_len = mock_corsair(pid, 0xFF02, 0x0002, 64, "SABRE v2 PRO");
            assert!(!is_corsair_compx_collection(&wrong_len));
        }
        // Non-SABRE Corsair PIDs never match CompX
        let other = mock_corsair(0x1BA6, 0xFF02, 0x0002, 17, "Other");
        assert!(!is_corsair_compx_collection(&other));

        // CompX SABRE v2 PRO spec request vector: 08 04 ... 49
        let req = build_compx_request();
        assert_eq!(req[0], 0x08);
        assert_eq!(req[1], 0x04);
        assert_eq!(req[16], 0x49);
    }

    #[test]
    fn corsair_c3_slipstream_hub_enumerates_multi_slot_bitmap_and_paired_pids() {
        let hub = mock_corsair(
            0x1BA6,
            BRAGI_USAGE_PAGE,
            0x0001,
            65,
            "CORSAIR SLIPSTREAM WIRELESS USB Receiver",
        );
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);

        let reply = |route: u8, val: u16| -> Vec<u8> {
            let mut pkt = vec![0u8; 65];
            pkt[0] = 0x00;
            pkt[1] = route;
            pkt[2] = 0x02;
            pkt[3] = 0x00;
            pkt[4..6].copy_from_slice(&val.to_le_bytes());
            pkt
        };

        // Bitmap 0x000A = bits 1 and 3 set -> slots 1 (route 0x09) and 3 (route 0x0B)
        assert_eq!(slipstream_linked_slots(0x000A), vec![1, 3]);

        let mut io = MockCorsairIo {
            sent: Vec::new(),
            replies: VecDeque::from(vec![
                // 1. Prop 0x36 on route 0x08 -> slots 1 & 3 linked
                reply(0x00, 0x000A),
                // 2. Slot 1 (route 0x09): 0x0F = 754, 755 (<=10 tenths -> 76%), 0x10 = 1 twice (chg), 0x12 = 0x1BB5 (M65)
                reply(0x01, 754),
                reply(0x01, 755),
                reply(0x01, 1),
                reply(0x01, 1),
                reply(0x01, 0x1BB5),
                // 3. Slot 3 (route 0x0B): 0x0F = 1000, 1000 (100%), 0x10 = 3 twice (Full -> chg), 0x12 = 0x2B10 (K65 PLUS)
                reply(0x03, 1000),
                reply(0x03, 1000),
                reply(0x03, 3),
                reply(0x03, 3),
                reply(0x03, 0x2B10),
            ]),
        };

        let readings = probe_corsair_bragi_device_with_io(&hub, &mut io, &budget, &cancel);
        assert_eq!(readings.len(), 2);

        assert_eq!(readings[0].name, "Corsair M65 RGB Ultra Wireless");
        assert_eq!(readings[0].level_percent(), 76);
        assert!(readings[0].is_charging);
        assert_eq!(readings[0].device_kind, WirelessDeviceKind::Mouse);

        assert_eq!(readings[1].name, "Corsair K65 PLUS Wireless");
        assert_eq!(readings[1].level_percent(), 100);
        assert!(readings[1].is_charging);
        assert_eq!(readings[1].device_kind, WirelessDeviceKind::Keyboard);
        assert_ne!(readings[0].id, readings[1].id);
    }

    #[test]
    fn corsair_c4_bare_receiver_2b07_sends_bare_64b_and_parses_double_header() {
        let rx = mock_corsair(0x2B07, BRAGI_USAGE_PAGE, 0x0001, 65, "K65 PLUS Receiver");
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);

        let dh_reply = |val: u16| -> Vec<u8> {
            let mut pkt = vec![0u8; 65];
            pkt[..5].copy_from_slice(&[0x00, 0x01, 0x01, 0x02, 0x00]);
            pkt[5..7].copy_from_slice(&val.to_le_bytes());
            pkt
        };

        let mut io = MockCorsairIo {
            sent: Vec::new(),
            replies: VecDeque::from(vec![
                dh_reply(0x034C), // 844 -> 84%
                dh_reply(0x034C),
                dh_reply(2), // discharging (2 identical reads per wire §3.4)
                dh_reply(2),
                dh_reply(0x2B10), // K65 PLUS
            ]),
        };

        let readings = probe_corsair_bragi_device_with_io(&rx, &mut io, &budget, &cancel);
        assert_eq!(readings.len(), 1);
        assert_eq!(readings[0].name, "Corsair K65 PLUS Wireless");
        assert_eq!(readings[0].level_percent(), 84);
        assert!(!readings[0].is_charging);
        assert_eq!(readings[0].device_kind, WirelessDeviceKind::Keyboard);
        // Every sent packet for 2B07 used bare 64-byte form starting with route 0x09 (no leading 0x00)
        assert_eq!(io.sent.len(), 5);
        assert!(io.sent.iter().all(|p| p.len() == 64 && p[0] == 0x09));
    }

    #[test]
    fn corsair_wire_34_slipstream_v2_sabre_v3_katar_pro_and_cable_withhold() {
        // Wire spec vector 1: 2B1B (65B, ep=0x01, byte3=0x01) battery 694 -> 69%
        let req_2b1b = build_slipstream_v2_request(0x2B1B, 0x0F, 65);
        assert_eq!(req_2b1b.len(), 65);
        assert_eq!(&req_2b1b[..6], &[0x00, 0x01, 0x01, 0x01, 0x02, 0x0F]);
        let mut rep_bat = vec![0u8; 65];
        rep_bat[..8].copy_from_slice(&[0x00, 0x01, 0x01, 0x00, 0x02, 0x00, 0xB6, 0x02]);
        assert_eq!(parse_slipstream_v2_level(&rep_bat, 0x01), Some(69));

        // Wire spec vector 2: 2B1B paired PID 0x2B0F (VANGUARD 96 Wireless) at start=0
        let mut rep_pid = vec![0u8; 64];
        rep_pid[..7].copy_from_slice(&[0x01, 0x01, 0x00, 0x02, 0x00, 0x0F, 0x2B]);
        assert_eq!(parse_slipstream_v2_paired_pid(&rep_pid, 0x01), Some(0x2B0F));

        // Wire spec vector 3: VANGUARD 96 cable (2B0F, 1025B, byte3=0x00) charge=true
        let req_2b0f = build_slipstream_v2_request(0x2B0F, 0x10, 1025);
        assert_eq!(req_2b0f.len(), 1025);
        assert_eq!(&req_2b0f[..6], &[0x00, 0x00, 0x01, 0x00, 0x02, 0x10]);
        let mut rep_chg = vec![0u8; 65];
        rep_chg[..7].copy_from_slice(&[0x00, 0x00, 0x01, 0x00, 0x02, 0x00, 0x01]);
        assert_eq!(parse_slipstream_v2_charging(&rep_chg, 0x00), Some(true));
        rep_chg[6] = 0x03; // SLIPSTREAM v2 state 3 -> false (charged)
        assert_eq!(parse_slipstream_v2_charging(&rep_chg, 0x00), Some(false));

        // SABRE v3 rx (2B42, 513B, ep=0x01, byte3=0x01) & cable (2B43, 65B, ep=0x00, byte3=0x01)
        let req_2b42 = build_slipstream_v2_request(0x2B42, 0x0F, 513);
        assert_eq!(req_2b42.len(), 513);
        assert_eq!(&req_2b42[..6], &[0x00, 0x01, 0x01, 0x01, 0x02, 0x0F]);
        let req_2b43 = build_slipstream_v2_request(0x2B43, 0x0F, 65);
        assert_eq!(req_2b43.len(), 65);
        assert_eq!(&req_2b43[..6], &[0x00, 0x00, 0x01, 0x01, 0x02, 0x0F]);

        // End-to-end 2B1B probe with VANGUARD 96 paired
        let rx_v2 = mock_corsair(0x2B1B, BRAGI_USAGE_PAGE, 0x0001, 65, "SLIPSTREAM v2");
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let mut rep_chg_rx = vec![0u8; 65];
        rep_chg_rx[..7].copy_from_slice(&[0x00, 0x01, 0x01, 0x00, 0x02, 0x00, 0x01]);
        let mut io = MockCorsairIo {
            sent: Vec::new(),
            replies: VecDeque::from(vec![rep_bat, rep_chg_rx, rep_pid]),
        };
        let r = probe_slipstream_v2_device_with_io(&rx_v2, &mut io, &budget, &cancel)
            .expect("SLIPSTREAM v2 reading");
        assert_eq!(r.name, "Corsair VANGUARD 96 Wireless");
        assert_eq!(r.level_percent(), 69);
        assert!(r.is_charging);
        assert_eq!(r.device_kind, WirelessDeviceKind::Keyboard);

        // Wire spec vector 4: hub bitmap 0x06 (LE32) -> slots 1 and 2 linked
        assert_eq!(slipstream_linked_slots(0x0000_0006), vec![1, 2]);

        // Katar Pro 1B94 (AA cells): must NEVER query 0x10
        let katar = mock_corsair(0x1B94, BRAGI_USAGE_PAGE, 0x0001, 65, "Katar Pro");
        let bragi_ok = |route: u8, val: u32| -> Vec<u8> {
            let mut pkt = vec![0u8; 65];
            pkt[0] = 0x00;
            pkt[1] = route;
            pkt[2] = 0x02;
            pkt[3] = 0x00;
            pkt[4..8].copy_from_slice(&val.to_le_bytes());
            pkt
        };
        let mut io_katar = MockCorsairIo {
            sent: Vec::new(),
            replies: VecDeque::from(vec![
                bragi_ok(0x01, 500),
                bragi_ok(0x01, 500),
                bragi_ok(0x01, 0), // 0x12
            ]),
        };
        let kr = probe_corsair_bragi_device_with_io(&katar, &mut io_katar, &budget, &cancel);
        assert_eq!(kr.len(), 1);
        assert_eq!(kr[0].level_percent(), 50);
        assert!(!kr[0].is_charging);
        // Verify zero 0x10 property queries were sent to 1B94
        assert!(io_katar.sent.iter().all(|p| p[3] != 0x10));

        // Cable flat-100% withhold: 1BB5 cable reporting raw 1000 with state 1 (charging, not Full 3)
        // withholds level (-1.0 sentinel) while keeping charging=true
        let cable = mock_corsair(0x1BB5, BRAGI_USAGE_PAGE, 0x0001, 65, "M65 RGB Ultra");
        let mut io_cable = MockCorsairIo {
            sent: Vec::new(),
            replies: VecDeque::from(vec![
                bragi_ok(0x00, 1000),
                bragi_ok(0x00, 1000),
                bragi_ok(0x00, 1),
                bragi_ok(0x00, 1),
            ]),
        };
        let cr = probe_corsair_bragi_device_with_io(&cable, &mut io_cable, &budget, &cancel);
        assert_eq!(cr.len(), 1);
        assert!(cr[0].is_charging);
        assert_eq!(cr[0].level_percent_opt(), None);
    }
}
