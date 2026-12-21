#![allow(clippy::undocumented_unsafe_blocks)]
//! Turtle Beach RACE / CoAP (`VID 0x10F5`) wireless headset battery readers.
//!
//! Covers 8 explicitly enabled PIDs across two wire sub-families:
//! - Sub-family A (`Stealth 700 Gen 3`: `2250`, `2251`, `2262`, `2253`):
//!   RACE CoAP enable (`0x9942`) + GET `/GSI` (`0x9902`), no charging field.
//! - Sub-family B (`Stealth Pro II`: `229B`, `2285`, `229E`; `Atlas Air`: `225E`):
//!   `SInf` + `SGSI` record queries (primary token `14 04`, fallback `11 01`), with
//!   charging field `"250"` and split-fragment `"230"/"240"/"250"` recovery.
//!
//! `10F5:2232` (`Stealth 600X Gen 3`) is deferred and never opened or probed.

use crate::wireless_battery::vendors::*;

pub const TURTLE_BEACH_VID: u16 = 0x10F5;
pub const TURTLE_BEACH_DEFERRED_600X_PID: u16 = 0x2232;

const TB_REPORT_LEN: usize = 62;
const TB_OUTPUT_ID: u8 = 0x06;
const TB_INPUT_ID: u8 = 0x07;

const TB_COAP_ENABLE_PREFIX: [u8; 9] = [0x06, 0x06, 0x00, 0x05, 0x5A, 0x02, 0x00, 0x42, 0x99];
const TB_COAP_GET_GSI_PREFIX: [u8; 17] = [
    0x06, 0x0E, 0x00, 0x05, 0x5A, 0x0A, 0x00, 0x02, 0x99, 0x40, 0x01, 0x00, 0x01, 0xB3, 0x47, 0x53,
    0x49,
];
const TB_SINF_PREFIX: [u8; 27] = [
    0x06, 0x18, 0x00, 0x05, 0x5A, 0x14, 0x00, 0x02, 0x99, 0x48, 0x01, 0xC0, 0x4A, 0x01, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x61, 0x00, 0x53, 0x49, 0x6E, 0x66,
];
const TB_SGSI_PRIMARY_PREFIX: [u8; 27] = [
    0x06, 0x18, 0x00, 0x05, 0x5A, 0x14, 0x00, 0x02, 0x99, 0x48, 0x01, 0x44, 0x14, 0x04, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x61, 0x00, 0x53, 0x47, 0x53, 0x49,
];
const TB_SGSI_FALLBACK_PREFIX: [u8; 27] = [
    0x06, 0x18, 0x00, 0x05, 0x5A, 0x14, 0x00, 0x02, 0x99, 0x48, 0x01, 0x44, 0x11, 0x01, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x61, 0x00, 0x53, 0x47, 0x53, 0x49,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurtleBeachProtocol {
    CoapTunnel,
    SinfSgsi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurtleBeachLinkKind {
    Transmitter,
    Cable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurtleBeachProfile {
    pub pid: u16,
    pub logical_pid: u16,
    pub link: TurtleBeachLinkKind,
    pub protocol: TurtleBeachProtocol,
    pub default_name: &'static str,
}

const fn tb_profile(
    pid: u16,
    logical_pid: u16,
    link: TurtleBeachLinkKind,
    protocol: TurtleBeachProtocol,
    default_name: &'static str,
) -> TurtleBeachProfile {
    TurtleBeachProfile {
        pid,
        logical_pid,
        link,
        protocol,
        default_name,
    }
}

const TURTLE_BEACH_PROFILES: &[TurtleBeachProfile] = &[
    // Sub-family A: Stealth 700 Gen 3 (transmitters before USB cable)
    tb_profile(
        0x2250,
        0x2250,
        TurtleBeachLinkKind::Transmitter,
        TurtleBeachProtocol::CoapTunnel,
        "Turtle Beach Stealth 700 Gen 3",
    ),
    tb_profile(
        0x2251,
        0x2250,
        TurtleBeachLinkKind::Transmitter,
        TurtleBeachProtocol::CoapTunnel,
        "Turtle Beach Stealth 700 Gen 3",
    ),
    tb_profile(
        0x2262,
        0x2250,
        TurtleBeachLinkKind::Transmitter,
        TurtleBeachProtocol::CoapTunnel,
        "Turtle Beach Stealth 700 Gen 3",
    ),
    tb_profile(
        0x2253,
        0x2250,
        TurtleBeachLinkKind::Cable,
        TurtleBeachProtocol::CoapTunnel,
        "Turtle Beach Stealth 700 Gen 3",
    ),
    // Sub-family B: Stealth Pro II & Atlas Air
    tb_profile(
        0x229B,
        0x229B,
        TurtleBeachLinkKind::Transmitter,
        TurtleBeachProtocol::SinfSgsi,
        "Turtle Beach Stealth Pro II",
    ),
    tb_profile(
        0x2285,
        0x229B,
        TurtleBeachLinkKind::Transmitter,
        TurtleBeachProtocol::SinfSgsi,
        "Turtle Beach Stealth Pro II",
    ),
    tb_profile(
        0x229E,
        0x229B,
        TurtleBeachLinkKind::Cable,
        TurtleBeachProtocol::SinfSgsi,
        "Turtle Beach Stealth Pro II",
    ),
    tb_profile(
        0x225E,
        0x225E,
        TurtleBeachLinkKind::Transmitter,
        TurtleBeachProtocol::SinfSgsi,
        "Turtle Beach Atlas Air",
    ),
];

pub fn turtle_beach_profile(vid: u16, pid: u16) -> Option<TurtleBeachProfile> {
    if vid != TURTLE_BEACH_VID || pid == TURTLE_BEACH_DEFERRED_600X_PID {
        return None;
    }
    TURTLE_BEACH_PROFILES.iter().copied().find(|p| p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
/// Prefers `0xFF13:0x0001`, falling back to any `0xFF13` and then any vendor page `>= 0xFF00`.
pub fn turtle_beach_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    if d.vid == TURTLE_BEACH_VID && d.pid == TURTLE_BEACH_DEFERRED_600X_PID {
        return Err("deferred_pid");
    }
    if turtle_beach_profile(d.vid, d.pid).is_none() {
        return Err("pid");
    }
    if d.usage_page < 0xFF00 {
        return Err("usage_page_or_usage");
    }
    if usize::from(d.input_len) != TB_REPORT_LEN || usize::from(d.output_len) != TB_REPORT_LEN {
        return Err("report_length");
    }
    if d.usage_page == 0xFF13 && d.usage == 0x0001 {
        Ok("tb_race_ff13:0001")
    } else if d.usage_page == 0xFF13 {
        Ok("tb_race_ff13")
    } else {
        Ok("tb_race_vendor")
    }
}

fn turtle_beach_priority(d: &HidDevice, profile: TurtleBeachProfile) -> (u8, u8) {
    let link_rank = match profile.link {
        TurtleBeachLinkKind::Transmitter => 0u8,
        TurtleBeachLinkKind::Cable => 1u8,
    };
    let usage_rank = if d.usage_page == 0xFF13 && d.usage == 0x0001 {
        0u8
    } else if d.usage_page == 0xFF13 {
        1u8
    } else {
        2u8
    };
    (link_rank, usage_rank)
}

// ---------------------------------------------------------------------------
// Pure frame builders, chunk extractor, and GSI JSON / split-fragment parsers
// ---------------------------------------------------------------------------

fn pad62(prefix: &[u8]) -> [u8; TB_REPORT_LEN] {
    let mut frame = [0u8; TB_REPORT_LEN];
    let n = prefix.len().min(TB_REPORT_LEN);
    frame[..n].copy_from_slice(&prefix[..n]);
    frame
}

pub fn build_tb_coap_enable_request() -> [u8; TB_REPORT_LEN] {
    pad62(&TB_COAP_ENABLE_PREFIX)
}

pub fn build_tb_coap_get_gsi_request() -> [u8; TB_REPORT_LEN] {
    pad62(&TB_COAP_GET_GSI_PREFIX)
}

pub fn build_tb_sinf_request() -> [u8; TB_REPORT_LEN] {
    pad62(&TB_SINF_PREFIX)
}

pub fn build_tb_sgsi_primary_request() -> [u8; TB_REPORT_LEN] {
    pad62(&TB_SGSI_PRIMARY_PREFIX)
}

pub fn build_tb_sgsi_fallback_request() -> [u8; TB_REPORT_LEN] {
    pad62(&TB_SGSI_FALLBACK_PREFIX)
}

/// Extracts the valid payload chunk `r[3 .. 3 + min(r[1], r.len - 3)]` from a 62-byte
/// Input Report `0x07`, ignoring trailing stale bytes past `3 + chunk_len`.
pub fn extract_tb_input_chunk(raw: &[u8]) -> Option<&[u8]> {
    if raw.len() < 4 || raw[0] != TB_INPUT_ID {
        return None;
    }
    let chunk_len = usize::from(raw[1]);
    if chunk_len == 0 || chunk_len > 59 {
        return None;
    }
    let end = raw.len().min(3 + chunk_len);
    (end > 3).then_some(&raw[3..end])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurtleBeachGsiReading {
    pub level: u8,
    pub charging: Option<bool>,
    pub name: Option<String>,
}

fn parse_json_u8(value: &serde_json::Value) -> Option<u8> {
    if let Some(n) = value.as_u64() {
        return u8::try_from(n).ok();
    }
    value.as_str()?.trim().parse::<u8>().ok()
}

fn parse_json_charging(value: &serde_json::Value) -> Option<bool> {
    match parse_json_u8(value) {
        Some(1) => Some(true),
        Some(0) => Some(false),
        _ => None,
    }
}

fn parse_gsi_json_object(slice: &[u8], allow_charging: bool) -> Option<TurtleBeachGsiReading> {
    let val: serde_json::Value = serde_json::from_slice(slice).ok()?;
    let obj = val.as_object()?;
    let is_gsi = obj.get("UP").and_then(serde_json::Value::as_str) == Some("GSI")
        || obj.get("OR").and_then(serde_json::Value::as_str) == Some("GSI");
    if !is_gsi {
        return None;
    }
    let kvp = obj.get("KVP")?.as_object()?;
    let level = parse_json_u8(kvp.get("240")?)?;
    if level > 100 {
        return None;
    }
    let charging = if allow_charging {
        kvp.get("250").and_then(parse_json_charging)
    } else {
        None
    };
    let name = kvp
        .get("220")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some(TurtleBeachGsiReading {
        level,
        charging,
        name,
    })
}

fn parse_quoted_field_u8<'a>(s: &'a str, key: &str) -> Option<(u8, &'a str)> {
    let rest = s.strip_prefix(key)?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix(':')?;
    let rest = rest.trim_start();
    if let Some(after_quote) = rest.strip_prefix('"') {
        let end = after_quote.find('"')?;
        let val = after_quote[..end].trim().parse::<u8>().ok()?;
        Some((val, &after_quote[end + 1..]))
    } else {
        let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len == 0 {
            return None;
        }
        let val = rest[..digits_len].parse::<u8>().ok()?;
        Some((val, &rest[digits_len..]))
    }
}

fn has_preceding_non_gsi_record(prefix: &str) -> bool {
    for tag in ["\"OR\":\"", "\"UP\":\""] {
        if let Some(pos) = prefix.rfind(tag) {
            let after = &prefix[pos + tag.len()..];
            if let Some(end) = after.find('"') {
                let record = &after[..end];
                if record != "GSI" {
                    return true;
                }
            }
        }
    }
    false
}

/// Fallback recovery when companion software consumes the first packet of a multi-report
/// Stealth Pro II GSI reply, leaving a middle fragment containing `"230":...,"240":...,"250":...`.
fn parse_split_gsi_triplet(stream: &[u8]) -> Option<TurtleBeachGsiReading> {
    let ascii: String = stream
        .iter()
        .map(|&b| {
            if (0x20..=0x7E).contains(&b) {
                b as char
            } else {
                ' '
            }
        })
        .collect();
    let mut latest = None;
    let mut offset = 0usize;
    while let Some(rel) = ascii[offset..].find("\"230\"") {
        let start = offset + rel;
        let candidate = &ascii[start..];
        if !has_preceding_non_gsi_record(&ascii[..start])
            && let Some((_v230, after_230)) = parse_quoted_field_u8(candidate, "\"230\"")
            && let Some(after_c1) = after_230.trim_start().strip_prefix(',')
            && let Some((level, after_240)) =
                parse_quoted_field_u8(after_c1.trim_start(), "\"240\"")
            && level <= 100
            && let Some(after_c2) = after_240.trim_start().strip_prefix(',')
            && let Some((chg_num, _)) = parse_quoted_field_u8(after_c2.trim_start(), "\"250\"")
            && matches!(chg_num, 0 | 1)
        {
            latest = Some(TurtleBeachGsiReading {
                level,
                charging: Some(chg_num == 1),
                name: None,
            });
        }
        offset = start + 5;
    }
    latest
}

/// Scans concatenated Turtle Beach `0x07` chunk bytes for balanced JSON GSI documents,
/// returning the newest valid reading (or split `"230"/"240"/"250"` fragment when
/// `allow_split_recovery` is enabled for Sub-family B).
pub fn parse_turtle_beach_gsi_stream(
    stream: &[u8],
    allow_charging: bool,
    allow_split_recovery: bool,
) -> Option<TurtleBeachGsiReading> {
    let mut latest: Option<TurtleBeachGsiReading> = None;
    let mut i = 0usize;
    while i + 1 < stream.len() {
        if stream[i] == b'{' && stream[i + 1] == b'"' {
            let mut depth = 0usize;
            let mut in_string = false;
            let mut escaped = false;
            let mut end_idx = None;
            for (j, &b) in stream[i..].iter().enumerate() {
                if in_string {
                    if escaped {
                        escaped = false;
                    } else if b == b'\\' {
                        escaped = true;
                    } else if b == b'"' {
                        in_string = false;
                    }
                } else {
                    match b {
                        b'"' => in_string = true,
                        b'{' => depth += 1,
                        b'}' => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                end_idx = Some(i + j + 1);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(end) = end_idx {
                if let Some(parsed) = parse_gsi_json_object(&stream[i..end], allow_charging) {
                    latest = Some(parsed);
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    if latest.is_some() {
        return latest;
    }
    if allow_split_recovery {
        return parse_split_gsi_triplet(stream);
    }
    None
}

// ---------------------------------------------------------------------------
// Live probing
// ---------------------------------------------------------------------------

fn logical_id(d: &HidDevice, profile: TurtleBeachProfile) -> String {
    let serial = d.serial.trim();
    if !serial.is_empty() {
        return build_device_id(
            "turtlebeach",
            TURTLE_BEACH_VID,
            profile.logical_pid,
            serial,
            "",
        );
    }
    format!(
        "turtlebeach:{TURTLE_BEACH_VID:04X}:{:04X}:paired",
        profile.logical_pid
    )
}

fn sleep_cancellable(ms: u64, cancel: &AtomicBool, budget: &Budget) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if budget.expired(cancel) {
            return false;
        }
        let step = end
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(15) as u32;
        if step > 0 {
            unsafe { Sleep(step) };
        }
    }
    !budget.expired(cancel)
}

fn write_tb_output(session: &HidSession, frame: &[u8; TB_REPORT_LEN], budget: &Budget) -> bool {
    let write_ms = budget.remaining_ms().min(100);
    if write_ms < 20 {
        return false;
    }
    debug_assert_eq!(frame[0], TB_OUTPUT_ID);
    session.write_report(frame, write_ms) || session.set_output_report(frame)
}

fn drain_tb_input(session: &HidSession, count: usize) {
    let mut scratch = [0u8; TB_REPORT_LEN];
    for _ in 0..count {
        scratch.fill(0);
        scratch[0] = TB_INPUT_ID;
        if !session.get_input_report(&mut scratch) || extract_tb_input_chunk(&scratch).is_none() {
            break;
        }
    }
}

fn probe_tb_coap_tunnel(
    d: &HidDevice,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<TurtleBeachGsiReading> {
    if budget.expired(cancel) || budget.remaining_ms() < 360 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    drain_tb_input(&session, 5);
    let enable_req = build_tb_coap_enable_request();
    if !write_tb_output(&session, &enable_req, budget) {
        return None;
    }
    if !sleep_cancellable(300, cancel, budget) {
        return None;
    }
    drain_tb_input(&session, 5);
    let get_req = build_tb_coap_get_gsi_request();
    if !write_tb_output(&session, &get_req, budget) {
        return None;
    }
    let mut stream = Vec::with_capacity(256);
    let mut resp = [0u8; TB_REPORT_LEN];
    for _ in 0..20u8 {
        if !sleep_cancellable(25, cancel, budget) {
            break;
        }
        resp.fill(0);
        resp[0] = TB_INPUT_ID;
        if session.get_input_report(&mut resp)
            && let Some(chunk) = extract_tb_input_chunk(&resp)
        {
            stream.extend_from_slice(chunk);
            if let Some(reading) = parse_turtle_beach_gsi_stream(&stream, false, false) {
                return Some(reading);
            }
            if stream.len() > 4096 {
                break;
            }
        }
    }
    parse_turtle_beach_gsi_stream(&stream, false, false)
}

fn probe_tb_sinf_sgsi(
    d: &HidDevice,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<TurtleBeachGsiReading> {
    if budget.expired(cancel) || budget.remaining_ms() < 120 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    let mut stream = Vec::with_capacity(512);
    let mut resp = [0u8; TB_REPORT_LEN];
    let mut total_reads = 0usize;

    let mut poll_step =
        |reads: usize, delay_ms: u64, stream: &mut Vec<u8>| -> Option<TurtleBeachGsiReading> {
            for _ in 0..reads {
                if total_reads >= 32 || budget.expired(cancel) {
                    break;
                }
                if delay_ms > 0 && !sleep_cancellable(delay_ms, cancel, budget) {
                    break;
                }
                total_reads += 1;
                resp.fill(0);
                resp[0] = TB_INPUT_ID;
                if session.get_input_report(&mut resp)
                    && let Some(chunk) = extract_tb_input_chunk(&resp)
                {
                    stream.extend_from_slice(chunk);
                    if let Some(reading) = parse_turtle_beach_gsi_stream(stream, true, false) {
                        return Some(reading);
                    }
                    if stream.len() > 4096 {
                        break;
                    }
                }
            }
            None
        };

    // Step 1: SInf session opener
    let sinf_req = build_tb_sinf_request();
    if !write_tb_output(&session, &sinf_req, budget) {
        return None;
    }
    if let Some(reading) = poll_step(6, 30, &mut stream) {
        return Some(reading);
    }

    // Step 2: SGSI primary token (14 04)
    if !budget.expired(cancel) && budget.remaining_ms() >= 80 {
        let sgsi1 = build_tb_sgsi_primary_request();
        if write_tb_output(&session, &sgsi1, budget)
            && let Some(reading) = poll_step(14, 15, &mut stream)
        {
            return Some(reading);
        }
    }

    // Step 3: SGSI fresh fallback token (11 01); capped at 5 reads if steps 1-2 saw nothing.
    if !budget.expired(cancel) && budget.remaining_ms() >= 80 {
        let sgsi2 = build_tb_sgsi_fallback_request();
        let cap = if stream.is_empty() { 5 } else { 12 };
        if write_tb_output(&session, &sgsi2, budget)
            && let Some(reading) = poll_step(cap, 20, &mut stream)
        {
            return Some(reading);
        }
    }

    parse_turtle_beach_gsi_stream(&stream, true, true)
}

/// Probes connected Turtle Beach RACE / CoAP headsets. Zero I/O when absent, when
/// `policy.listen_only` is set, or when `"turtlebeach"` is disabled. Never opens `10F5:2232`.
pub fn probe_turtle_beach_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if policy.listen_only
        || budget.expired(cancel)
        || policy.is_vid_disabled(TURTLE_BEACH_VID, "Turtle Beach")
    {
        return;
    }

    let mut candidates: Vec<(&HidDevice, TurtleBeachProfile)> = devices
        .iter()
        .filter_map(|d| {
            let profile = turtle_beach_profile(d.vid, d.pid)?;
            turtle_beach_collection_match(d).ok()?;
            Some((d, profile))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    candidates.sort_by_key(|(d, p)| turtle_beach_priority(d, *p));

    let mut resolved: HashSet<String> = HashSet::new();
    for (d, profile) in candidates {
        if budget.expired(cancel) {
            break;
        }
        let id = logical_id(d, profile);
        if resolved.contains(&id) {
            continue;
        }
        let result = match profile.protocol {
            TurtleBeachProtocol::CoapTunnel => probe_tb_coap_tunnel(d, budget, cancel),
            TurtleBeachProtocol::SinfSgsi => probe_tb_sinf_sgsi(d, budget, cancel),
        };
        if let Some(gsi) = result {
            resolved.insert(id.clone());
            let name = gsi
                .name
                .or_else(|| {
                    let trimmed = d.product.trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_owned())
                })
                .unwrap_or_else(|| profile.default_name.to_owned());
            emit(reading_with_meta(
                id,
                name,
                percent_01(i32::from(gsi.level)),
                true,
                gsi.charging.unwrap_or(false),
                BatterySource::StandardHid,
                WirelessDeviceKind::Headphones,
                None,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hid(pid: u16, page: u16, usage: u16, in_len: u16, out_len: u16) -> HidDevice {
        HidDevice {
            path: format!(r"\\?\HID#VID_10F5&PID_{pid:04X}&MI_03#1"),
            vid: TURTLE_BEACH_VID,
            pid,
            usage_page: page,
            usage,
            input_len: in_len,
            output_len: out_len,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn turtle_beach_collections_subfamily_split_and_2232_exclusion() {
        // Deferred 10F5:2232 must NEVER match or return a profile
        assert_eq!(turtle_beach_profile(TURTLE_BEACH_VID, 0x2232), None);
        assert_eq!(
            turtle_beach_collection_match(&hid(0x2232, 0xFF13, 0x0001, 62, 62)),
            Err("deferred_pid")
        );

        // Enabled PIDs and protocol split (Atlas Air 225E is strictly SinfSgsi, not CoAP)
        for pid in [0x2250u16, 0x2251, 0x2262, 0x2253] {
            let p = turtle_beach_profile(TURTLE_BEACH_VID, pid).unwrap();
            assert_eq!(p.protocol, TurtleBeachProtocol::CoapTunnel);
            assert_eq!(p.logical_pid, 0x2250);
        }
        for pid in [0x229Bu16, 0x2285, 0x229E, 0x225E] {
            let p = turtle_beach_profile(TURTLE_BEACH_VID, pid).unwrap();
            assert_eq!(p.protocol, TurtleBeachProtocol::SinfSgsi);
        }

        // Collection priority: FF13:0001 < other FF13 < other >=FF00; standard audio rejected
        let p = turtle_beach_profile(TURTLE_BEACH_VID, 0x2251).unwrap();
        let c0 = hid(0x2251, 0xFF13, 0x0001, 62, 62);
        let c1 = hid(0x2251, 0xFF13, 0x0002, 62, 62);
        let c2 = hid(0x2251, 0xFF00, 0x0001, 62, 62);
        assert_eq!(turtle_beach_collection_match(&c0), Ok("tb_race_ff13:0001"));
        assert_eq!(turtle_beach_collection_match(&c1), Ok("tb_race_ff13"));
        assert_eq!(turtle_beach_collection_match(&c2), Ok("tb_race_vendor"));
        assert!(turtle_beach_priority(&c0, p) < turtle_beach_priority(&c1, p));
        assert!(turtle_beach_priority(&c1, p) < turtle_beach_priority(&c2, p));
        assert_eq!(
            turtle_beach_collection_match(&hid(0x2251, 0x000C, 0x0001, 62, 62)),
            Err("usage_page_or_usage")
        );
        assert_eq!(
            turtle_beach_collection_match(&hid(0x2251, 0xFF13, 0x0001, 64, 64)),
            Err("report_length")
        );
    }

    #[test]
    fn turtle_beach_coap_and_sinf_sgsi_vectors() {
        // Vector 1: Stealth 700 Gen 3 CoAP (68% split across two 0x07 reports)
        let en = build_tb_coap_enable_request();
        assert_eq!(
            &en[..9],
            &[0x06, 0x06, 0x00, 0x05, 0x5A, 0x02, 0x00, 0x42, 0x99]
        );
        let get_gsi = build_tb_coap_get_gsi_request();
        assert_eq!(
            &get_gsi[..17],
            &[
                0x06, 0x0E, 0x00, 0x05, 0x5A, 0x0A, 0x00, 0x02, 0x99, 0x40, 0x01, 0x00, 0x01, 0xB3,
                0x47, 0x53, 0x49
            ]
        );

        let mut r1 = [0u8; 62];
        r1[..33].copy_from_slice(&[
            0x07, 0x1E, 0x00, 0x7B, 0x22, 0x4F, 0x52, 0x22, 0x3A, 0x22, 0x47, 0x53, 0x49, 0x22,
            0x2C, 0x22, 0x4B, 0x56, 0x50, 0x22, 0x3A, 0x7B, 0x22, 0x32, 0x32, 0x30, 0x22, 0x3A,
            0x22, 0x53, 0x74, 0x65, 0x61,
        ]);
        let mut r2 = [0u8; 62];
        r2[..30].copy_from_slice(&[
            0x07, 0x1B, 0x00, 0x6C, 0x74, 0x68, 0x20, 0x37, 0x30, 0x30, 0x20, 0x47, 0x65, 0x6E,
            0x20, 0x33, 0x22, 0x2C, 0x22, 0x32, 0x34, 0x30, 0x22, 0x3A, 0x22, 0x36, 0x38, 0x22,
            0x7D, 0x7D,
        ]);
        let mut s1 = Vec::new();
        s1.extend_from_slice(extract_tb_input_chunk(&r1).unwrap());
        s1.extend_from_slice(extract_tb_input_chunk(&r2).unwrap());
        assert_eq!(
            parse_turtle_beach_gsi_stream(&s1, false, false),
            Some(TurtleBeachGsiReading {
                level: 68,
                charging: None,
                name: Some("Stealth 700 Gen 3".to_owned()),
            })
        );

        // Vector 2: Stealth Pro II / Atlas Air SInf + SGSI (86% charging)
        let sinf = build_tb_sinf_request();
        assert_eq!(&sinf[23..27], b"SInf");
        let sgsi1 = build_tb_sgsi_primary_request();
        assert_eq!(&sgsi1[12..14], &[0x14, 0x04]);
        assert_eq!(&sgsi1[23..27], b"SGSI");
        let sgsi2 = build_tb_sgsi_fallback_request();
        assert_eq!(&sgsi2[12..14], &[0x11, 0x01]);
        assert_eq!(&sgsi2[23..27], b"SGSI");

        let mut r3 = [0u8; 62];
        r3[..54].copy_from_slice(&[
            0x07, 0x33, 0x00, 0x7B, 0x22, 0x4F, 0x52, 0x22, 0x3A, 0x22, 0x47, 0x53, 0x49, 0x22,
            0x2C, 0x22, 0x4B, 0x56, 0x50, 0x22, 0x3A, 0x7B, 0x22, 0x32, 0x33, 0x30, 0x22, 0x3A,
            0x22, 0x32, 0x22, 0x2C, 0x22, 0x32, 0x34, 0x30, 0x22, 0x3A, 0x22, 0x38, 0x36, 0x22,
            0x2C, 0x22, 0x32, 0x35, 0x30, 0x22, 0x3A, 0x22, 0x31, 0x22, 0x7D, 0x7D,
        ]);
        let chunk3 = extract_tb_input_chunk(&r3).unwrap();
        assert_eq!(
            parse_turtle_beach_gsi_stream(chunk3, true, true),
            Some(TurtleBeachGsiReading {
                level: 86,
                charging: Some(true),
                name: None,
            })
        );

        // Non-GSI JSON record ("Inf") ignored; split fragment recovered only without non-GSI prefix
        let non_gsi = br#"{"OR":"Inf","KVP":{"230":"2","240":"50","250":"0"}}"#;
        assert_eq!(parse_turtle_beach_gsi_stream(non_gsi, true, true), None);

        let split_frag = br#"230":"2","240":"0","250":"0"}}"#;
        assert_eq!(parse_turtle_beach_gsi_stream(split_frag, true, false), None);
        let split_frag_valid = br#"..."230":"2","240":"0","250":"0"}}"#;
        assert_eq!(
            parse_turtle_beach_gsi_stream(split_frag_valid, true, true),
            Some(TurtleBeachGsiReading {
                level: 0,
                charging: Some(false),
                name: None,
            })
        );
    }
}
