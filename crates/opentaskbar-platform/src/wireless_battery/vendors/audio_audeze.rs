#![allow(clippy::undocumented_unsafe_blocks)]
//! Audeze Maxwell & Maxwell 2 (`VID 0x3329`) wireless headset battery reader.
//!
//! Covers 8 explicitly listed PIDs:
//! - Maxwell PlayStation: `3329:4B1A` (USB cable, polled first) / `3329:4B19` (2.4 GHz dongle)
//! - Maxwell Xbox: `3329:4B1E` (USB cable, polled first) / `3329:4B18` (2.4 GHz dongle)
//! - Maxwell 2: `3329:4B29` (PlayStation dongle), `3329:4B28` (Xbox dongle),
//!   `3329:4BA8` / `3329:4BA9` (dongle revisions with the same collection)
//!
//! Sends only the single read-only Airoha RACE battery GET (`0xD6 0x0C 0x00`) on
//! `0xFF13:0x0001` via 62-byte Output Report `0x06` + control `HidD_GetInputReport(0x07, 62)`.
//! Enforces the unlinked `"Dongle"` product-string guard, 90 s power-on `0%` suppression,
//! and 2-poll empty-frame stuck-dongle detection.

use crate::wireless_battery::vendors::*;

pub const AUDEZE_VID: u16 = 0x3329;

const AUDEZE_USAGE_PAGE: u16 = 0xFF13;
const AUDEZE_USAGE: u16 = 0x0001;
const AUDEZE_REPORT_LEN: usize = 62;
const AUDEZE_POWERON_ZERO_GUARD: Duration = Duration::from_secs(90);
const AUDEZE_REQ_PREFIX: [u8; 10] = [0x06, 0x07, 0x80, 0x05, 0x5A, 0x03, 0x00, 0xD6, 0x0C, 0x00];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudezeLinkKind {
    Cable,
    Dongle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudezeAudioProfile {
    pub pid: u16,
    pub logical_pid: u16,
    pub link: AudezeLinkKind,
    pub default_name: &'static str,
}

const fn audeze_profile(
    pid: u16,
    logical_pid: u16,
    link: AudezeLinkKind,
    default_name: &'static str,
) -> AudezeAudioProfile {
    AudezeAudioProfile {
        pid,
        logical_pid,
        link,
        default_name,
    }
}

const AUDEZE_AUDIO_PROFILES: &[AudezeAudioProfile] = &[
    audeze_profile(
        0x4B1A,
        0x4B19,
        AudezeLinkKind::Cable,
        "Audeze Maxwell PlayStation",
    ),
    audeze_profile(
        0x4B19,
        0x4B19,
        AudezeLinkKind::Dongle,
        "Audeze Maxwell PlayStation",
    ),
    audeze_profile(0x4B1E, 0x4B18, AudezeLinkKind::Cable, "Audeze Maxwell Xbox"),
    audeze_profile(
        0x4B18,
        0x4B18,
        AudezeLinkKind::Dongle,
        "Audeze Maxwell Xbox",
    ),
    audeze_profile(
        0x4B29,
        0x4B29,
        AudezeLinkKind::Dongle,
        "Audeze Maxwell 2 PlayStation",
    ),
    audeze_profile(
        0x4B28,
        0x4B28,
        AudezeLinkKind::Dongle,
        "Audeze Maxwell 2 Xbox",
    ),
    audeze_profile(0x4BA8, 0x4BA8, AudezeLinkKind::Dongle, "Audeze Maxwell 2"),
    audeze_profile(0x4BA9, 0x4BA9, AudezeLinkKind::Dongle, "Audeze Maxwell 2"),
];

pub fn audeze_audio_profile(vid: u16, pid: u16) -> Option<AudezeAudioProfile> {
    if vid != AUDEZE_VID {
        return None;
    }
    AUDEZE_AUDIO_PROFILES.iter().copied().find(|p| p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn audeze_audio_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    if audeze_audio_profile(d.vid, d.pid).is_none() {
        return Err("pid");
    }
    if d.usage_page != AUDEZE_USAGE_PAGE || d.usage != AUDEZE_USAGE {
        return Err("usage_page_or_usage");
    }
    if d.input_len < 16 || d.output_len < 16 {
        return Err("report_length");
    }
    Ok("audeze_race_ff13")
}

/// Mandatory unlinked dongle guard: when no headset is linked, Audeze dongles report
/// `"... Dongle"` as their HID product string and return a stale cached battery value.
pub fn audeze_dongle_is_unlinked(product: &str) -> bool {
    product.to_ascii_lowercase().contains("dongle")
}

/// Builds the single read-only 62-byte Airoha RACE battery GET Output Report `0x06`.
pub fn build_audeze_battery_request() -> [u8; AUDEZE_REPORT_LEN] {
    let mut frame = [0u8; AUDEZE_REPORT_LEN];
    frame[..AUDEZE_REQ_PREFIX.len()].copy_from_slice(&AUDEZE_REQ_PREFIX);
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AirohaRaceBatteryEvent {
    Level(u8),
    Refused(u8),
}

/// Reassembles fragmented Airoha RACE messages (`0x05 <type> <len_le16> <body>`) arriving in
/// 62-byte HID Input Report `0x07` chunks (`r[3..3 + r[1]]`), discarding trailing stale bytes.
#[derive(Default)]
pub(crate) struct AirohaRaceStream {
    buf: Vec<u8>,
}

impl AirohaRaceStream {
    pub(crate) fn push_input_report(&mut self, raw: &[u8]) -> bool {
        if raw.len() < 3 || raw[0] != 0x07 {
            return false;
        }
        let frag_len = usize::from(raw[1]);
        if frag_len == 0 || frag_len > 59 || 3 + frag_len > raw.len() {
            return false;
        }
        self.buf.extend_from_slice(&raw[3..3 + frag_len]);
        true
    }

    pub(crate) fn drain_battery_event(&mut self) -> Option<AirohaRaceBatteryEvent> {
        loop {
            while let Some(&first) = self.buf.first() {
                if first == 0x05 {
                    break;
                }
                self.buf.remove(0);
            }
            if self.buf.len() < 4 {
                return None;
            }
            let body_len = usize::from(u16::from_le_bytes([self.buf[2], self.buf[3]]));
            let total_size = 4 + body_len;
            if total_size > 1024 {
                self.buf.remove(0);
                continue;
            }
            if self.buf.len() < total_size {
                return None;
            }
            let msg: Vec<u8> = self.buf.drain(..total_size).collect();
            if msg.len() < 6 || msg[4] != 0xD6 || msg[5] != 0x0C {
                continue;
            }
            match msg[1] {
                0x5B if msg.len() >= 7 && msg[6] != 0x00 => {
                    return Some(AirohaRaceBatteryEvent::Refused(msg[6]));
                }
                0x5D if msg.len() >= 9 => {
                    return Some(AirohaRaceBatteryEvent::Level(msg[8].min(100)));
                }
                _ => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Power-on 0% glitch suppression & stuck-dongle tracking
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct AudezeDeviceState {
    online_since: Option<Instant>,
    last_level: Option<u8>,
    consecutive_empty_polls: u8,
}

impl AudezeDeviceState {
    fn on_battery(&mut self, level: u8, now: Instant) -> Option<u8> {
        self.consecutive_empty_polls = 0;
        let online_since = *self.online_since.get_or_insert(now);
        if level == 0 && now.saturating_duration_since(online_since) < AUDEZE_POWERON_ZERO_GUARD {
            return self.last_level;
        }
        self.last_level = Some(level);
        Some(level)
    }

    fn on_offline(&mut self) {
        self.online_since = None;
        self.consecutive_empty_polls = 0;
    }

    fn on_all_empty_poll(&mut self) -> bool {
        self.consecutive_empty_polls = self.consecutive_empty_polls.saturating_add(1);
        if self.consecutive_empty_polls >= 2 {
            self.online_since = None;
            return true;
        }
        false
    }
}

static AUDEZE_STATES: OnceLock<Mutex<HashMap<String, AudezeDeviceState>>> = OnceLock::new();

pub fn clear_audeze_audio_state() {
    if let Some(lock) = AUDEZE_STATES.get() {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

fn logical_id(d: &HidDevice, profile: AudezeAudioProfile) -> String {
    let serial = d.serial.trim();
    if !serial.is_empty() {
        return build_device_id("audeze", AUDEZE_VID, profile.logical_pid, serial, "");
    }
    format!("audeze:{AUDEZE_VID:04X}:{:04X}:paired", profile.logical_pid)
}

fn display_name(d: &HidDevice, profile: AudezeAudioProfile) -> String {
    let trimmed = d.product.trim();
    if trimmed.is_empty() || audeze_dongle_is_unlinked(trimmed) {
        profile.default_name.to_owned()
    } else {
        trimmed.to_owned()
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
            .min(20) as u32;
        if step > 0 {
            unsafe { Sleep(step) };
        }
    }
    !budget.expired(cancel)
}

enum AudezeQueryOutcome {
    Level(u8),
    Refused,
    AllEmpty,
    Timeout,
}

fn query_audeze_collection(
    d: &HidDevice,
    budget: &Budget,
    cancel: &AtomicBool,
) -> AudezeQueryOutcome {
    if budget.expired(cancel) || budget.remaining_ms() < 80 {
        return AudezeQueryOutcome::Timeout;
    }
    let Some(session) = HidSession::open(&d.path, false) else {
        return AudezeQueryOutcome::Timeout;
    };
    let req = build_audeze_battery_request();
    let mut resp = [0u8; AUDEZE_REPORT_LEN];
    let mut saw_any_non_empty = false;
    let mut saw_any_report = false;

    for _attempt in 0..3u8 {
        if budget.expired(cancel) || budget.remaining_ms() < 70 {
            break;
        }
        let write_ms = budget.remaining_ms().min(100);
        if !session.write_report(&req, write_ms) && !session.set_output_report(&req) {
            continue;
        }
        let mut stream = AirohaRaceStream::default();
        let attempt_deadline =
            Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(300)));
        while Instant::now() < attempt_deadline && !budget.expired(cancel) {
            if !sleep_cancellable(50, cancel, budget) {
                break;
            }
            resp.fill(0);
            resp[0] = 0x07;
            if !session.get_input_report(&mut resp) {
                continue;
            }
            saw_any_report = true;
            if stream.push_input_report(&resp) {
                saw_any_non_empty = true;
                match stream.drain_battery_event() {
                    Some(AirohaRaceBatteryEvent::Level(lvl)) => {
                        return AudezeQueryOutcome::Level(lvl);
                    }
                    Some(AirohaRaceBatteryEvent::Refused(_)) => {
                        return AudezeQueryOutcome::Refused;
                    }
                    None => {}
                }
            }
        }
    }
    if saw_any_report && !saw_any_non_empty {
        AudezeQueryOutcome::AllEmpty
    } else {
        AudezeQueryOutcome::Timeout
    }
}

/// Probes connected Audeze Maxwell & Maxwell 2 headsets. Zero I/O when absent, when
/// `policy.listen_only` is set, when `"audeze"` is disabled, or when a dongle's product
/// string indicates no linked headset (`"... Dongle"`).
pub fn probe_audeze_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if policy.listen_only || budget.expired(cancel) || policy.is_vid_disabled(AUDEZE_VID, "Audeze")
    {
        return;
    }

    let mut candidates: Vec<(&HidDevice, AudezeAudioProfile)> = devices
        .iter()
        .filter_map(|d| {
            let profile = audeze_audio_profile(d.vid, d.pid)?;
            audeze_audio_collection_match(d).ok()?;
            Some((d, profile))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }

    // Poll USB cable PIDs before paired dongles so a live cable wins and skips the dongle.
    candidates.sort_by_key(|(_, p)| match p.link {
        AudezeLinkKind::Cable => 0u8,
        AudezeLinkKind::Dongle => 1u8,
    });

    let mut resolved: HashSet<String> = HashSet::new();
    for (d, profile) in candidates {
        if budget.expired(cancel) {
            break;
        }
        let id = logical_id(d, profile);
        if resolved.contains(&id) {
            continue;
        }
        if profile.link == AudezeLinkKind::Dongle && audeze_dongle_is_unlinked(&d.product) {
            let mut map = AUDEZE_STATES
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(st) = map.get_mut(&id) {
                st.on_offline();
            }
            drop(map);
            continue;
        }

        let outcome = query_audeze_collection(d, budget, cancel);
        let now = Instant::now();
        let mut map = AUDEZE_STATES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = map.entry(id.clone()).or_default();
        let emit_level = match outcome {
            AudezeQueryOutcome::Level(lvl) => {
                resolved.insert(id.clone());
                state.on_battery(lvl, now)
            }
            AudezeQueryOutcome::Refused => {
                state.on_offline();
                if profile.link == AudezeLinkKind::Dongle {
                    resolved.insert(id.clone());
                }
                None
            }
            AudezeQueryOutcome::AllEmpty => {
                if profile.link == AudezeLinkKind::Dongle {
                    let _stuck = state.on_all_empty_poll();
                }
                None
            }
            AudezeQueryOutcome::Timeout => None,
        };
        drop(map);

        if let Some(level) = emit_level {
            let charging = profile.link == AudezeLinkKind::Cable;
            emit(reading_with_meta(
                id,
                display_name(d, profile),
                percent_01(i32::from(level)),
                true,
                charging,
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

    fn hid(pid: u16, page: u16, usage: u16, in_len: u16, out_len: u16, product: &str) -> HidDevice {
        HidDevice {
            path: format!(r"\\?\HID#VID_3329&PID_{pid:04X}&MI_03#1"),
            vid: AUDEZE_VID,
            pid,
            usage_page: page,
            usage,
            input_len: in_len,
            output_len: out_len,
            feature_len: 0,
            product: product.to_owned(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn audeze_collections_unlinked_guard_and_zero_suppression() {
        for pid in [
            0x4B1Au16, 0x4B19, 0x4B1E, 0x4B18, 0x4B29, 0x4B28, 0x4BA8, 0x4BA9,
        ] {
            assert_eq!(
                audeze_audio_collection_match(&hid(pid, 0xFF13, 0x0001, 62, 62, "Audeze Maxwell")),
                Ok("audeze_race_ff13")
            );
            assert_eq!(
                audeze_audio_collection_match(&hid(pid, 0xFF00, 0x0001, 62, 62, "Audeze Maxwell")),
                Err("usage_page_or_usage")
            );
            assert_eq!(
                audeze_audio_collection_match(&hid(pid, 0xFF13, 0x0001, 15, 62, "Audeze Maxwell")),
                Err("report_length")
            );
        }

        // Unlinked dongle product-string guard
        assert!(audeze_dongle_is_unlinked("Audeze Maxwell XBOX Dongle"));
        assert!(audeze_dongle_is_unlinked("Audeze Maxwell PS dongle"));
        assert!(!audeze_dongle_is_unlinked("Audeze Maxwell XBOX Headset"));

        // Cable deduplicates onto dongle logical PID
        let cable = hid(0x4B1A, 0xFF13, 0x0001, 62, 62, "Audeze Maxwell");
        let dongle = hid(0x4B19, 0xFF13, 0x0001, 62, 62, "Audeze Maxwell");
        assert_eq!(
            logical_id(&cable, audeze_audio_profile(AUDEZE_VID, 0x4B1A).unwrap()),
            logical_id(&dongle, audeze_audio_profile(AUDEZE_VID, 0x4B19).unwrap())
        );

        // 90 s power-on 0% glitch suppression & 2-poll empty stuck-dongle guard
        let t0 = Instant::now();
        let mut st = AudezeDeviceState::default();
        assert_eq!(st.on_battery(0, t0), None);
        assert_eq!(st.on_battery(78, t0 + Duration::from_secs(5)), Some(78));
        assert_eq!(st.on_battery(0, t0 + Duration::from_secs(30)), Some(78));
        assert_eq!(st.on_battery(0, t0 + Duration::from_secs(91)), Some(0));
        assert!(!st.on_all_empty_poll());
        assert!(st.on_all_empty_poll());
    }

    #[test]
    fn audeze_race_stream_vectors() {
        let req = build_audeze_battery_request();
        assert_eq!(req.len(), 62);
        assert_eq!(
            &req[..10],
            &[0x06, 0x07, 0x80, 0x05, 0x5A, 0x03, 0x00, 0xD6, 0x0C, 0x00]
        );
        assert!(req[10..].iter().all(|&b| b == 0));

        // Vector 1: Single report with 0x5B ACK + 0x5D result (78%) + stale trailing garbage
        let mut rep1 = [0u8; 62];
        rep1[..19].copy_from_slice(&[
            0x07, 0x10, 0x80, 0x05, 0x5B, 0x03, 0x00, 0xD6, 0x0C, 0x00, 0x05, 0x5D, 0x05, 0x00,
            0xD6, 0x0C, 0x00, 0x00, 0x4E,
        ]);
        rep1[40..44].copy_from_slice(&[0xD6, 0x0C, 0x00, 0x63]);
        let mut s1 = AirohaRaceStream::default();
        assert!(s1.push_input_report(&rep1));
        assert_eq!(
            s1.drain_battery_event(),
            Some(AirohaRaceBatteryEvent::Level(78))
        );
        // Trailing bytes beyond 3 + frag_len must NOT produce another event
        assert_eq!(s1.drain_battery_event(), None);

        // Vector 2: Split across two reports with an empty poll in between (42%)
        let mut p1 = [0u8; 62];
        p1[..13].copy_from_slice(&[
            0x07, 0x0A, 0x80, 0x05, 0x5B, 0x03, 0x00, 0xD6, 0x0C, 0x00, 0x05, 0x5D, 0x05,
        ]);
        let mut p2 = [0u8; 62];
        p2[..3].copy_from_slice(&[0x07, 0x00, 0x80]);
        let mut p3 = [0u8; 62];
        p3[..9].copy_from_slice(&[0x07, 0x06, 0x80, 0x00, 0xD6, 0x0C, 0x00, 0x00, 0x2A]);
        let mut s2 = AirohaRaceStream::default();
        assert!(s2.push_input_report(&p1));
        assert_eq!(s2.drain_battery_event(), None);
        assert!(!s2.push_input_report(&p2));
        assert!(s2.push_input_report(&p3));
        assert_eq!(
            s2.drain_battery_event(),
            Some(AirohaRaceBatteryEvent::Level(42))
        );

        // Vector 3: Refused 0x5B ACK (status 0x02 != 0x00)
        let mut ref_rep = [0u8; 62];
        ref_rep[..10]
            .copy_from_slice(&[0x07, 0x07, 0x80, 0x05, 0x5B, 0x03, 0x00, 0xD6, 0x0C, 0x02]);
        let mut s3 = AirohaRaceStream::default();
        assert!(s3.push_input_report(&ref_rep));
        assert_eq!(
            s3.drain_battery_event(),
            Some(AirohaRaceBatteryEvent::Refused(0x02))
        );
    }
}
