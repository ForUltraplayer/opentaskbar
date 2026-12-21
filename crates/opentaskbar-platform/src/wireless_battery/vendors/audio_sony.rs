#![allow(clippy::undocumented_unsafe_blocks)]
//! Sony USB/HID/Serial wireless headset and earbud battery readers (`VID 0x054C` & `0x12BA`).
//!
//! Covers strictly listed read-only PIDs:
//! - PlayStation PULSE 3D (`054C:0D5E`), Gold (`12BA:0035`), Platinum (`12BA:0050`):
//!   passive listen-only persistent handle on interface 3 `0xFF01:0x0020` (Report `0xB0`).
//! - PlayStation Link (`054C:0ECC`, PULSE Elite & PULSE Explore):
//!   read-only `HidD_GetFeature` (`0x82`, `0xA0`, `0xB0`) on interface 3 `0xFF01:0x0020`.
//! - Sony INZONE H5 (`054C:0EBF`), INZONE Buds (`054C:0EC2`), INZONE H9 II (`054C:0FA8`):
//!   64-byte HID Output/Input Report `0x02` on `0xFF04:0x0001`/`0x0002` (interface 5 on `0FA8`).
//! - Sony INZONE H9 / H7 Gen 1 (`054C:0E53`):
//!   USB CDC serial port (`460800 8N1`, optional `115200 8N1` GET-init fallback), skipped when in use.

use crate::wireless_battery::vendors::*;

pub const SONY_PLAYSTATION_VID: u16 = 0x12BA;

pub const SONY_PULSE_3D_PID: u16 = 0x0D5E;
pub const SONY_PS_LINK_PID: u16 = 0x0ECC;
pub const SONY_INZONE_H9_H7_PID: u16 = 0x0E53;
pub const SONY_INZONE_H5_PID: u16 = 0x0EBF;
pub const SONY_INZONE_BUDS_PID: u16 = 0x0EC2;
pub const SONY_INZONE_H9_II_PID: u16 = 0x0FA8;
pub const SONY_GOLD_PID: u16 = 0x0035;
pub const SONY_PLATINUM_PID: u16 = 0x0050;

const SONY_PULSE_RETENTION: Duration = Duration::from_secs(3600);
const SONY_INZONE_HID_LEN: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SonyAudioProtocol {
    Pulse3dPassive,
    PsLinkFeature,
    InzoneHidHeadset,
    InzoneHidBuds,
    InzoneH9IiHid,
    InzoneCdcSerial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SonyAudioProfile {
    pub vid: u16,
    pub pid: u16,
    pub protocol: SonyAudioProtocol,
    pub default_name: &'static str,
}

const SONY_AUDIO_PROFILES: &[SonyAudioProfile] = &[
    SonyAudioProfile {
        vid: SONY_VID,
        pid: SONY_PULSE_3D_PID,
        protocol: SonyAudioProtocol::Pulse3dPassive,
        default_name: "PlayStation PULSE 3D",
    },
    SonyAudioProfile {
        vid: SONY_PLAYSTATION_VID,
        pid: SONY_GOLD_PID,
        protocol: SonyAudioProtocol::Pulse3dPassive,
        default_name: "PlayStation Gold Wireless Headset",
    },
    SonyAudioProfile {
        vid: SONY_PLAYSTATION_VID,
        pid: SONY_PLATINUM_PID,
        protocol: SonyAudioProtocol::Pulse3dPassive,
        default_name: "PlayStation Platinum Wireless Headset",
    },
    SonyAudioProfile {
        vid: SONY_VID,
        pid: SONY_PS_LINK_PID,
        protocol: SonyAudioProtocol::PsLinkFeature,
        default_name: "PlayStation Link",
    },
    SonyAudioProfile {
        vid: SONY_VID,
        pid: SONY_INZONE_H5_PID,
        protocol: SonyAudioProtocol::InzoneHidHeadset,
        default_name: "Sony INZONE H5",
    },
    SonyAudioProfile {
        vid: SONY_VID,
        pid: SONY_INZONE_BUDS_PID,
        protocol: SonyAudioProtocol::InzoneHidBuds,
        default_name: "Sony INZONE Buds",
    },
    SonyAudioProfile {
        vid: SONY_VID,
        pid: SONY_INZONE_H9_II_PID,
        protocol: SonyAudioProtocol::InzoneH9IiHid,
        default_name: "Sony INZONE H9 II",
    },
    SonyAudioProfile {
        vid: SONY_VID,
        pid: SONY_INZONE_H9_H7_PID,
        protocol: SonyAudioProtocol::InzoneCdcSerial,
        default_name: "Sony INZONE H9",
    },
];

pub fn sony_audio_profile(vid: u16, pid: u16) -> Option<SonyAudioProfile> {
    SONY_AUDIO_PROFILES
        .iter()
        .copied()
        .find(|p| p.vid == vid && p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn sony_audio_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    let Some(profile) = sony_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    match profile.protocol {
        SonyAudioProtocol::Pulse3dPassive => {
            if hid_interface_number(&d.path).is_some_and(|mi| mi != 3) {
                return Err("interface");
            }
            if d.usage_page != 0xFF01 || d.usage != 0x0020 {
                return Err("usage_page_or_usage");
            }
            if d.input_len < 8 {
                return Err("report_length");
            }
            Ok("sony_pulse3d_passive")
        }
        SonyAudioProtocol::PsLinkFeature => {
            if hid_interface_number(&d.path).is_some_and(|mi| mi != 3) {
                return Err("interface");
            }
            if d.usage_page != 0xFF01 || d.usage != 0x0020 {
                return Err("usage_page_or_usage");
            }
            if d.feature_len < 64 {
                return Err("report_length");
            }
            Ok("sony_pslink_feature")
        }
        SonyAudioProtocol::InzoneHidHeadset | SonyAudioProtocol::InzoneHidBuds => {
            if d.usage_page != 0xFF04 || !matches!(d.usage, 0x0001 | 0x0002) {
                return Err("usage_page_or_usage");
            }
            if usize::from(d.input_len) != SONY_INZONE_HID_LEN
                || usize::from(d.output_len) != SONY_INZONE_HID_LEN
            {
                return Err("report_length");
            }
            Ok("sony_inzone_hid64")
        }
        SonyAudioProtocol::InzoneH9IiHid => {
            if hid_interface_number(&d.path).is_some_and(|mi| mi != 5) {
                return Err("interface");
            }
            if d.usage_page != 0xFF04 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if usize::from(d.input_len) != SONY_INZONE_HID_LEN
                || usize::from(d.output_len) != SONY_INZONE_HID_LEN
            {
                return Err("report_length");
            }
            Ok("sony_inzone_h9ii_hid64")
        }
        SonyAudioProtocol::InzoneCdcSerial => Err("cdc_serial_transport"),
    }
}

// ---------------------------------------------------------------------------
// 1. PlayStation PULSE 3D / Gold / Platinum (passive Report 0xB0)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SonyPulse3dReport {
    Battery { level: u8, charging: bool },
    ChargingUnknownLevel,
    Disconnected,
}

/// Decodes a passive 8-byte PlayStation PULSE 3D / Gold / Platinum `0xB0` input report.
pub fn parse_sony_pulse3d_report(raw: &[u8]) -> Option<SonyPulse3dReport> {
    if raw.len() < 8 || raw[0] != 0xB0 {
        return None;
    }
    if (raw[4] & 0x08) == 0 {
        return Some(SonyPulse3dReport::Disconnected);
    }
    if raw[3] == 0x80 {
        return Some(SonyPulse3dReport::ChargingUnknownLevel);
    }
    if raw[3] <= 100 {
        return Some(SonyPulse3dReport::Battery {
            level: raw[3],
            charging: false,
        });
    }
    None
}

struct Pulse3dPersistentState {
    path: String,
    session: Option<HidSession>,
    consecutive_errors: u8,
    last_level: Option<u8>,
    last_charging: bool,
    last_connected: bool,
    last_updated: Option<Instant>,
}

impl Pulse3dPersistentState {
    fn new(path: String) -> Self {
        Self {
            path,
            session: None,
            consecutive_errors: 0,
            last_level: None,
            last_charging: false,
            last_connected: false,
            last_updated: None,
        }
    }

    fn apply_report(&mut self, report: SonyPulse3dReport, now: Instant) {
        match report {
            SonyPulse3dReport::Disconnected => {
                self.last_connected = false;
                self.last_charging = false;
                self.last_updated = Some(now);
            }
            SonyPulse3dReport::ChargingUnknownLevel => {
                self.last_connected = true;
                self.last_charging = true;
                self.last_updated = Some(now);
            }
            SonyPulse3dReport::Battery { level, charging } => {
                self.last_level = Some(level);
                self.last_connected = true;
                self.last_charging = charging;
                self.last_updated = Some(now);
            }
        }
    }

    fn active_reading(&self, now: Instant) -> Option<(Option<u8>, bool)> {
        let updated = self.last_updated?;
        if !self.last_connected || now.saturating_duration_since(updated) > SONY_PULSE_RETENTION {
            return None;
        }
        if self.last_level.is_none() && !self.last_charging {
            return None;
        }
        Some((self.last_level, self.last_charging))
    }
}

static PULSE3D_STATES: OnceLock<Mutex<HashMap<String, Pulse3dPersistentState>>> = OnceLock::new();

// ---------------------------------------------------------------------------
// 2. PlayStation Link (054C:0ECC — PULSE Elite & PULSE Explore)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SonyPsLinkDevice {
    PulseElite,
    PulseExplore,
}

fn scale_pslink_nibble(raw: u8) -> u8 {
    ((u16::from(raw.min(15)) * 100 + 7) / 15) as u8
}

/// Checks `GetFeature(0x82)` link status. Returns `Some(raw_level_byte)` when connected,
/// `None` when disconnected (`r[1] == 0x00`) or invalid.
pub fn parse_sony_pslink_link_report(raw: &[u8]) -> Option<u8> {
    if raw.len() < 4 || raw[0] != 0x82 || raw[1] == 0x00 {
        return None;
    }
    Some(raw[3])
}

/// Extracts printable ASCII device name from `GetFeature(0xA0)`.
pub fn parse_sony_pslink_name(raw: &[u8]) -> Option<String> {
    if raw.len() < 2 || raw[0] != 0xA0 {
        return None;
    }
    let end = raw[1..]
        .iter()
        .position(|&b| !(0x20..=0x7E).contains(&b))
        .unwrap_or(raw.len() - 1);
    let name = std::str::from_utf8(&raw[1..=end]).ok()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

pub fn classify_sony_pslink_device(name: &str) -> Option<SonyPsLinkDevice> {
    match name.trim() {
        "PULSE Elite" => Some(SonyPsLinkDevice::PulseElite),
        "PULSE Explore" => Some(SonyPsLinkDevice::PulseExplore),
        _ => None,
    }
}

/// Scales PULSE Elite raw `0..=15` nibble from `GetFeature(0x82)[3]` into `0..=100%`.
pub fn parse_sony_pslink_elite_level(raw_byte: u8) -> Option<u8> {
    (raw_byte <= 15).then(|| scale_pslink_nibble(raw_byte))
}

/// Decodes PULSE Explore `GetFeature(0xB0)[55]` into `(left_pct, right_pct, primary_min_pct)`.
pub fn parse_sony_pslink_explore_levels(raw: &[u8]) -> Option<(u8, u8, u8)> {
    if raw.len() < 56 || raw[0] != 0xB0 {
        return None;
    }
    let packed = raw[55];
    let left = scale_pslink_nibble(packed & 0x0F);
    let right = scale_pslink_nibble(packed >> 4);
    Some((left, right, left.min(right)))
}

// ---------------------------------------------------------------------------
// 3. Sony INZONE HID (0EBF, 0EC2, 0FA8) & USB CDC Serial (0E53)
// ---------------------------------------------------------------------------

fn sum8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
}

/// Builds the bare 12-byte Sony INZONE HCI battery GET (`EID = 0x04`).
/// `tid` must be `>= 2` to distinguish active replies from unsolicited pushes (`0`/`1`).
pub fn build_sony_inzone_hci_request(tid: u16) -> [u8; 12] {
    let safe_tid = tid.max(2);
    let [tid_lo, tid_hi] = safe_tid.to_le_bytes();
    let mut frame = [
        0x01, 0x00, 0xFC, 0x08, 0x96, 0xC3, 0x41, 0x04, 0x01, tid_lo, tid_hi, 0x00,
    ];
    frame[11] = sum8(&frame[4..11]);
    frame
}

/// Builds the 64-byte Sony INZONE HID Output Report `0x02` wrapping the 12-byte HCI query.
pub fn build_sony_inzone_hid_request(tid: u16) -> [u8; SONY_INZONE_HID_LEN] {
    let mut frame = [0u8; SONY_INZONE_HID_LEN];
    frame[0] = 0x02;
    frame[1] = 0x0C;
    frame[2..14].copy_from_slice(&build_sony_inzone_hci_request(tid));
    frame
}

/// Builds the 64-byte Sony INZONE H9 II (`054C:0FA8`) fallback `EID = 0x06` query.
pub fn build_sony_inzone_h9ii_fallback_request() -> [u8; SONY_INZONE_HID_LEN] {
    let mut frame = [0u8; SONY_INZONE_HID_LEN];
    frame[..14].copy_from_slice(&[
        0x02, 0x0C, 0x01, 0x00, 0xFC, 0x08, 0x96, 0xC3, 0x41, 0x06, 0x01, 0x01, 0x00, 0xA2,
    ]);
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SonyInzoneHeadsetReply {
    Battery { level: u8, charging: bool },
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SonyInzoneBudsReply {
    pub left: Option<u8>,
    pub right: Option<u8>,
    pub case: Option<u8>,
    pub primary: u8,
}

fn validate_sony_inzone_hci_frame(hci: &[u8], expected_tid: u16) -> Option<&[u8]> {
    if hci.len() < 11 {
        return None;
    }
    if hci[0] != 0x04 || hci[1] != 0xFF {
        return None;
    }
    let param_len = usize::from(hci[2]);
    let frame_len = 3 + param_len;
    if frame_len < 11 || frame_len > hci.len() {
        return None;
    }
    let frame = &hci[..frame_len];
    if frame[3] != 0x00 || frame[4] != 0x96 || frame[5] != 0xC3 {
        return None;
    }
    if (frame[6] >> 4) != 0x01 || frame[7] != 0x04 || !matches!(frame[8], 0x10 | 0xA0) {
        return None;
    }
    let tid = u16::from_le_bytes([frame[9], frame[10]]);
    if tid != expected_tid {
        return None;
    }
    let expected_cs = sum8(&frame[3..frame_len - 1]);
    if frame[frame_len - 1] != expected_cs {
        return None;
    }
    Some(frame)
}

fn decode_inzone_headset_hci(frame: &[u8]) -> Option<SonyInzoneHeadsetReply> {
    if frame.len() < 14 {
        return None;
    }
    let pct = frame[12];
    if pct == 0xFF {
        return Some(SonyInzoneHeadsetReply::Offline);
    }
    if pct > 100 {
        return None;
    }
    Some(SonyInzoneHeadsetReply::Battery {
        level: pct,
        charging: frame[11] != 0,
    })
}

/// Validates and decodes a Sony INZONE H5 (`0EBF`) / H9 II (`0FA8`) 64-byte HID reply.
pub fn parse_sony_inzone_headset_hid_reply(
    raw: &[u8],
    expected_tid: u16,
) -> Option<SonyInzoneHeadsetReply> {
    if raw.len() < 16 || raw[0] != 0x02 {
        return None;
    }
    let n = usize::from(raw[1]);
    if !(14..=62).contains(&n) || n + 2 > raw.len() {
        return None;
    }
    let frame = validate_sony_inzone_hci_frame(&raw[2..2 + n], expected_tid)?;
    decode_inzone_headset_hci(frame)
}

/// Validates and decodes the Sony INZONE H9 II (`054C:0FA8`) fallback `EID = 0x06` reply.
pub fn parse_sony_inzone_h9ii_fallback_reply(raw: &[u8], request: &[u8]) -> Option<(u8, bool)> {
    if raw.len() != SONY_INZONE_HID_LEN
        || raw[0] != 0x02
        || raw[9] != 0x06
        || raw == request
        || raw[15] > 100
    {
        return None;
    }
    let charging = raw[14] == 1;
    Some((raw[15], charging))
}

/// Validates and decodes a Sony INZONE Buds (`054C:0EC2`) 64-byte HID reply.
/// Byte mapping: `r[14] = Left`, `r[16] = Right`, `r[18] = Case`; values `> 100` (`0xFF`)
/// mean absent/in case. Returns `None` when the frame is invalid or both buds are absent.
pub fn parse_sony_inzone_buds_hid_reply(
    raw: &[u8],
    expected_tid: u16,
) -> Option<SonyInzoneBudsReply> {
    if raw.len() < 20 || raw[0] != 0x02 {
        return None;
    }
    let n = usize::from(raw[1]);
    if !(18..=62).contains(&n) || n + 2 > raw.len() {
        return None;
    }
    let frame = validate_sony_inzone_hci_frame(&raw[2..2 + n], expected_tid)?;
    if frame.len() < 18 {
        return None;
    }
    let left = (frame[12] <= 100).then_some(frame[12]);
    let right = (frame[14] <= 100).then_some(frame[14]);
    let case = (frame[16] <= 100).then_some(frame[16]);
    let primary = match (left, right) {
        (Some(l), Some(r)) => l.min(r),
        (Some(l), None) => l,
        (None, Some(r)) => r,
        (None, None) => return None,
    };
    Some(SonyInzoneBudsReply {
        left,
        right,
        case,
        primary,
    })
}

/// Scans an INZONE H9 / H7 Gen 1 (`054C:0E53`) USB CDC serial byte stream for a matching
/// HCI battery reply frame.
pub fn parse_sony_inzone_serial_stream(
    stream: &[u8],
    expected_tid: u16,
) -> Option<SonyInzoneHeadsetReply> {
    let mut i = 0usize;
    while i + 3 <= stream.len() {
        if stream[i] != 0x04 || stream[i + 1] != 0xFF {
            i += 1;
            continue;
        }
        let param_len = usize::from(stream[i + 2]);
        let end = i + 3 + param_len;
        if end > stream.len() {
            i += 1;
            continue;
        }
        if let Some(frame) = validate_sony_inzone_hci_frame(&stream[i..end], expected_tid)
            && let Some(reply) = decode_inzone_headset_hci(frame)
        {
            return Some(reply);
        }
        i += 1;
    }
    None
}

// ---------------------------------------------------------------------------
// Runtime probing (strictly bounded, zero I/O when absent)
// ---------------------------------------------------------------------------

static SONY_INZONE_NEXT_TID: AtomicU64 = AtomicU64::new(2);

fn next_sony_inzone_tid() -> u16 {
    let raw = SONY_INZONE_NEXT_TID.fetch_add(1, Ordering::Relaxed);
    let wrapped = (raw % 0xFFFD) as u16;
    wrapped.saturating_add(2)
}

fn display_name(d: &HidDevice, fallback: &str) -> String {
    let trimmed = d.product.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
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
            .min(20) as u32;
        if step > 0 {
            unsafe { Sleep(step) };
        }
    }
    !budget.expired(cancel)
}

pub fn clear_sony_audio_state() {
    if let Some(lock) = PULSE3D_STATES.get() {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

fn prune_pulse3d_states(devices: &[HidDevice]) {
    let Some(lock) = PULSE3D_STATES.get() else {
        return;
    };
    let live_paths: HashSet<&str> = devices
        .iter()
        .filter(|d| matches!(d.vid, SONY_VID | SONY_PLAYSTATION_VID))
        .map(|d| d.path.as_str())
        .collect();
    let mut map = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.retain(|_, st| live_paths.contains(st.path.as_str()));
    drop(map);
}

fn probe_pulse3d_passive(
    d: &HidDevice,
    profile: SonyAudioProfile,
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    let id = d.id("sony");
    let mut state = {
        let mut map = PULSE3D_STATES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let removed = map.remove(&id);
        drop(map);
        removed.unwrap_or_else(|| Pulse3dPersistentState::new(d.path.clone()))
    };

    if state.path != d.path {
        state.path.clone_from(&d.path);
        state.session = None;
        state.consecutive_errors = 0;
    }

    let in_len = usize::from(d.input_len).max(8);
    let mut freshly_opened = false;
    if state.session.is_none() {
        state.session = HidSession::open_read_only(&d.path);
        freshly_opened = state.session.is_some();
        state.consecutive_errors = 0;
    }

    let now = Instant::now();
    if let Some(session) = state.session.take() {
        let mut buf = vec![0u8; in_len];
        if freshly_opened {
            buf[0] = 0xB0;
            if session.get_input_report(&mut buf)
                && let Some(parsed) = parse_sony_pulse3d_report(&buf)
            {
                state.apply_report(parsed, now);
            }
        }

        // Drain queued passive 0xB0 reports without starving the 1.2 s poll budget.
        let mut drop_session = false;
        for idx in 0..16u8 {
            if budget.expired(cancel) {
                break;
            }
            let wait_ms = if idx == 0 && state.last_updated.is_none() {
                budget.remaining_ms().min(100)
            } else {
                budget.remaining_ms().min(15)
            };
            if wait_ms == 0 {
                break;
            }
            let started = Instant::now();
            if let Some(n) = session.read_report(&mut buf, wait_ms) {
                state.consecutive_errors = 0;
                if let Some(parsed) = parse_sony_pulse3d_report(&buf[..n]) {
                    state.apply_report(parsed, Instant::now());
                }
            } else {
                if started.elapsed().as_millis() < 5 && wait_ms >= 15 {
                    state.consecutive_errors = state.consecutive_errors.saturating_add(1);
                    if state.consecutive_errors >= 10 {
                        drop_session = true;
                    }
                }
                break;
            }
        }
        if drop_session {
            state.consecutive_errors = 0;
        } else {
            state.session = Some(session);
        }
    }

    if let Some((level, charging)) = state.active_reading(Instant::now()) {
        let mut row = reading_with_meta(
            id.clone(),
            display_name(d, profile.default_name),
            level.map_or(-1.0, |v| percent_01(i32::from(v))),
            true,
            charging,
            BatterySource::StandardHid,
            WirelessDeviceKind::Headphones,
            None,
        );
        if level.is_none() {
            row.level_01 = -1.0;
        }
        emit(row);
    }

    let mut map = PULSE3D_STATES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if map.len() < 8 {
        map.insert(id, state);
    }
    drop(map);
}

fn probe_pslink_feature(
    d: &HidDevice,
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    if budget.expired(cancel) {
        return;
    }
    let Some(session) = HidSession::open(&d.path, true) else {
        return;
    };
    let feat_len = usize::from(d.feature_len).max(64);
    let mut link_buf = vec![0u8; feat_len];
    link_buf[0] = 0x82;
    if !session.get_feature(&mut link_buf) {
        return;
    }
    let Some(raw_level) = parse_sony_pslink_link_report(&link_buf) else {
        return;
    };

    if budget.expired(cancel) {
        return;
    }
    let mut name_buf = vec![0u8; feat_len];
    name_buf[0] = 0xA0;
    if !session.get_feature(&mut name_buf) {
        return;
    }
    let Some(device_name) = parse_sony_pslink_name(&name_buf) else {
        return;
    };
    let id = d.id("sony");
    match classify_sony_pslink_device(&device_name) {
        Some(SonyPsLinkDevice::PulseElite) => {
            if let Some(pct) = parse_sony_pslink_elite_level(raw_level) {
                emit(reading_with_meta(
                    id,
                    device_name,
                    percent_01(i32::from(pct)),
                    true,
                    false,
                    BatterySource::StandardHid,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
            }
        }
        Some(SonyPsLinkDevice::PulseExplore) => {
            if budget.expired(cancel) {
                return;
            }
            let mut b0_buf = vec![0u8; feat_len];
            b0_buf[0] = 0xB0;
            if !session.get_feature(&mut b0_buf) {
                return;
            }
            if let Some((left, right, _primary)) = parse_sony_pslink_explore_levels(&b0_buf) {
                emit(reading_with_meta(
                    id.clone(),
                    format!("{device_name} (L)"),
                    percent_01(i32::from(left)),
                    true,
                    false,
                    BatterySource::StandardHid,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
                emit(reading_with_meta(
                    format!("{id}#2"),
                    format!("{device_name} (R)"),
                    percent_01(i32::from(right)),
                    true,
                    false,
                    BatterySource::StandardHid,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
            }
        }
        None => {}
    }
}

fn probe_inzone_hid(
    d: &HidDevice,
    profile: SonyAudioProfile,
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) -> bool {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return false;
    }
    let Some(session) = HidSession::open(&d.path, false) else {
        return false;
    };
    drain_input_reports(&session, SONY_INZONE_HID_LEN);
    let tid = next_sony_inzone_tid();
    let req = build_sony_inzone_hid_request(tid);
    let mut resp = [0u8; SONY_INZONE_HID_LEN];
    let wait_ms = budget.remaining_ms().min(450);
    if wait_ms < 40 {
        return false;
    }

    let id = d.id("sony");
    let name = display_name(d, profile.default_name);

    match profile.protocol {
        SonyAudioProtocol::InzoneHidHeadset | SonyAudioProtocol::InzoneH9IiHid => {
            let received = session.transact_bounded(
                &req,
                &mut resp,
                wait_ms,
                24,
                |pkt| parse_sony_inzone_headset_hid_reply(pkt, tid).is_some(),
                cancel,
            );
            if let Some(n) = received
                && let Some(parsed) = parse_sony_inzone_headset_hid_reply(&resp[..n], tid)
            {
                if let SonyInzoneHeadsetReply::Battery { level, charging } = parsed {
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
                return true;
            }
            if profile.protocol == SonyAudioProtocol::InzoneH9IiHid
                && !budget.expired(cancel)
                && budget.remaining_ms() >= 60
            {
                let fb_req = build_sony_inzone_h9ii_fallback_request();
                let fb_ms = budget.remaining_ms().min(300);
                let fb_received = session.transact_bounded(
                    &fb_req,
                    &mut resp,
                    fb_ms,
                    16,
                    |pkt| parse_sony_inzone_h9ii_fallback_reply(pkt, &fb_req).is_some(),
                    cancel,
                );
                if let Some(n) = fb_received
                    && let Some((level, charging)) =
                        parse_sony_inzone_h9ii_fallback_reply(&resp[..n], &fb_req)
                {
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                    return true;
                }
            }
            false
        }
        SonyAudioProtocol::InzoneHidBuds => {
            let received = session.transact_bounded(
                &req,
                &mut resp,
                wait_ms,
                24,
                |pkt| {
                    if pkt.len() < 20 || pkt[0] != 0x02 {
                        return false;
                    }
                    let n = usize::from(pkt[1]);
                    (18..=62).contains(&n)
                        && n + 2 <= pkt.len()
                        && validate_sony_inzone_hci_frame(&pkt[2..2 + n], tid).is_some()
                },
                cancel,
            );
            let Some(n) = received else {
                return false;
            };
            if let Some(buds) = parse_sony_inzone_buds_hid_reply(&resp[..n], tid) {
                if let Some(lvl) = buds.left {
                    emit(reading_with_meta(
                        id.clone(),
                        format!("{name} (L)"),
                        percent_01(i32::from(lvl)),
                        true,
                        false,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
                if let Some(lvl) = buds.right {
                    emit(reading_with_meta(
                        format!("{id}#2"),
                        format!("{name} (R)"),
                        percent_01(i32::from(lvl)),
                        true,
                        false,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
                if let Some(lvl) = buds.case {
                    emit(reading_with_meta(
                        format!("{id}#3"),
                        format!("{name} (Case)"),
                        percent_01(i32::from(lvl)),
                        true,
                        false,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            true
        }
        _ => false,
    }
}

fn query_inzone_serial_once(
    com_path: &str,
    baud: u32,
    send_get_init: bool,
    tid: u16,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<SonyInzoneHeadsetReply> {
    let handle = open_usb_com_port(com_path, baud)?;
    if send_get_init {
        if !sleep_cancellable(150, cancel, budget) {
            return None;
        }
        const INIT_GET_1: [u8; 12] = [
            0x01, 0x00, 0xFC, 0x08, 0x96, 0xC3, 0x21, 0x01, 0x01, 0x01, 0x00, 0x7D,
        ];
        const INIT_GET_2: [u8; 12] = [
            0x01, 0x00, 0xFC, 0x08, 0x96, 0xC3, 0x41, 0x02, 0x01, 0x01, 0x00, 0x9E,
        ];
        let write_ms = budget.remaining_ms().min(100);
        if write_ms < 25 {
            return None;
        }
        let _ = overlapped_io(handle.raw(), true, write_ms, &INIT_GET_1, None);
        let _ = overlapped_io(handle.raw(), true, write_ms, &INIT_GET_2, None);
    }

    let req = build_sony_inzone_hci_request(tid);
    let write_ms = budget.remaining_ms().min(120);
    if write_ms < 25
        || overlapped_io(handle.raw(), true, write_ms, &req, None).is_none_or(|n| n == 0)
    {
        return None;
    }

    let read_deadline =
        Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(320)));
    let mut acc = Vec::with_capacity(128);
    let mut chunk = [0u8; 64];
    while Instant::now() < read_deadline && !budget.expired(cancel) && acc.len() < 512 {
        let slice_ms = read_deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(120) as u32;
        if slice_ms < 20 {
            break;
        }
        if let Some(n) = overlapped_io(handle.raw(), false, slice_ms, &[], Some(&mut chunk))
            && n > 0
        {
            acc.extend_from_slice(&chunk[..n]);
            if let Some(reply) = parse_sony_inzone_serial_stream(&acc, tid) {
                return Some(reply);
            }
        }
    }
    None
}

fn probe_inzone_cdc_serial(budget: &Budget, cancel: &AtomicBool, emit: &dyn Fn(WirelessReading)) {
    if budget.expired(cancel) || budget.remaining_ms() < 120 {
        return;
    }
    let ports = find_usb_com_ports(SONY_VID, SONY_INZONE_H9_H7_PID, None);
    if ports.is_empty() {
        return;
    }
    for (instance_id, com_path) in ports {
        if budget.expired(cancel) || budget.remaining_ms() < 120 {
            break;
        }
        let tid = next_sony_inzone_tid();
        let reply = query_inzone_serial_once(&com_path, 460_800, false, tid, budget, cancel)
            .or_else(|| {
                if budget.expired(cancel) || budget.remaining_ms() < 280 {
                    return None;
                }
                let tid2 = next_sony_inzone_tid();
                query_inzone_serial_once(&com_path, 115_200, true, tid2, budget, cancel)
            });
        if let Some(SonyInzoneHeadsetReply::Battery { level, charging }) = reply {
            let id = build_device_id("sony", SONY_VID, SONY_INZONE_H9_H7_PID, "", &instance_id);
            emit(reading_with_meta(
                id,
                "Sony INZONE H9".to_owned(),
                percent_01(i32::from(level)),
                true,
                charging,
                BatterySource::StandardHid,
                WirelessDeviceKind::Headphones,
                None,
            ));
            return;
        }
    }
}

/// Probes connected Sony USB/HID/Serial audio headsets. Respects `policy.listen_only`
/// (PULSE 3D / Gold / Platinum and PS Link stay enabled as read-only; active INZONE queries
/// are skipped when listen-only) and per-vendor disable (`"sony"`).
pub fn probe_sony_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    prune_pulse3d_states(devices);
    if budget.expired(cancel) || policy.is_vid_disabled(SONY_VID, "Sony") {
        return;
    }

    let mut seen_inzone: HashSet<String> = HashSet::new();
    for d in devices {
        if budget.expired(cancel) {
            break;
        }
        let Some(profile) = sony_audio_profile(d.vid, d.pid) else {
            continue;
        };
        if sony_audio_collection_match(d).is_err() {
            continue;
        }
        match profile.protocol {
            SonyAudioProtocol::Pulse3dPassive => {
                probe_pulse3d_passive(d, profile, budget, cancel, emit);
            }
            SonyAudioProtocol::PsLinkFeature => {
                probe_pslink_feature(d, budget, cancel, emit);
            }
            SonyAudioProtocol::InzoneHidHeadset
            | SonyAudioProtocol::InzoneHidBuds
            | SonyAudioProtocol::InzoneH9IiHid => {
                if policy.listen_only {
                    continue;
                }
                let id = d.id("sony");
                if seen_inzone.contains(&id) {
                    continue;
                }
                if probe_inzone_hid(d, profile, budget, cancel, emit) {
                    seen_inzone.insert(id);
                }
            }
            SonyAudioProtocol::InzoneCdcSerial => {}
        }
    }

    if !policy.listen_only {
        probe_inzone_cdc_serial(budget, cancel, emit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn hid(
        vid: u16,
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
            vid,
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
    fn sony_audio_collections_and_cdc_gate() {
        // PULSE 3D / Gold / Platinum: iface 3, FF01:0020, input >= 8
        for (vid, pid) in [
            (SONY_VID, SONY_PULSE_3D_PID),
            (SONY_PLAYSTATION_VID, SONY_GOLD_PID),
            (SONY_PLAYSTATION_VID, SONY_PLATINUM_PID),
        ] {
            let ok = hid(
                vid,
                pid,
                0xFF01,
                0x0020,
                8,
                0,
                0,
                r"\\?\HID#VID_054C&PID_0D5E&MI_03#1",
            );
            assert!(sony_audio_collection_match(&ok).is_ok());
            let wrong_mi = hid(
                vid,
                pid,
                0xFF01,
                0x0020,
                8,
                0,
                0,
                r"\\?\HID#VID_054C&PID_0D5E&MI_02#1",
            );
            assert_eq!(sony_audio_collection_match(&wrong_mi), Err("interface"));
            let short_in = hid(
                vid,
                pid,
                0xFF01,
                0x0020,
                7,
                0,
                0,
                r"\\?\HID#VID_054C&PID_0D5E&MI_03#1",
            );
            assert_eq!(sony_audio_collection_match(&short_in), Err("report_length"));
        }

        // PS Link: iface 3, FF01:0020, feature >= 64
        let pslink_ok = hid(
            SONY_VID,
            SONY_PS_LINK_PID,
            0xFF01,
            0x0020,
            0,
            0,
            64,
            r"\\?\HID#VID_054C&PID_0ECC&MI_03#1",
        );
        assert!(sony_audio_collection_match(&pslink_ok).is_ok());
        let pslink_short = hid(
            SONY_VID,
            SONY_PS_LINK_PID,
            0xFF01,
            0x0020,
            64,
            64,
            63,
            r"\\?\HID#VID_054C&PID_0ECC&MI_03#1",
        );
        assert_eq!(
            sony_audio_collection_match(&pslink_short),
            Err("report_length")
        );

        // INZONE H5 & Buds: FF04:0001|0002, exact 64/64
        for pid in [SONY_INZONE_H5_PID, SONY_INZONE_BUDS_PID] {
            assert!(
                sony_audio_collection_match(&hid(SONY_VID, pid, 0xFF04, 0x0001, 64, 64, 0, "p"))
                    .is_ok()
            );
            assert!(
                sony_audio_collection_match(&hid(SONY_VID, pid, 0xFF04, 0x0002, 64, 64, 0, "p"))
                    .is_ok()
            );
            assert_eq!(
                sony_audio_collection_match(&hid(SONY_VID, pid, 0xFF04, 0x0003, 64, 64, 0, "p")),
                Err("usage_page_or_usage")
            );
            assert_eq!(
                sony_audio_collection_match(&hid(SONY_VID, pid, 0xFF04, 0x0001, 65, 64, 0, "p")),
                Err("report_length")
            );
        }

        // INZONE H9 II: iface 5, FF04:0001, exact 64/64
        assert!(
            sony_audio_collection_match(&hid(
                SONY_VID,
                SONY_INZONE_H9_II_PID,
                0xFF04,
                0x0001,
                64,
                64,
                0,
                r"\\?\HID#VID_054C&PID_0FA8&MI_05#1"
            ))
            .is_ok()
        );
        assert_eq!(
            sony_audio_collection_match(&hid(
                SONY_VID,
                SONY_INZONE_H9_II_PID,
                0xFF04,
                0x0001,
                64,
                64,
                0,
                r"\\?\HID#VID_054C&PID_0FA8&MI_03#1"
            )),
            Err("interface")
        );

        // INZONE H9/H7 Gen 1: CDC serial only, never probed as HID
        assert_eq!(
            sony_audio_collection_match(&hid(
                SONY_VID,
                SONY_INZONE_H9_H7_PID,
                0xFF04,
                0x0001,
                64,
                64,
                0,
                "p"
            )),
            Err("cdc_serial_transport")
        );
    }

    #[test]
    fn sony_pulse3d_and_pslink_vectors() {
        // Vector 1: PULSE 3D / Gold / Platinum push
        assert_eq!(
            parse_sony_pulse3d_report(&[0xB0, 0x05, 0x5A, 0x50, 0x6C, 0x13, 0x11, 0x00]),
            Some(SonyPulse3dReport::Battery {
                level: 80,
                charging: false
            })
        );
        assert_eq!(
            parse_sony_pulse3d_report(&[0xB0, 0x01, 0x08, 0x80, 0x2D, 0x14, 0x11, 0x00]),
            Some(SonyPulse3dReport::ChargingUnknownLevel)
        );
        assert_eq!(
            parse_sony_pulse3d_report(&[0xB0, 0x00, 0x00, 0x46, 0x00, 0x00, 0x11, 0x00]),
            Some(SonyPulse3dReport::Disconnected)
        );
        // Reject short report, wrong report ID, invalid battery byte (>100 and != 0x80)
        assert_eq!(
            parse_sony_pulse3d_report(&[0xB0, 0x05, 0x5A, 0x50, 0x6C]),
            None
        );
        assert_eq!(
            parse_sony_pulse3d_report(&[0xB1, 0x05, 0x5A, 0x50, 0x6C, 0x13, 0x11, 0x00]),
            None
        );
        assert_eq!(
            parse_sony_pulse3d_report(&[0xB0, 0x05, 0x5A, 0x81, 0x6C, 0x13, 0x11, 0x00]),
            None
        );

        // State machine keeps prior level during 0x80 charging report
        let now = Instant::now();
        let mut st = Pulse3dPersistentState::new("p".to_owned());
        st.apply_report(
            SonyPulse3dReport::Battery {
                level: 80,
                charging: false,
            },
            now,
        );
        st.apply_report(SonyPulse3dReport::ChargingUnknownLevel, now);
        assert_eq!(st.active_reading(now), Some((Some(80), true)));
        st.apply_report(SonyPulse3dReport::Disconnected, now);
        assert_eq!(st.active_reading(now), None);

        // Vector 2: PlayStation Link (0ECC)
        let mut elite_82 = [0u8; 64];
        elite_82[..4].copy_from_slice(&[0x82, 0x01, 0x00, 0x0C]);
        let raw_lvl = parse_sony_pslink_link_report(&elite_82).expect("linked");
        assert_eq!(parse_sony_pslink_elite_level(raw_lvl), Some(80));
        assert_eq!(parse_sony_pslink_elite_level(0), Some(0));
        assert_eq!(parse_sony_pslink_elite_level(15), Some(100));
        assert_eq!(parse_sony_pslink_elite_level(16), None);

        let mut off_82 = [0u8; 64];
        off_82[0] = 0x82;
        assert_eq!(parse_sony_pslink_link_report(&off_82), None);

        let mut name_a0 = [0u8; 64];
        name_a0[0] = 0xA0;
        name_a0[1..12].copy_from_slice(b"PULSE Elite");
        assert_eq!(
            parse_sony_pslink_name(&name_a0).as_deref(),
            Some("PULSE Elite")
        );
        assert_eq!(
            classify_sony_pslink_device("PULSE Elite"),
            Some(SonyPsLinkDevice::PulseElite)
        );
        assert_eq!(
            classify_sony_pslink_device("PULSE Explore"),
            Some(SonyPsLinkDevice::PulseExplore)
        );
        assert_eq!(classify_sony_pslink_device("Unknown Device"), None);

        let mut explore_b0 = [0u8; 64];
        explore_b0[0] = 0xB0;
        explore_b0[55] = 0xD9;
        assert_eq!(
            parse_sony_pslink_explore_levels(&explore_b0),
            Some((60, 87, 60))
        );
    }

    #[test]
    fn sony_inzone_hid_serial_and_buds_vectors() {
        // Vector 3: INZONE H5 / H9 II (tid = 0x0002)
        let req = build_sony_inzone_hid_request(0x0002);
        assert_eq!(
            &req[..14],
            &[
                0x02, 0x0C, 0x01, 0x00, 0xFC, 0x08, 0x96, 0xC3, 0x41, 0x04, 0x01, 0x02, 0x00, 0xA1
            ]
        );
        assert!(req[14..].iter().all(|&b| b == 0));

        let mut rep = [0u8; 64];
        rep[..16].copy_from_slice(&[
            0x02, 0x0E, 0x04, 0xFF, 0x0B, 0x00, 0x96, 0xC3, 0x14, 0x04, 0x10, 0x02, 0x00, 0x01,
            0x4E, 0xD2,
        ]);
        assert_eq!(
            parse_sony_inzone_headset_hid_reply(&rep, 0x0002),
            Some(SonyInzoneHeadsetReply::Battery {
                level: 78,
                charging: true
            })
        );
        // Wrong tid or corrupted checksum rejected
        assert_eq!(parse_sony_inzone_headset_hid_reply(&rep, 0x0003), None);
        let mut bad_cs = rep;
        bad_cs[15] ^= 0x01;
        assert_eq!(parse_sony_inzone_headset_hid_reply(&bad_cs, 0x0002), None);

        let mut off_rep = [0u8; 64];
        off_rep[..16].copy_from_slice(&[
            0x02, 0x0E, 0x04, 0xFF, 0x0B, 0x00, 0x96, 0xC3, 0x14, 0x04, 0x10, 0x02, 0x00, 0x00,
            0xFF, 0x82,
        ]);
        assert_eq!(
            parse_sony_inzone_headset_hid_reply(&off_rep, 0x0002),
            Some(SonyInzoneHeadsetReply::Offline)
        );

        // H9 II fallback EID 0x06
        let fb_req = build_sony_inzone_h9ii_fallback_request();
        assert_eq!(
            &fb_req[..14],
            &[
                0x02, 0x0C, 0x01, 0x00, 0xFC, 0x08, 0x96, 0xC3, 0x41, 0x06, 0x01, 0x01, 0x00, 0xA2
            ]
        );
        assert_eq!(
            parse_sony_inzone_h9ii_fallback_reply(&fb_req, &fb_req),
            None
        );
        let mut fb_rep = [0u8; 64];
        fb_rep[0] = 0x02;
        fb_rep[9] = 0x06;
        fb_rep[14] = 0x01;
        fb_rep[15] = 64;
        assert_eq!(
            parse_sony_inzone_h9ii_fallback_reply(&fb_rep, &fb_req),
            Some((64, true))
        );

        // Vector 4: INZONE H9/H7 (0E53) Serial
        let hci_req = build_sony_inzone_hci_request(0x0002);
        assert_eq!(
            hci_req,
            [
                0x01, 0x00, 0xFC, 0x08, 0x96, 0xC3, 0x41, 0x04, 0x01, 0x02, 0x00, 0xA1
            ]
        );
        let serial_stream = [
            0xAA, 0x55, 0x04, 0xFF, 0x0B, 0x00, 0x96, 0xC3, 0x14, 0x04, 0x10, 0x02, 0x00, 0x01,
            0x4E, 0xD2,
        ];
        assert_eq!(
            parse_sony_inzone_serial_stream(&serial_stream, 0x0002),
            Some(SonyInzoneHeadsetReply::Battery {
                level: 78,
                charging: true
            })
        );

        // Vector 5: INZONE Buds (0EC2, tid = 0x0102)
        let buds_req = build_sony_inzone_hid_request(0x0102);
        assert_eq!(
            &buds_req[..14],
            &[
                0x02, 0x0C, 0x01, 0x00, 0xFC, 0x08, 0x96, 0xC3, 0x41, 0x04, 0x01, 0x02, 0x01, 0xA2
            ]
        );
        let mut buds_rep = [0u8; 64];
        buds_rep[..20].copy_from_slice(&[
            0x02, 0x12, 0x04, 0xFF, 0x0F, 0x00, 0x96, 0xC3, 0x14, 0x04, 0x10, 0x02, 0x01, 0x00,
            0x55, 0x00, 0x4B, 0x00, 0x64, 0x88,
        ]);
        assert_eq!(
            parse_sony_inzone_buds_hid_reply(&buds_rep, 0x0102),
            Some(SonyInzoneBudsReply {
                left: Some(85),
                right: Some(75),
                case: Some(100),
                primary: 75,
            })
        );
        // Both buds absent (0xFF) -> offline (None)
        let mut buds_off = buds_rep;
        buds_off[14] = 0xFF;
        buds_off[16] = 0xFF;
        buds_off[19] = sum8(&buds_off[5..=18]);
        assert_eq!(parse_sony_inzone_buds_hid_reply(&buds_off, 0x0102), None);
    }
}
