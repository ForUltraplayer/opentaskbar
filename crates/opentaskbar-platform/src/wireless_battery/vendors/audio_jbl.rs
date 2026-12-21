#![allow(clippy::undocumented_unsafe_blocks)]
//! JBL and AKG (`VID 0x0ECB`) wireless headset battery readers.
//!
//! Covers strictly listed PIDs across three distinct protocols:
//! - JBL HIDV1 (`205C`, `2069`, `206B`, `2088`, `2115`) & Quantum 800 (`203E`):
//!   read-only `HidD_GetFeature` (`0x68` link, `0x49` percentage) plus Q910 (`2088`) passive
//!   `0xFF13:0x0001` Report `0x08` fallback.
//! - JBL HIDV3 (`2125`/`2126`, `2127`/`2128`, `213B`/`213D`, `213E`/`2140`, `218D`/`218E`,
//!   `219A`/`219B`, `21A7`/`21A9`): `0xFF12` `SetFeature(0x88)` + Interrupt Input Report `0x86`.
//! - AKG N9 Hybrid (`20D9`): interface 3 `0xFF13:0x0001` exact 62 B Output Report `0x06` +
//!   control `HidD_GetInputReport(0x07, 62)` Airoha RACE query.

use crate::wireless_battery::vendors::*;

pub const JBL_VID: u16 = 0x0ECB;
pub const JBL_Q810_PID: u16 = 0x2069;
pub const JBL_Q810_CHARGER_USB_PID: u16 = 0x206A;
pub const JBL_Q910_PID: u16 = 0x2088;
pub const AKG_N9_HYBRID_PID: u16 = 0x20D9;

const JBL_HIDV3_REQ: [u8; 11] = [
    0x88, 0x00, 0xDD, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00, 0x0D, 0x00,
];
const AKG_REPORT_LEN: usize = 62;
const AKG_REQ_PREFIX: [u8; 10] = [0x06, 0x07, 0x80, 0x05, 0x5A, 0x03, 0x00, 0xD6, 0x0C, 0x00];
const AKG_REPLY_MARKER: [u8; 7] = [0x05, 0x5D, 0x05, 0x00, 0xD6, 0x0C, 0x00];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JblAudioProtocol {
    HidV1Quantum800,
    HidV1Iface5,
    HidV1Quantum350,
    HidV1Quantum360,
    HidV3,
    AkgN9Hybrid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JblLinkRole {
    Standalone,
    Receiver,
    Cable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JblAudioProfile {
    pub pid: u16,
    pub logical_pid: u16,
    pub link: JblLinkRole,
    pub protocol: JblAudioProtocol,
    pub default_name: &'static str,
}

const fn jbl_v1(
    pid: u16,
    protocol: JblAudioProtocol,
    default_name: &'static str,
) -> JblAudioProfile {
    JblAudioProfile {
        pid,
        logical_pid: pid,
        link: JblLinkRole::Standalone,
        protocol,
        default_name,
    }
}

const fn jbl_v3(
    pid: u16,
    logical_pid: u16,
    link: JblLinkRole,
    default_name: &'static str,
) -> JblAudioProfile {
    JblAudioProfile {
        pid,
        logical_pid,
        link,
        protocol: JblAudioProtocol::HidV3,
        default_name,
    }
}

const JBL_AUDIO_PROFILES: &[JblAudioProfile] = &[
    // HIDV1 & Quantum 800 (6 PIDs, strictly read-only)
    jbl_v1(0x203E, JblAudioProtocol::HidV1Quantum800, "JBL Quantum 800"),
    jbl_v1(0x205C, JblAudioProtocol::HidV1Iface5, "JBL Quantum 610"),
    jbl_v1(
        JBL_Q810_PID,
        JblAudioProtocol::HidV1Iface5,
        "JBL Quantum 810",
    ),
    jbl_v1(0x206B, JblAudioProtocol::HidV1Quantum350, "JBL Quantum 350"),
    jbl_v1(
        JBL_Q910_PID,
        JblAudioProtocol::HidV1Iface5,
        "JBL Quantum 910",
    ),
    jbl_v1(0x2115, JblAudioProtocol::HidV1Quantum360, "JBL Quantum 360"),
    // HIDV3 (14 PIDs = 7 receiver/cable pairs)
    jbl_v3(0x2125, 0x2125, JblLinkRole::Receiver, "JBL Quantum 650"),
    jbl_v3(0x2126, 0x2125, JblLinkRole::Cable, "JBL Quantum 650"),
    jbl_v3(0x2127, 0x2127, JblLinkRole::Receiver, "JBL Quantum 950"),
    jbl_v3(0x2128, 0x2127, JblLinkRole::Cable, "JBL Quantum 950"),
    jbl_v3(0x213B, 0x213B, JblLinkRole::Receiver, "JBL Quantum 650X"),
    jbl_v3(0x213D, 0x213B, JblLinkRole::Cable, "JBL Quantum 650X"),
    jbl_v3(0x213E, 0x213E, JblLinkRole::Receiver, "JBL Quantum 950X"),
    jbl_v3(0x2140, 0x213E, JblLinkRole::Cable, "JBL Quantum 950X"),
    jbl_v3(0x218D, 0x218D, JblLinkRole::Receiver, "JBL Quantum 520"),
    jbl_v3(0x218E, 0x218D, JblLinkRole::Cable, "JBL Quantum 520"),
    jbl_v3(0x219A, 0x219A, JblLinkRole::Receiver, "JBL Quantum 850"),
    jbl_v3(0x219B, 0x219A, JblLinkRole::Cable, "JBL Quantum 850"),
    jbl_v3(0x21A7, 0x21A7, JblLinkRole::Receiver, "JBL Quantum 520X"),
    jbl_v3(0x21A9, 0x21A7, JblLinkRole::Cable, "JBL Quantum 520X"),
    // AKG N9 Hybrid (1 PID)
    jbl_v1(
        AKG_N9_HYBRID_PID,
        JblAudioProtocol::AkgN9Hybrid,
        "AKG N9 Hybrid",
    ),
];

pub fn jbl_audio_profile(vid: u16, pid: u16) -> Option<JblAudioProfile> {
    if vid != JBL_VID {
        return None;
    }
    JBL_AUDIO_PROFILES.iter().copied().find(|p| p.pid == pid)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JblCollectionKind {
    HidV1Feature,
    Q910PassiveFallback,
    HidV3,
    AkgN9Hybrid,
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn jbl_audio_collection_match(d: &HidDevice) -> Result<JblCollectionKind, &'static str> {
    let Some(profile) = jbl_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    let mi = hid_interface_number(&d.path);
    match profile.protocol {
        JblAudioProtocol::HidV1Quantum800 => {
            if mi.is_some_and(|n| n != 5) {
                return Err("interface");
            }
            if d.usage_page != 0xFF00 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.feature_len != 64 {
                return Err("report_length");
            }
            Ok(JblCollectionKind::HidV1Feature)
        }
        JblAudioProtocol::HidV1Iface5 => {
            if d.pid == JBL_Q910_PID
                && d.usage_page == 0xFF13
                && d.usage == 0x0001
                && d.input_len >= 2
                && mi.is_none_or(|n| n != 5)
            {
                return Ok(JblCollectionKind::Q910PassiveFallback);
            }
            if mi.is_some_and(|n| n != 5) {
                return Err("interface");
            }
            if d.feature_len >= 2 {
                return Ok(JblCollectionKind::HidV1Feature);
            }
            if d.pid == JBL_Q910_PID
                && d.usage_page == 0xFF13
                && d.usage == 0x0001
                && d.input_len >= 2
            {
                return Ok(JblCollectionKind::Q910PassiveFallback);
            }
            Err("report_length")
        }
        JblAudioProtocol::HidV1Quantum350 => {
            if mi.is_some_and(|n| n != 3) {
                return Err("interface");
            }
            if d.usage_page != 0x0001 || d.usage != 0x0000 {
                return Err("usage_page_or_usage");
            }
            if d.feature_len < 2 {
                return Err("report_length");
            }
            Ok(JblCollectionKind::HidV1Feature)
        }
        JblAudioProtocol::HidV1Quantum360 => {
            if mi.is_some_and(|n| n != 5) {
                return Err("interface");
            }
            if d.usage_page != 0x0001 || !matches!(d.usage, 0x0000 | 0x0001) {
                return Err("usage_page_or_usage");
            }
            if d.feature_len < 2 {
                return Err("report_length");
            }
            Ok(JblCollectionKind::HidV1Feature)
        }
        JblAudioProtocol::HidV3 => {
            if d.usage_page != 0xFF12 {
                return Err("usage_page_or_usage");
            }
            if d.feature_len < 11 || d.input_len < 16 {
                return Err("report_length");
            }
            Ok(JblCollectionKind::HidV3)
        }
        JblAudioProtocol::AkgN9Hybrid => {
            if mi.is_some_and(|n| n != 3) {
                return Err("interface");
            }
            if d.usage_page != 0xFF13 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if usize::from(d.input_len) != AKG_REPORT_LEN
                || usize::from(d.output_len) != AKG_REPORT_LEN
            {
                return Err("report_length");
            }
            Ok(JblCollectionKind::AkgN9Hybrid)
        }
    }
}

pub fn jbl_audio_diagnostic_label(kind: JblCollectionKind) -> &'static str {
    match kind {
        JblCollectionKind::HidV1Feature => "jbl_hidv1_feature",
        JblCollectionKind::Q910PassiveFallback => "jbl_q910_passive",
        JblCollectionKind::HidV3 => "jbl_hidv3_ff12",
        JblCollectionKind::AkgN9Hybrid => "akg_n9_race62",
    }
}

// ---------------------------------------------------------------------------
// 1. JBL HIDV1 / Quantum 800 pure parsers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JblHidV1Link {
    Connected,
    Offline,
}

/// Validates mandatory Report ID `0x68` echo and decodes connection state (`0x00` = offline,
/// `0x01` = connected).
pub fn parse_jbl_hidv1_link(raw: &[u8]) -> Option<JblHidV1Link> {
    if raw.len() < 2 || raw[0] != 0x68 {
        return None;
    }
    match raw[1] {
        0x00 => Some(JblHidV1Link::Offline),
        0x01 => Some(JblHidV1Link::Connected),
        _ => None,
    }
}

/// Validates mandatory Report ID `0x49` echo and decodes battery percentage (`0..=100`).
pub fn parse_jbl_hidv1_battery(raw: &[u8]) -> Option<u8> {
    if raw.len() < 2 || raw[0] != 0x49 || raw[1] > 100 {
        return None;
    }
    Some(raw[1])
}

/// Decodes optional JBL Quantum 910 (`2088`) passive `0xFF13:0x0001` Report `0x08` push.
pub fn parse_jbl_q910_passive_report(raw: &[u8]) -> Option<u8> {
    if raw.len() < 2 || raw[0] != 0x08 || raw[1] > 100 {
        return None;
    }
    Some(raw[1])
}

// ---------------------------------------------------------------------------
// 2. JBL HIDV3 pure request builder & reply parser
// ---------------------------------------------------------------------------

pub fn build_jbl_hidv3_feature_request(feature_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; feature_len.max(JBL_HIDV3_REQ.len())];
    frame[..JBL_HIDV3_REQ.len()].copy_from_slice(&JBL_HIDV3_REQ);
    frame
}

/// Validates and decodes a JBL HIDV3 Interrupt Input Report `0x86` (`r.len() >= 16`).
/// Returns `(percent, charging)`.
pub fn parse_jbl_hidv3_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 16 {
        return None;
    }
    if raw[..6] != [0x86, 0x00, 0xDD, 0x01, 0x00, 0x01] {
        return None;
    }
    if (raw[10] & 0x80) != 0 {
        return None;
    }
    if raw[11..13] != [0x0D, 0x00] || raw[13..15] == [0x00, 0x00] {
        return None;
    }
    let pct = raw[15] & 0x7F;
    if pct > 100 {
        return None;
    }
    let charging = (raw[15] & 0x80) != 0;
    Some((pct, charging))
}

// ---------------------------------------------------------------------------
// 3. AKG N9 Hybrid (`0ECB:20D9`) pure request builder & reply parser
// ---------------------------------------------------------------------------

pub fn build_akg_n9_request() -> [u8; AKG_REPORT_LEN] {
    let mut frame = [0u8; AKG_REPORT_LEN];
    frame[..AKG_REQ_PREFIX.len()].copy_from_slice(&AKG_REQ_PREFIX);
    frame
}

/// Scans `r[3 .. min(r.len(), 3 + r[1])]` of an AKG N9 Hybrid `GetInputReport(0x07, 62)`
/// frame for `05 5D 05 00 D6 0C 00`, returning the newest (last) valid `<= 100` percentage.
pub fn parse_akg_n9_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() < 4 || raw[0] != 0x07 {
        return None;
    }
    let end = raw.len().min(3 + usize::from(raw[1]));
    if end < 12 {
        return None;
    }
    let mut latest = None;
    let mut i = 3usize;
    while i + 9 <= end {
        if raw[i..i + 7] == AKG_REPLY_MARKER && raw[i + 8] <= 100 {
            latest = Some(raw[i + 8]);
        }
        i += 1;
    }
    latest
}

// ---------------------------------------------------------------------------
// Runtime probing
// ---------------------------------------------------------------------------

fn display_name(d: &HidDevice, fallback: &str) -> String {
    let trimmed = d.product.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn logical_id(d: &HidDevice, profile: JblAudioProfile) -> String {
    if profile.protocol == JblAudioProtocol::HidV3 {
        let serial = d.serial.trim();
        if !serial.is_empty() {
            return build_device_id("jbl", JBL_VID, profile.logical_pid, serial, "");
        }
        return format!("jbl:{JBL_VID:04X}:{:04X}:paired", profile.logical_pid);
    }
    d.id("jbl")
}

fn drain_input_reports(session: &HidSession, buf_len: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..8 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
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

enum JblHidV1Probe {
    Battery(u8),
    Offline,
    NoResponse,
}

fn probe_jbl_hidv1_feature(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> JblHidV1Probe {
    let Some(session) = HidSession::open(&d.path, true) else {
        return JblHidV1Probe::NoResponse;
    };
    let feat_len = usize::from(d.feature_len).max(2);
    let mut buf = vec![0u8; feat_len];
    for _attempt in 0..2u8 {
        if budget.expired(cancel) {
            return JblHidV1Probe::NoResponse;
        }
        buf.fill(0);
        buf[0] = 0x68;
        if !session.get_feature(&mut buf) {
            continue;
        }
        match parse_jbl_hidv1_link(&buf) {
            Some(JblHidV1Link::Offline) => return JblHidV1Probe::Offline,
            Some(JblHidV1Link::Connected) => {
                buf.fill(0);
                buf[0] = 0x49;
                if session.get_feature(&mut buf)
                    && let Some(pct) = parse_jbl_hidv1_battery(&buf)
                {
                    return JblHidV1Probe::Battery(pct);
                }
            }
            None => {}
        }
    }
    JblHidV1Probe::NoResponse
}

fn probe_jbl_q910_passive(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 40 {
        return None;
    }
    let session = HidSession::open_read_only(&d.path)?;
    let in_len = usize::from(d.input_len).max(2);
    let mut buf = vec![0u8; in_len];
    let wait_ms = budget.remaining_ms().min(80);
    for _ in 0..4u8 {
        if budget.expired(cancel) {
            break;
        }
        let Some(n) = session.read_report(&mut buf, wait_ms) else {
            break;
        };
        if let Some(pct) = parse_jbl_q910_passive_report(&buf[..n]) {
            return Some(pct);
        }
    }
    None
}

fn probe_jbl_hidv3(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<(u8, bool)> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    let in_len = usize::from(d.input_len).max(16);
    drain_input_reports(&session, in_len);
    let req = build_jbl_hidv3_feature_request(usize::from(d.feature_len));
    if !session.set_feature(&req) {
        return None;
    }
    let wait_ms = budget.remaining_ms().min(500);
    if wait_ms < 40 {
        return None;
    }
    let mut resp = vec![0u8; in_len];
    let bytes = read_until_valid(
        &mut resp,
        wait_ms,
        24,
        |buf, rem| session.read_report(buf, rem),
        |pkt| parse_jbl_hidv3_reply(pkt).is_some(),
        cancel,
    )?;
    parse_jbl_hidv3_reply(&resp[..bytes])
}

fn probe_akg_n9_hybrid(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    let req = build_akg_n9_request();
    let write_ms = budget.remaining_ms().min(120);
    if !session.write_report(&req, write_ms) && !session.set_output_report(&req) {
        return None;
    }
    let deadline =
        Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(600)));
    let mut resp = [0u8; AKG_REPORT_LEN];
    while Instant::now() < deadline && !budget.expired(cancel) {
        if !sleep_cancellable(15, cancel, budget) {
            break;
        }
        resp.fill(0);
        resp[0] = 0x07;
        if session.get_input_report(&mut resp)
            && let Some(pct) = parse_akg_n9_reply(&resp)
        {
            return Some(pct);
        }
    }
    None
}

/// Determines whether a JBL Quantum 810 (`0ECB:2069`) should infer `charging = true` from
/// the companion USB PID `0ECB:206A` (strictly without ever opening `206A`).
pub fn jbl_q810_inferred_charging(devices: &[HidDevice]) -> bool {
    let mut q810_ids = HashSet::new();
    let mut has_206a = false;
    for d in devices {
        if d.vid != JBL_VID {
            continue;
        }
        if d.pid == JBL_Q810_PID {
            q810_ids.insert(d.id("jbl"));
        } else if d.pid == JBL_Q810_CHARGER_USB_PID {
            has_206a = true;
        }
    }
    has_206a && q810_ids.len() == 1
}

/// Probes connected JBL & AKG (`VID 0x0ECB`) headsets. Zero I/O when no listed PID is
/// connected. Read-only HIDV1/Q800/Q910-passive paths remain active in `listen_only`; active
/// HIDV3 and AKG N9 Hybrid queries run only when `!policy.listen_only`.
pub fn probe_jbl_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if budget.expired(cancel) || policy.is_vid_disabled(JBL_VID, "JBL") {
        return;
    }
    let has_any = devices
        .iter()
        .any(|d| jbl_audio_profile(d.vid, d.pid).is_some());
    if !has_any {
        return;
    }

    let q810_charging = jbl_q810_inferred_charging(devices);
    let mut resolved_v1: HashSet<String> = HashSet::new();
    let mut q910_fallbacks: Vec<(&HidDevice, JblAudioProfile)> = Vec::new();
    let mut hidv3_candidates: Vec<(&HidDevice, JblAudioProfile)> = Vec::new();
    let mut akg_seen: HashSet<String> = HashSet::new();

    for d in devices {
        if budget.expired(cancel) {
            break;
        }
        let Some(profile) = jbl_audio_profile(d.vid, d.pid) else {
            continue;
        };
        let Ok(kind) = jbl_audio_collection_match(d) else {
            continue;
        };
        match kind {
            JblCollectionKind::HidV1Feature => {
                let id = logical_id(d, profile);
                if resolved_v1.contains(&id) {
                    continue;
                }
                match probe_jbl_hidv1_feature(d, budget, cancel) {
                    JblHidV1Probe::Battery(pct) => {
                        resolved_v1.insert(id.clone());
                        let charging = profile.pid == JBL_Q810_PID && q810_charging;
                        emit(reading_with_meta(
                            id,
                            display_name(d, profile.default_name),
                            percent_01(i32::from(pct)),
                            true,
                            charging,
                            BatterySource::StandardHid,
                            WirelessDeviceKind::Headphones,
                            None,
                        ));
                    }
                    JblHidV1Probe::Offline => {
                        resolved_v1.insert(id);
                    }
                    JblHidV1Probe::NoResponse => {}
                }
            }
            JblCollectionKind::Q910PassiveFallback => {
                q910_fallbacks.push((d, profile));
            }
            JblCollectionKind::HidV3 => {
                if !policy.listen_only {
                    hidv3_candidates.push((d, profile));
                }
            }
            JblCollectionKind::AkgN9Hybrid => {
                if policy.listen_only || policy.has_disabled_token("akg") {
                    continue;
                }
                let id = logical_id(d, profile);
                if akg_seen.contains(&id) {
                    continue;
                }
                if let Some(pct) = probe_akg_n9_hybrid(d, budget, cancel) {
                    akg_seen.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        display_name(d, profile.default_name),
                        percent_01(i32::from(pct)),
                        true,
                        false,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
        }
    }

    // Optional Q910 passive fallback only if GetFeature did not answer for that device.
    for (d, profile) in q910_fallbacks {
        if budget.expired(cancel) {
            break;
        }
        let id = logical_id(d, profile);
        if resolved_v1.contains(&id) {
            continue;
        }
        if let Some(pct) = probe_jbl_q910_passive(d, budget, cancel) {
            resolved_v1.insert(id.clone());
            emit(reading_with_meta(
                id,
                display_name(d, profile.default_name),
                percent_01(i32::from(pct)),
                true,
                false,
                BatterySource::StandardHid,
                WirelessDeviceKind::Headphones,
                None,
            ));
        }
    }

    // HIDV3: deduplicate each (receiver, cable) pair onto one logical key; charging wins.
    // Poll cables first so a live charging reading stops redundant receiver probing.
    hidv3_candidates.sort_by_key(|(_, p)| match p.link {
        JblLinkRole::Cable => 0u8,
        JblLinkRole::Receiver => 1u8,
        JblLinkRole::Standalone => 2u8,
    });
    let mut hidv3_results: HashMap<String, (String, u8, bool)> = HashMap::new();
    for (d, profile) in hidv3_candidates {
        if budget.expired(cancel) {
            break;
        }
        let id = logical_id(d, profile);
        if hidv3_results.get(&id).is_some_and(|(_, _, chg)| *chg) {
            continue;
        }
        if let Some((pct, charging)) = probe_jbl_hidv3(d, budget, cancel) {
            let replace = hidv3_results
                .get(&id)
                .is_none_or(|(_, _, prev_chg)| charging && !*prev_chg);
            if replace {
                hidv3_results.insert(id, (display_name(d, profile.default_name), pct, charging));
            }
        }
    }
    for (id, (name, pct, charging)) in hidv3_results {
        emit(reading_with_meta(
            id,
            name,
            percent_01(i32::from(pct)),
            true,
            charging,
            BatterySource::StandardHid,
            WirelessDeviceKind::Headphones,
            None,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hid(
        pid: u16,
        page: u16,
        usage: u16,
        in_len: u16,
        out_len: u16,
        feat_len: u16,
        path: &str,
    ) -> HidDevice {
        HidDevice {
            path: path.to_owned(),
            vid: JBL_VID,
            pid,
            usage_page: page,
            usage,
            input_len: in_len,
            output_len: out_len,
            feature_len: feat_len,
            product: String::new(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn jbl_and_akg_collection_gates() {
        // Quantum 800 (203E): iface 5, FF00:0001, exact Feature 64
        assert_eq!(
            jbl_audio_collection_match(&hid(
                0x203E,
                0xFF00,
                0x0001,
                0,
                0,
                64,
                r"\\?\HID#VID_0ECB&PID_203E&MI_05#1"
            )),
            Ok(JblCollectionKind::HidV1Feature)
        );
        assert_eq!(
            jbl_audio_collection_match(&hid(
                0x203E,
                0xFF00,
                0x0001,
                0,
                0,
                63,
                r"\\?\HID#VID_0ECB&PID_203E&MI_05#1"
            )),
            Err("report_length")
        );

        // Quantum 350 (206B): iface 3, 0001:0000, Feature >= 2
        assert_eq!(
            jbl_audio_collection_match(&hid(
                0x206B,
                0x0001,
                0x0000,
                0,
                0,
                2,
                r"\\?\HID#VID_0ECB&PID_206B&MI_03#1"
            )),
            Ok(JblCollectionKind::HidV1Feature)
        );
        assert_eq!(
            jbl_audio_collection_match(&hid(
                0x206B,
                0x0001,
                0x0001,
                0,
                0,
                2,
                r"\\?\HID#VID_0ECB&PID_206B&MI_03#1"
            )),
            Err("usage_page_or_usage")
        );

        // Quantum 360 (2115): iface 5, 0001:0000 or 0001:0001, Feature >= 2
        for usage in [0x0000u16, 0x0001] {
            assert_eq!(
                jbl_audio_collection_match(&hid(
                    0x2115,
                    0x0001,
                    usage,
                    0,
                    0,
                    2,
                    r"\\?\HID#VID_0ECB&PID_2115&MI_05#1"
                )),
                Ok(JblCollectionKind::HidV1Feature)
            );
        }

        // Quantum 910 (2088): iface 5 Feature >= 2, plus optional passive FF13:0001
        assert_eq!(
            jbl_audio_collection_match(&hid(
                JBL_Q910_PID,
                0xFF13,
                0x0001,
                8,
                0,
                0,
                r"\\?\HID#VID_0ECB&PID_2088&MI_03#1"
            )),
            Ok(JblCollectionKind::Q910PassiveFallback)
        );

        // 0ECB:206A charger companion PID is never opened as a probe target
        assert_eq!(
            jbl_audio_collection_match(&hid(
                JBL_Q810_CHARGER_USB_PID,
                0xFF00,
                0x0001,
                64,
                64,
                64,
                r"\\?\HID#VID_0ECB&PID_206A&MI_05#1"
            )),
            Err("pid")
        );

        // Q810 (2069) charging inference requires single 2069 + 206A present
        let mut q1 = hid(JBL_Q810_PID, 0xFF00, 0x0001, 0, 0, 2, "p1");
        q1.container = "C1".into();
        let mut q2 = hid(JBL_Q810_PID, 0xFF00, 0x0001, 0, 0, 2, "p2");
        q2.container = "C2".into();
        let chg = hid(JBL_Q810_CHARGER_USB_PID, 0xFF00, 0x0001, 0, 0, 2, "p3");
        assert!(jbl_q810_inferred_charging(&[q1.clone(), chg.clone()]));
        assert!(!jbl_q810_inferred_charging(&[q1.clone()]));
        assert!(!jbl_q810_inferred_charging(&[q1, q2, chg]));

        // HIDV3: usage page 0xFF12 (NOT 0xFF13!), Feature >= 11, Input >= 16
        assert_eq!(
            jbl_audio_collection_match(&hid(0x2125, 0xFF12, 0x0001, 16, 0, 11, "p")),
            Ok(JblCollectionKind::HidV3)
        );
        assert_eq!(
            jbl_audio_collection_match(&hid(0x2125, 0xFF13, 0x0001, 64, 64, 64, "p")),
            Err("usage_page_or_usage")
        );

        // AKG N9 Hybrid (20D9): iface 3, FF13:0001, exact 62/62
        assert_eq!(
            jbl_audio_collection_match(&hid(
                AKG_N9_HYBRID_PID,
                0xFF13,
                0x0001,
                62,
                62,
                0,
                r"\\?\HID#VID_0ECB&PID_20D9&MI_03#1"
            )),
            Ok(JblCollectionKind::AkgN9Hybrid)
        );
        assert_eq!(
            jbl_audio_collection_match(&hid(
                AKG_N9_HYBRID_PID,
                0xFF13,
                0x0001,
                64,
                64,
                0,
                r"\\?\HID#VID_0ECB&PID_20D9&MI_03#1"
            )),
            Err("report_length")
        );
    }

    #[test]
    fn jbl_and_akg_protocol_vectors() {
        // Vector 1: JBL HIDV1 / Quantum 800
        assert_eq!(
            parse_jbl_hidv1_link(&[0x68, 0x01]),
            Some(JblHidV1Link::Connected)
        );
        assert_eq!(
            parse_jbl_hidv1_link(&[0x68, 0x00]),
            Some(JblHidV1Link::Offline)
        );
        // Wrong echoed report ID rejected (mandatory ID echo check)
        assert_eq!(parse_jbl_hidv1_link(&[0x49, 0x01]), None);
        assert_eq!(parse_jbl_hidv1_link(&[0x68, 0x02]), None);
        assert_eq!(parse_jbl_hidv1_battery(&[0x49, 0x52]), Some(82));
        assert_eq!(parse_jbl_hidv1_battery(&[0x49, 0x00]), Some(0));
        assert_eq!(parse_jbl_hidv1_battery(&[0x49, 0x64]), Some(100));
        assert_eq!(parse_jbl_hidv1_battery(&[0x49, 0x65]), None);
        assert_eq!(parse_jbl_hidv1_battery(&[0x68, 0x52]), None);
        // Q910 passive fallback
        assert_eq!(parse_jbl_q910_passive_report(&[0x08, 75]), Some(75));
        assert_eq!(parse_jbl_q910_passive_report(&[0x09, 75]), None);

        // Vector 2: JBL HIDV3
        let req = build_jbl_hidv3_feature_request(64);
        assert_eq!(req.len(), 64);
        assert_eq!(
            &req[..11],
            &[
                0x88, 0x00, 0xDD, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00, 0x0D, 0x00
            ]
        );
        let rep_chg = [
            0x86, 0x00, 0xDD, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0D, 0x00, 0x01,
            0x00, 0xC4,
        ];
        assert_eq!(parse_jbl_hidv3_reply(&rep_chg), Some((68, true)));
        let mut rep_dis = rep_chg;
        rep_dis[15] = 0x2C;
        assert_eq!(parse_jbl_hidv3_reply(&rep_dis), Some((44, false)));
        // Error flag (bit 7 of byte 10), zero length bytes 13..15, and >100% rejected
        let mut err_flag = rep_chg;
        err_flag[10] = 0x80;
        assert_eq!(parse_jbl_hidv3_reply(&err_flag), None);
        let mut zero_len = rep_chg;
        zero_len[13] = 0x00;
        zero_len[14] = 0x00;
        assert_eq!(parse_jbl_hidv3_reply(&zero_len), None);
        let mut over = rep_chg;
        over[15] = 0x65;
        assert_eq!(parse_jbl_hidv3_reply(&over), None);

        // Vector 3: AKG N9 Hybrid (20D9)
        let akg_req = build_akg_n9_request();
        assert_eq!(akg_req.len(), 62);
        assert_eq!(
            &akg_req[..10],
            &[0x06, 0x07, 0x80, 0x05, 0x5A, 0x03, 0x00, 0xD6, 0x0C, 0x00]
        );
        assert!(akg_req[10..].iter().all(|&b| b == 0));

        let mut single = [0u8; 62];
        single[..12].copy_from_slice(&[
            0x07, 0x09, 0x80, 0x05, 0x5D, 0x05, 0x00, 0xD6, 0x0C, 0x00, 0x00, 0x5A,
        ]);
        assert_eq!(parse_akg_n9_reply(&single), Some(90));

        // Two-frame buffer: newest (75%) wins over older (70%)
        let mut two = [0u8; 62];
        two[..21].copy_from_slice(&[
            0x07, 0x12, 0x80, 0x05, 0x5D, 0x05, 0x00, 0xD6, 0x0C, 0x00, 0x00, 0x46, 0x05, 0x5D,
            0x05, 0x00, 0xD6, 0x0C, 0x00, 0x00, 0x4B,
        ]);
        assert_eq!(parse_akg_n9_reply(&two), Some(75));

        // Stale bytes outside r[3 .. 3 + r[1]] are ignored
        let mut stale_tail = [0u8; 62];
        stale_tail[..3].copy_from_slice(&[0x07, 0x00, 0x80]);
        stale_tail[3..12].copy_from_slice(&[0x05, 0x5D, 0x05, 0x00, 0xD6, 0x0C, 0x00, 0x00, 0x5A]);
        assert_eq!(parse_akg_n9_reply(&stale_tail), None);
    }
}
