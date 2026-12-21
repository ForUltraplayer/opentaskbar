//! Jabra GNP (`VID 0x0B0E`) wireless headset and Link dongle battery readers.
//!
//! Covers 15 explicitly listed PIDs:
//! - Jabra Link 380 (`24C7`, `24C8`, `24C9`, `24CA`, `24E9`): `dst = 0x04`, `0xFF00:0x0001`.
//! - Jabra Link 390 (`2E50`, `2E51`, `2E56`, `2E57`): `dst = 0x04`, `0xFF00:0x0005` -> `0x0001`.
//! - Evolve2 65 Flex (`2517`, `2518`, `2519`): `dst = 0x08`, `0xFF00:0x0005` -> `0x0001`.
//! - Evolve3 75 (`2546`, `2547`, `2548`): `dst = 0x08`, `0xFF00:0x0005` -> `0x0001`.
//!
//! Strictly read-only GET opcodes (`12/02` battery, `02/00` headset name). Unlisted PIDs,
//! including DECT base stations (`0x1000..=0x1151`, `0xA700..=0xA706`, `0xAE60..=0xAE63`),
//! are never opened or written to.

use crate::wireless_battery::vendors::*;

pub const JABRA_VID: u16 = 0x0B0E;

const JABRA_REPORT_ID: u8 = 0x05;
const JABRA_REPORT_LEN: usize = 64;
const JABRA_DST_DONGLE_PEER: u8 = 0x04;
const JABRA_DST_USB_HEADSET: u8 = 0x08;
const JABRA_CMD_BATTERY: u8 = 0x12;
const JABRA_SUB_BATTERY: u8 = 0x02;
const JABRA_CMD_NAME: u8 = 0x02;
const JABRA_SUB_NAME: u8 = 0x00;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JabraUsagePreference {
    Only0001,
    Prefer0005Then0001,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JabraAudioProfile {
    pub pid: u16,
    pub dst: u8,
    pub usage_pref: JabraUsagePreference,
    pub default_name: &'static str,
}

const fn jabra_profile(
    pid: u16,
    dst: u8,
    usage_pref: JabraUsagePreference,
    default_name: &'static str,
) -> JabraAudioProfile {
    JabraAudioProfile {
        pid,
        dst,
        usage_pref,
        default_name,
    }
}

const JABRA_AUDIO_PROFILES: &[JabraAudioProfile] = &[
    // Jabra Link 380 dongles (dst = 0x04, FF00:0001)
    jabra_profile(
        0x24C7,
        JABRA_DST_DONGLE_PEER,
        JabraUsagePreference::Only0001,
        "Jabra Link 380",
    ),
    jabra_profile(
        0x24C8,
        JABRA_DST_DONGLE_PEER,
        JabraUsagePreference::Only0001,
        "Jabra Link 380",
    ),
    jabra_profile(
        0x24C9,
        JABRA_DST_DONGLE_PEER,
        JabraUsagePreference::Only0001,
        "Jabra Link 380",
    ),
    jabra_profile(
        0x24CA,
        JABRA_DST_DONGLE_PEER,
        JabraUsagePreference::Only0001,
        "Jabra Link 380",
    ),
    jabra_profile(
        0x24E9,
        JABRA_DST_DONGLE_PEER,
        JabraUsagePreference::Only0001,
        "Jabra Link 380",
    ),
    // Jabra Link 390 dongles (dst = 0x04, prefer FF00:0005, fallback FF00:0001)
    jabra_profile(
        0x2E50,
        JABRA_DST_DONGLE_PEER,
        JabraUsagePreference::Prefer0005Then0001,
        "Jabra Link 390",
    ),
    jabra_profile(
        0x2E51,
        JABRA_DST_DONGLE_PEER,
        JabraUsagePreference::Prefer0005Then0001,
        "Jabra Link 390",
    ),
    jabra_profile(
        0x2E56,
        JABRA_DST_DONGLE_PEER,
        JabraUsagePreference::Prefer0005Then0001,
        "Jabra Link 390",
    ),
    jabra_profile(
        0x2E57,
        JABRA_DST_DONGLE_PEER,
        JabraUsagePreference::Prefer0005Then0001,
        "Jabra Link 390",
    ),
    // Jabra Evolve2 65 Flex USB cable (dst = 0x08, prefer FF00:0005, fallback FF00:0001)
    jabra_profile(
        0x2517,
        JABRA_DST_USB_HEADSET,
        JabraUsagePreference::Prefer0005Then0001,
        "Jabra Evolve2 65 Flex",
    ),
    jabra_profile(
        0x2518,
        JABRA_DST_USB_HEADSET,
        JabraUsagePreference::Prefer0005Then0001,
        "Jabra Evolve2 65 Flex",
    ),
    jabra_profile(
        0x2519,
        JABRA_DST_USB_HEADSET,
        JabraUsagePreference::Prefer0005Then0001,
        "Jabra Evolve2 65 Flex",
    ),
    // Jabra Evolve3 75 USB cable (dst = 0x08, prefer FF00:0005, fallback FF00:0001)
    jabra_profile(
        0x2546,
        JABRA_DST_USB_HEADSET,
        JabraUsagePreference::Prefer0005Then0001,
        "Jabra Evolve3 75",
    ),
    jabra_profile(
        0x2547,
        JABRA_DST_USB_HEADSET,
        JabraUsagePreference::Prefer0005Then0001,
        "Jabra Evolve3 75",
    ),
    jabra_profile(
        0x2548,
        JABRA_DST_USB_HEADSET,
        JabraUsagePreference::Prefer0005Then0001,
        "Jabra Evolve3 75",
    ),
];

pub fn jabra_audio_profile(vid: u16, pid: u16) -> Option<JabraAudioProfile> {
    if vid != JABRA_VID {
        return None;
    }
    JABRA_AUDIO_PROFILES.iter().copied().find(|p| p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn jabra_audio_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    let Some(profile) = jabra_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    if d.usage_page != 0xFF00 {
        return Err("usage_page_or_usage");
    }
    let usage_ok = match profile.usage_pref {
        JabraUsagePreference::Only0001 => d.usage == 0x0001,
        JabraUsagePreference::Prefer0005Then0001 => matches!(d.usage, 0x0005 | 0x0001),
    };
    if !usage_ok {
        return Err("usage_page_or_usage");
    }
    if usize::from(d.input_len) < JABRA_REPORT_LEN || usize::from(d.output_len) < JABRA_REPORT_LEN {
        return Err("report_length");
    }
    if d.usage == 0x0005 {
        Ok("jabra_gnp_ff00:0005")
    } else {
        Ok("jabra_gnp_ff00:0001")
    }
}

fn jabra_collection_priority(d: &HidDevice, profile: JabraAudioProfile) -> (u8, u8) {
    let link_rank = if profile.dst == JABRA_DST_USB_HEADSET {
        0u8
    } else {
        1u8
    };
    let usage_rank = match (profile.usage_pref, d.usage) {
        (JabraUsagePreference::Prefer0005Then0001, 0x0005) => 0u8,
        (_, 0x0001) => 1u8,
        _ => 2u8,
    };
    (link_rank, usage_rank)
}

// ---------------------------------------------------------------------------
// Pure GNP request builders & reply parsers
// ---------------------------------------------------------------------------

/// Builds a 64-byte read-only Jabra GNP GET request (`type = 1`, empty payload => `b[4] = 0x46`).
pub fn build_jabra_gnp_get(dst: u8, seq: u8, cmd: u8, sub: u8, out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(JABRA_REPORT_LEN)];
    frame[0] = JABRA_REPORT_ID;
    frame[1] = dst;
    frame[2] = 0x00;
    frame[3] = seq;
    frame[4] = 0x46;
    frame[5] = cmd;
    frame[6] = sub;
    frame
}

pub fn build_jabra_battery_request(dst: u8, seq: u8, out_len: usize) -> Vec<u8> {
    build_jabra_gnp_get(dst, seq, JABRA_CMD_BATTERY, JABRA_SUB_BATTERY, out_len)
}

pub fn build_jabra_name_request(dst: u8, seq: u8, out_len: usize) -> Vec<u8> {
    build_jabra_gnp_get(dst, seq, JABRA_CMD_NAME, JABRA_SUB_NAME, out_len)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JabraBatteryStatus {
    pub level: u8,
    pub charging: bool,
    pub low: bool,
    pub fast_charging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JabraGnpPacket<'a> {
    Data(&'a [u8]),
    Offline,
    Unsupported(u8),
    Ignore,
}

/// Classifies a Jabra GNP Report `0x05` reply against `(dst, seq, cmd, sub)`.
/// Filters out unsolicited events (`(r[4] & 0xC0) != 0xC0`) and replies for other sequences.
pub fn classify_jabra_gnp_reply(
    raw: &[u8],
    dst: u8,
    seq: u8,
    cmd: u8,
    sub: u8,
) -> JabraGnpPacket<'_> {
    if raw.len() < 7
        || raw[0] != JABRA_REPORT_ID
        || raw[1] != 0x00
        || raw[2] != dst
        || raw[3] != seq
        || (raw[4] & 0xC0) != 0xC0
    {
        return JabraGnpPacket::Ignore;
    }
    if raw[5] == 0xFE {
        return match raw[6] {
            0xF3..=0xF5 => JabraGnpPacket::Offline,
            reason => JabraGnpPacket::Unsupported(reason),
        };
    }
    if raw[5] != cmd || raw[6] != sub {
        return JabraGnpPacket::Ignore;
    }
    let frame_len = usize::from(raw[4] & 0x3F);
    if frame_len < 6 || frame_len + 1 > raw.len() {
        return JabraGnpPacket::Ignore;
    }
    JabraGnpPacket::Data(&raw[7..=frame_len])
}

/// Decodes a Jabra GNP Battery (`12/02`) payload (`p[0]` = flags, `p[1]` = percent `0..=100`).
pub fn parse_jabra_battery_payload(payload: &[u8]) -> Option<JabraBatteryStatus> {
    if payload.len() < 2 || payload[1] > 100 {
        return None;
    }
    let flags = payload[0];
    Some(JabraBatteryStatus {
        level: payload[1],
        charging: (flags & 0x01) != 0,
        low: (flags & 0x02) != 0,
        fast_charging: (flags & 0x40) != 0,
    })
}

/// Decodes a Jabra GNP Headset Name (`02/00`) payload (`p[0]` = name len, `p[1..1+n]` = UTF-8).
pub fn parse_jabra_name_payload(payload: &[u8]) -> Option<String> {
    if payload.len() < 2 {
        return None;
    }
    let name_len = usize::from(payload[0]);
    if name_len == 0 || name_len > payload.len() - 1 {
        return None;
    }
    let text = std::str::from_utf8(&payload[1..=name_len])
        .ok()?
        .trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!text.is_empty()).then(|| text.to_owned())
}

// ---------------------------------------------------------------------------
// Cached headset name per dongle path (cleared on offline / reset)
// ---------------------------------------------------------------------------

static JABRA_CACHED_NAMES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
static JABRA_NEXT_SEQ: AtomicU64 = AtomicU64::new(0x20);

fn next_jabra_seq() -> u8 {
    (JABRA_NEXT_SEQ.fetch_add(1, Ordering::Relaxed) & 0xFF) as u8
}

pub fn clear_jabra_audio_state() {
    if let Some(lock) = JABRA_CACHED_NAMES.get() {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

fn get_cached_jabra_name(key: &str) -> Option<String> {
    let map = JABRA_CACHED_NAMES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let found = map.get(key).cloned();
    drop(map);
    found
}

fn set_cached_jabra_name(key: &str, name: String) {
    let mut map = JABRA_CACHED_NAMES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if map.len() < 16 {
        map.insert(key.to_owned(), name);
    }
    drop(map);
}

fn clear_cached_jabra_name(key: &str) {
    let Some(lock) = JABRA_CACHED_NAMES.get() else {
        return;
    };
    let mut map = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.remove(key);
    drop(map);
}

// ---------------------------------------------------------------------------
// Live probing
// ---------------------------------------------------------------------------

fn drain_input_reports(session: &HidSession, buf_len: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..6 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

enum JabraProbeOutcome {
    Online(JabraBatteryStatus, Option<String>),
    Offline,
    NoResponse,
}

fn probe_jabra_collection(
    d: &HidDevice,
    profile: JabraAudioProfile,
    cache_key: &str,
    budget: &Budget,
    cancel: &AtomicBool,
) -> JabraProbeOutcome {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return JabraProbeOutcome::NoResponse;
    }
    let Some(session) = HidSession::open(&d.path, false) else {
        return JabraProbeOutcome::NoResponse;
    };
    let out_len = usize::from(d.output_len).max(JABRA_REPORT_LEN);
    let in_len = usize::from(d.input_len).max(JABRA_REPORT_LEN);
    drain_input_reports(&session, in_len);

    let seq = next_jabra_seq();
    let req = build_jabra_battery_request(profile.dst, seq, out_len);
    let mut resp = vec![0u8; in_len];
    let wait_ms = budget.remaining_ms().min(550);
    if wait_ms < 40 {
        return JabraProbeOutcome::NoResponse;
    }

    let Some(bytes) = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        16,
        |pkt| {
            !matches!(
                classify_jabra_gnp_reply(
                    pkt,
                    profile.dst,
                    seq,
                    JABRA_CMD_BATTERY,
                    JABRA_SUB_BATTERY,
                ),
                JabraGnpPacket::Ignore
            )
        },
        cancel,
    ) else {
        return JabraProbeOutcome::NoResponse;
    };

    let battery = match classify_jabra_gnp_reply(
        &resp[..bytes],
        profile.dst,
        seq,
        JABRA_CMD_BATTERY,
        JABRA_SUB_BATTERY,
    ) {
        JabraGnpPacket::Data(payload) => match parse_jabra_battery_payload(payload) {
            Some(status) => status,
            None => return JabraProbeOutcome::NoResponse,
        },
        JabraGnpPacket::Offline => {
            clear_cached_jabra_name(cache_key);
            return JabraProbeOutcome::Offline;
        }
        JabraGnpPacket::Unsupported(_) | JabraGnpPacket::Ignore => {
            return JabraProbeOutcome::NoResponse;
        }
    };

    let mut name = get_cached_jabra_name(cache_key);
    if name.is_none()
        && profile.dst == JABRA_DST_DONGLE_PEER
        && !budget.expired(cancel)
        && budget.remaining_ms() >= 100
    {
        let name_seq = next_jabra_seq();
        let name_req = build_jabra_name_request(profile.dst, name_seq, out_len);
        let name_ms = budget.remaining_ms().min(300);
        if let Some(n) = session.transact_bounded(
            &name_req,
            &mut resp,
            name_ms,
            12,
            |pkt| {
                !matches!(
                    classify_jabra_gnp_reply(
                        pkt,
                        profile.dst,
                        name_seq,
                        JABRA_CMD_NAME,
                        JABRA_SUB_NAME,
                    ),
                    JabraGnpPacket::Ignore
                )
            },
            cancel,
        ) && let JabraGnpPacket::Data(payload) = classify_jabra_gnp_reply(
            &resp[..n],
            profile.dst,
            name_seq,
            JABRA_CMD_NAME,
            JABRA_SUB_NAME,
        ) && let Some(parsed_name) = parse_jabra_name_payload(payload)
        {
            set_cached_jabra_name(cache_key, parsed_name.clone());
            name = Some(parsed_name);
        }
    }

    JabraProbeOutcome::Online(battery, name)
}

/// Probes connected Jabra GNP headsets and Link 380/390 dongles. Performs zero I/O when no
/// listed `0B0E` PID is connected, when `policy.listen_only` is set, or when `"jabra"` is
/// disabled. Prefers USB cable readings over paired Link dongle duplicates.
pub fn probe_jabra_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if policy.listen_only || budget.expired(cancel) || policy.is_vid_disabled(JABRA_VID, "Jabra") {
        return;
    }

    let mut candidates: Vec<(&HidDevice, JabraAudioProfile)> = devices
        .iter()
        .filter_map(|d| {
            let profile = jabra_audio_profile(d.vid, d.pid)?;
            jabra_audio_collection_match(d).ok()?;
            Some((d, profile))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    candidates.sort_by_key(|(d, p)| jabra_collection_priority(d, *p));

    let mut resolved_ids: HashSet<String> = HashSet::new();
    let mut cable_names: HashSet<String> = HashSet::new();

    for (d, profile) in candidates {
        if budget.expired(cancel) {
            break;
        }
        let id = d.id("jabra");
        if resolved_ids.contains(&id) {
            continue;
        }
        match probe_jabra_collection(d, profile, &id, budget, cancel) {
            JabraProbeOutcome::Online(status, queried_name) => {
                resolved_ids.insert(id.clone());
                let display = queried_name
                    .or_else(|| {
                        let trimmed = d.product.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_owned())
                    })
                    .unwrap_or_else(|| profile.default_name.to_owned());
                let norm = normalize_name(&display);
                if profile.dst == JABRA_DST_USB_HEADSET {
                    cable_names.insert(norm);
                } else if cable_names.contains(&norm) {
                    // Same headset already answered over USB cable; avoid duplicate row.
                    continue;
                }
                emit(reading_with_meta(
                    id,
                    display,
                    percent_01(i32::from(status.level)),
                    true,
                    status.charging,
                    BatterySource::StandardHid,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
            }
            JabraProbeOutcome::Offline => {
                resolved_ids.insert(id);
            }
            JabraProbeOutcome::NoResponse => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hid(pid: u16, page: u16, usage: u16, in_len: u16, out_len: u16) -> HidDevice {
        HidDevice {
            path: format!(r"\\?\HID#VID_0B0E&PID_{pid:04X}&MI_03#1"),
            vid: JABRA_VID,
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
    fn jabra_collections_priority_and_dect_exclusion() {
        // Link 380: FF00:0001 only (rejects 0005)
        assert_eq!(
            jabra_audio_collection_match(&hid(0x24C7, 0xFF00, 0x0001, 64, 64)),
            Ok("jabra_gnp_ff00:0001")
        );
        assert_eq!(
            jabra_audio_collection_match(&hid(0x24C7, 0xFF00, 0x0005, 64, 64)),
            Err("usage_page_or_usage")
        );

        // Link 390 / Evolve2 65 Flex / Evolve3 75: prefer FF00:0005, fallback FF00:0001
        for pid in [0x2E51u16, 0x2E57, 0x2519, 0x2548] {
            let p = jabra_audio_profile(JABRA_VID, pid).expect("listed");
            let c5 = hid(pid, 0xFF00, 0x0005, 64, 64);
            let c1 = hid(pid, 0xFF00, 0x0001, 64, 64);
            assert_eq!(jabra_audio_collection_match(&c5), Ok("jabra_gnp_ff00:0005"));
            assert_eq!(jabra_audio_collection_match(&c1), Ok("jabra_gnp_ff00:0001"));
            assert!(jabra_collection_priority(&c5, p) < jabra_collection_priority(&c1, p));
            assert_eq!(
                jabra_audio_collection_match(&hid(pid, 0xFF00, 0x0005, 63, 64)),
                Err("report_length")
            );
        }

        // USB cable (dst 0x08) sorts ahead of Link dongle (dst 0x04)
        let cable = hid(0x2548, 0xFF00, 0x0005, 64, 64);
        let dongle = hid(0x2E57, 0xFF00, 0x0005, 64, 64);
        assert!(
            jabra_collection_priority(&cable, jabra_audio_profile(JABRA_VID, 0x2548).unwrap())
                < jabra_collection_priority(
                    &dongle,
                    jabra_audio_profile(JABRA_VID, 0x2E57).unwrap()
                )
        );

        // DECT base stations must never match
        for dect_pid in [0x1000u16, 0x1042, 0x1151, 0xA700, 0xA706, 0xAE60, 0xAE63] {
            assert_eq!(
                jabra_audio_collection_match(&hid(dect_pid, 0xFF00, 0x0001, 64, 64)),
                Err("pid")
            );
        }
    }

    #[test]
    fn jabra_gnp_vectors_and_edge_cases() {
        // Vector 1: Link 390 (dst = 0x04, seq = 0x20, 82% discharging)
        let req1 = build_jabra_battery_request(0x04, 0x20, 64);
        assert_eq!(req1.len(), 64);
        assert_eq!(&req1[..7], &[0x05, 0x04, 0x00, 0x20, 0x46, 0x12, 0x02]);
        assert!(req1[7..].iter().all(|&b| b == 0));

        let mut rep1 = [0u8; 64];
        rep1[..11].copy_from_slice(&[
            0x05, 0x00, 0x04, 0x20, 0xCA, 0x12, 0x02, 0x00, 0x52, 0x0F, 0xA0,
        ]);
        let JabraGnpPacket::Data(p1) =
            classify_jabra_gnp_reply(&rep1, 0x04, 0x20, JABRA_CMD_BATTERY, JABRA_SUB_BATTERY)
        else {
            panic!("expected data reply");
        };
        assert_eq!(p1, &[0x00, 0x52, 0x0F, 0xA0]);
        assert_eq!(
            parse_jabra_battery_payload(p1),
            Some(JabraBatteryStatus {
                level: 82,
                charging: false,
                low: false,
                fast_charging: false,
            })
        );

        // Unsolicited event (type = 0 -> b[4] top bits 00) and wrong seq/dst are ignored
        let mut unsol = rep1;
        unsol[4] = 0x0A;
        assert_eq!(
            classify_jabra_gnp_reply(&unsol, 0x04, 0x20, JABRA_CMD_BATTERY, JABRA_SUB_BATTERY),
            JabraGnpPacket::Ignore
        );
        assert_eq!(
            classify_jabra_gnp_reply(&rep1, 0x04, 0x21, JABRA_CMD_BATTERY, JABRA_SUB_BATTERY),
            JabraGnpPacket::Ignore
        );

        // Vector 2: Evolve3 75 USB cable (dst = 0x08, seq = 0x21, 65% fast charging)
        let req2 = build_jabra_battery_request(0x08, 0x21, 64);
        assert_eq!(&req2[..7], &[0x05, 0x08, 0x00, 0x21, 0x46, 0x12, 0x02]);
        let mut rep2 = [0u8; 64];
        rep2[..9].copy_from_slice(&[0x05, 0x00, 0x08, 0x21, 0xC8, 0x12, 0x02, 0x41, 0x41]);
        let JabraGnpPacket::Data(p2) =
            classify_jabra_gnp_reply(&rep2, 0x08, 0x21, JABRA_CMD_BATTERY, JABRA_SUB_BATTERY)
        else {
            panic!("expected data reply");
        };
        assert_eq!(
            parse_jabra_battery_payload(p2),
            Some(JabraBatteryStatus {
                level: 65,
                charging: true,
                low: false,
                fast_charging: true,
            })
        );

        // Real 0% battery is valid and distinct from NACK 0xF3 offline
        assert_eq!(
            parse_jabra_battery_payload(&[0x02, 0x00]),
            Some(JabraBatteryStatus {
                level: 0,
                charging: false,
                low: true,
                fast_charging: false,
            })
        );
        assert_eq!(parse_jabra_battery_payload(&[0x00, 101]), None);

        // Vector 3: Offline NACK (0xFE 0xF3 / 0xF4 / 0xF5)
        for reason in [0xF3u8, 0xF4, 0xF5] {
            let mut nack = [0u8; 64];
            nack[..7].copy_from_slice(&[0x05, 0x00, 0x04, 0x22, 0xC6, 0xFE, reason]);
            assert_eq!(
                classify_jabra_gnp_reply(&nack, 0x04, 0x22, JABRA_CMD_BATTERY, JABRA_SUB_BATTERY),
                JabraGnpPacket::Offline
            );
        }

        // Vector 4: Headset Name GET (dst = 0x04, seq = 0x23)
        let req4 = build_jabra_name_request(0x04, 0x23, 64);
        assert_eq!(&req4[..7], &[0x05, 0x04, 0x00, 0x23, 0x46, 0x02, 0x00]);
        let mut rep4 = [0u8; 64];
        rep4[..24].copy_from_slice(&[
            0x05, 0x00, 0x04, 0x23, 0xD7, 0x02, 0x00, 0x10, 0x4A, 0x61, 0x62, 0x72, 0x61, 0x20,
            0x45, 0x76, 0x6F, 0x6C, 0x76, 0x65, 0x33, 0x20, 0x37, 0x35,
        ]);
        let JabraGnpPacket::Data(p4) =
            classify_jabra_gnp_reply(&rep4, 0x04, 0x23, JABRA_CMD_NAME, JABRA_SUB_NAME)
        else {
            panic!("expected name reply");
        };
        assert_eq!(
            parse_jabra_name_payload(p4).as_deref(),
            Some("Jabra Evolve3 75")
        );
    }
}
