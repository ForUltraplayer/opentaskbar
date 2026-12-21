#![allow(clippy::undocumented_unsafe_blocks)]
//! ASUS ROG & TUF wireless audio (`VID 0x0B05`) battery readers.
//!
//! Covers 10 explicitly listed headset/earbud PIDs across 5 sub-protocols:
//! - ROG Pelta (`1B84` dongle, `1B82` USB cable) & ROG Delta II (`1AFA`, `1E6B`):
//!   interface 3 `0xFF00:0x0001`, 64 B Report `0xCC` (`CC 12 07/09/08`).
//! - ROG Cetra Open Wireless (`1CAC`): interface 3 `0xFF00:0x0001`, 64 B `CC 12 12` (L/R/Case).
//! - ROG Delta S Wireless (`1A31`): `0xFF00`, 65 B unnumbered `00 12 07`.
//! - ROG Strix Go 2.4 (`18D6`, `194F`, `18D7` cable): interface 3 `0xFF00:0x0001`, 64 B
//!   Feature Report `0xFF` (`FF 08 00 FD 04 12 F1 03 52 01`) with dual voltage thresholds and
//!   monotonic hold.
//! - TUF Gaming H3 Wireless (`1963`): 64 B Feature Report `0xFF` read-only
//!   (`FF 07 00 FD 04 0C F1 02 01`) with 13-point Li-ion curve rounded up to 25% steps.

use crate::wireless_battery::vendors::*;

pub const ASUS_AUDIO_VID: u16 = 0x0B05;

pub const ASUS_ROG_PELTA_CABLE_PID: u16 = 0x1B82;
pub const ASUS_ROG_PELTA_DONGLE_PID: u16 = 0x1B84;
pub const ASUS_ROG_DELTA_II_PID: u16 = 0x1AFA;
pub const ASUS_ROG_DELTA_II_PBZ_PID: u16 = 0x1E6B;
pub const ASUS_ROG_CETRA_OPEN_PID: u16 = 0x1CAC;
pub const ASUS_ROG_DELTA_S_PID: u16 = 0x1A31;
pub const ASUS_ROG_STRIX_GO_PID: u16 = 0x18D6;
pub const ASUS_ROG_STRIX_GO_EP_PID: u16 = 0x194F;
pub const ASUS_ROG_STRIX_GO_CABLE_PID: u16 = 0x18D7;
pub const ASUS_TUF_H3_PID: u16 = 0x1963;

const STRIX_GO_REQ_PREFIX: [u8; 10] = [0xFF, 0x08, 0x00, 0xFD, 0x04, 0x12, 0xF1, 0x03, 0x52, 0x01];
const TUF_H3_REQ_PREFIX: [u8; 9] = [0xFF, 0x07, 0x00, 0xFD, 0x04, 0x0C, 0xF1, 0x02, 0x01];

const TUF_H3_CURVE: &[(u16, u8)] = &[
    (4186, 100),
    (4067, 90),
    (3989, 80),
    (3922, 70),
    (3859, 60),
    (3811, 50),
    (3778, 40),
    (3751, 30),
    (3717, 20),
    (3671, 10),
    (3646, 5),
    (3579, 2),
    (3500, 0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsusAudioProtocol {
    PeltaCable,
    PeltaDongle,
    DeltaII,
    CetraOpen,
    DeltaS,
    StrixGo,
    TufH3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsusAudioProfile {
    pub pid: u16,
    pub logical_pid: u16,
    pub paired_dedup: bool,
    pub protocol: AsusAudioProtocol,
    pub default_name: &'static str,
}

const fn asus_profile(
    pid: u16,
    logical_pid: u16,
    paired_dedup: bool,
    protocol: AsusAudioProtocol,
    default_name: &'static str,
) -> AsusAudioProfile {
    AsusAudioProfile {
        pid,
        logical_pid,
        paired_dedup,
        protocol,
        default_name,
    }
}

const ASUS_AUDIO_PROFILES: &[AsusAudioProfile] = &[
    asus_profile(
        ASUS_ROG_PELTA_CABLE_PID,
        ASUS_ROG_PELTA_DONGLE_PID,
        true,
        AsusAudioProtocol::PeltaCable,
        "ASUS ROG Pelta",
    ),
    asus_profile(
        ASUS_ROG_PELTA_DONGLE_PID,
        ASUS_ROG_PELTA_DONGLE_PID,
        true,
        AsusAudioProtocol::PeltaDongle,
        "ASUS ROG Pelta",
    ),
    asus_profile(
        ASUS_ROG_DELTA_II_PID,
        ASUS_ROG_DELTA_II_PID,
        false,
        AsusAudioProtocol::DeltaII,
        "ASUS ROG Delta II",
    ),
    asus_profile(
        ASUS_ROG_DELTA_II_PBZ_PID,
        ASUS_ROG_DELTA_II_PBZ_PID,
        false,
        AsusAudioProtocol::DeltaII,
        "ASUS ROG Delta II",
    ),
    asus_profile(
        ASUS_ROG_CETRA_OPEN_PID,
        ASUS_ROG_CETRA_OPEN_PID,
        false,
        AsusAudioProtocol::CetraOpen,
        "ASUS ROG Cetra Open Wireless",
    ),
    asus_profile(
        ASUS_ROG_DELTA_S_PID,
        ASUS_ROG_DELTA_S_PID,
        false,
        AsusAudioProtocol::DeltaS,
        "ASUS ROG Delta S Wireless",
    ),
    asus_profile(
        ASUS_ROG_STRIX_GO_CABLE_PID,
        ASUS_ROG_STRIX_GO_PID,
        false,
        AsusAudioProtocol::StrixGo,
        "ASUS ROG Strix Go 2.4",
    ),
    asus_profile(
        ASUS_ROG_STRIX_GO_PID,
        ASUS_ROG_STRIX_GO_PID,
        false,
        AsusAudioProtocol::StrixGo,
        "ASUS ROG Strix Go 2.4",
    ),
    asus_profile(
        ASUS_ROG_STRIX_GO_EP_PID,
        ASUS_ROG_STRIX_GO_EP_PID,
        false,
        AsusAudioProtocol::StrixGo,
        "ASUS ROG Strix Go 2.4 Electro Punk",
    ),
    asus_profile(
        ASUS_TUF_H3_PID,
        ASUS_TUF_H3_PID,
        false,
        AsusAudioProtocol::TufH3,
        "ASUS TUF Gaming H3 Wireless",
    ),
];

pub fn asus_audio_profile(vid: u16, pid: u16) -> Option<AsusAudioProfile> {
    if vid != ASUS_AUDIO_VID {
        return None;
    }
    ASUS_AUDIO_PROFILES.iter().copied().find(|p| p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn asus_audio_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    let Some(profile) = asus_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    let mi = hid_interface_number(&d.path);
    match profile.protocol {
        AsusAudioProtocol::PeltaCable
        | AsusAudioProtocol::PeltaDongle
        | AsusAudioProtocol::DeltaII
        | AsusAudioProtocol::CetraOpen => {
            if mi.is_some_and(|n| n != 3) {
                return Err("interface");
            }
            if d.usage_page != 0xFF00 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len < 8 || d.output_len < 8 {
                return Err("report_length");
            }
            Ok("asus_cc_ff00")
        }
        AsusAudioProtocol::DeltaS => {
            if d.usage_page != 0xFF00 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 65 || d.output_len != 65 {
                return Err("report_length");
            }
            Ok("asus_deltas_65")
        }
        AsusAudioProtocol::StrixGo => {
            if mi.is_some_and(|n| n != 3) {
                return Err("interface");
            }
            if d.usage_page != 0xFF00 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.feature_len < 23 {
                return Err("report_length");
            }
            Ok("asus_strix_go_ff")
        }
        AsusAudioProtocol::TufH3 => {
            if d.feature_len < 64 {
                return Err("report_length");
            }
            Ok("asus_tuf_h3_ff")
        }
    }
}

// ---------------------------------------------------------------------------
// 1. ROG Pelta, Delta II, Cetra Open (`0xCC 0x12 <cmd>`) & Delta S (`00 12 07`)
// ---------------------------------------------------------------------------

pub fn build_asus_cc_request(cmd: u8, out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(64)];
    frame[0] = 0xCC;
    frame[1] = 0x12;
    frame[2] = cmd;
    frame
}

pub fn build_asus_delta_s_request() -> [u8; 65] {
    let mut frame = [0u8; 65];
    frame[0] = 0x00;
    frame[1] = 0x12;
    frame[2] = 0x07;
    frame
}

fn normalize_cc_reply(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() >= 3 && raw[0] == 0xCC {
        return Some(raw.to_vec());
    }
    if raw.len() >= 2 && (raw[0] == 0x12 || (raw[0] == 0xFF && raw[1] == 0xAA)) {
        let mut v = Vec::with_capacity(raw.len() + 1);
        v.push(0xCC);
        v.extend_from_slice(raw);
        return Some(v);
    }
    None
}

fn is_cc_asleep(norm: &[u8]) -> bool {
    (norm.len() >= 3 && norm[1] == 0xFF && norm[2] == 0xAA)
        || (norm.len() >= 7 && norm[5] == 0xFF && norm[6] == 0xAA)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsusCcBatteryReply {
    Level(u8),
    UnknownYet,
    Asleep,
    Ignore,
}

/// Parses a `CC 12 07` or Delta II fallback `CC 12 09` reply.
pub fn parse_asus_cc_battery_reply(raw: &[u8], expected_cmd: u8) -> AsusCcBatteryReply {
    let Some(norm) = normalize_cc_reply(raw) else {
        return AsusCcBatteryReply::Ignore;
    };
    if is_cc_asleep(&norm) {
        return AsusCcBatteryReply::Asleep;
    }
    if expected_cmd == 0x07 && norm.len() >= 8 && norm[..5] == [0xCC, 0x12, 0x07, 0x00, 0x00] {
        if norm[6] == 0xFE {
            return AsusCcBatteryReply::UnknownYet;
        }
        if norm[6] <= 100 {
            return AsusCcBatteryReply::Level(norm[6]);
        }
    }
    if expected_cmd == 0x09
        && norm.len() >= 6
        && norm[..5] == [0xCC, 0x12, 0x09, 0x00, 0x00]
        && norm[5] <= 100
    {
        return AsusCcBatteryReply::Level(norm[5]);
    }
    AsusCcBatteryReply::Ignore
}

/// Parses a `CC 12 08` charging status reply.
pub fn parse_asus_cc_charging_reply(raw: &[u8]) -> Option<bool> {
    let norm = normalize_cc_reply(raw)?;
    if norm.len() >= 6 && norm[..5] == [0xCC, 0x12, 0x08, 0x00, 0x00] {
        return Some(norm[5] == 0x01);
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsusCetraOpenReply {
    pub left: Option<u8>,
    pub right: Option<u8>,
    pub case: Option<u8>,
    pub overall: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsusCetraParse {
    Buds(AsusCetraOpenReply),
    Asleep,
    Ignore,
}

/// Parses a ROG Cetra Open Wireless (`0B05:1CAC`) `CC 12 12` reply (`r[5]=L, r[6]=R, r[7]=Case`).
pub fn parse_asus_cetra_open_reply(raw: &[u8]) -> AsusCetraParse {
    let Some(norm) = normalize_cc_reply(raw) else {
        return AsusCetraParse::Ignore;
    };
    if is_cc_asleep(&norm) {
        return AsusCetraParse::Asleep;
    }
    if norm.len() < 8 || norm[..5] != [0xCC, 0x12, 0x12, 0x00, 0x00] {
        return AsusCetraParse::Ignore;
    }
    let valid = |b: u8| (1..=100).contains(&b).then_some(b);
    let left = valid(norm[5]);
    let right = valid(norm[6]);
    let case = valid(norm[7]);
    let overall = match (left, right) {
        (Some(l), Some(r)) => l.min(r),
        (Some(l), None) => l,
        (None, Some(r)) => r,
        (None, None) => return AsusCetraParse::Asleep,
    };
    AsusCetraParse::Buds(AsusCetraOpenReply {
        left,
        right,
        case,
        overall,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsusDeltaSReply {
    Level(u8),
    Offline,
    Ignore,
}

/// Parses a ROG Delta S Wireless (`0B05:1A31`) 65-byte unnumbered `00 12 07` reply.
pub fn parse_asus_delta_s_reply(raw: &[u8]) -> AsusDeltaSReply {
    if raw.len() < 7 {
        return AsusDeltaSReply::Ignore;
    }
    if raw[1] == 0xFF && raw[2] == 0xAA {
        return AsusDeltaSReply::Offline;
    }
    if raw[1] == 0x12 && raw[2] == 0x07 {
        if raw[6] == 0 {
            return AsusDeltaSReply::Offline;
        }
        if raw[6] <= 100 {
            return AsusDeltaSReply::Level(raw[6]);
        }
    }
    AsusDeltaSReply::Ignore
}

// ---------------------------------------------------------------------------
// 2. ROG Strix Go 2.4 (`0xFF` Feature) & TUF Gaming H3 (`0xFF` Feature)
// ---------------------------------------------------------------------------

pub fn build_asus_strix_go_feature_request(feat_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; feat_len.max(64)];
    frame[..STRIX_GO_REQ_PREFIX.len()].copy_from_slice(&STRIX_GO_REQ_PREFIX);
    frame
}

pub fn build_asus_tuf_h3_feature_request(feat_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; feat_len.max(64)];
    frame[..TUF_H3_REQ_PREFIX.len()].copy_from_slice(&TUF_H3_REQ_PREFIX);
    frame
}

fn normalize_ff_feature(raw: &[u8]) -> Vec<u8> {
    if raw.first().copied() == Some(0xFF) {
        raw.to_vec()
    } else {
        let mut v = Vec::with_capacity(raw.len() + 1);
        v.push(0xFF);
        v.extend_from_slice(raw);
        v
    }
}

pub fn strix_go_mv_to_step(mv: u16, charging: bool) -> u8 {
    if charging {
        if mv <= 3970 {
            25
        } else if mv <= 4060 {
            50
        } else if mv <= 4110 {
            75
        } else {
            100
        }
    } else if mv <= 3670 {
        25
    } else if mv <= 3760 {
        50
    } else if mv <= 3930 {
        75
    } else {
        100
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsusStrixGoReply {
    Fresh { level: u8, charging: bool, mv: u16 },
    Stale,
    Offline,
    Invalid,
}

/// Parses a ROG Strix Go 2.4 (`18D6`/`194F`/`18D7`) 64-byte Feature Report `0xFF`.
pub fn parse_asus_strix_go_reply(raw: &[u8], pid: u16) -> AsusStrixGoReply {
    let r = normalize_ff_feature(raw);
    if r.len() < 23 || r[0] != 0xFF {
        return AsusStrixGoReply::Invalid;
    }
    if (r[1] == 0xFF && r[2] == 0xAA) || (r[1] == 0 && r[2] == 0 && r[3] == 0) {
        return AsusStrixGoReply::Invalid;
    }
    if r[3] != 0xFE {
        return AsusStrixGoReply::Invalid;
    }
    if r[1] < 0x12 {
        return AsusStrixGoReply::Stale;
    }
    if r[1] != 0x1B {
        return AsusStrixGoReply::Invalid;
    }
    if r[8] != 0x01 {
        return AsusStrixGoReply::Offline;
    }
    let mv = u16::from_le_bytes([r[11], r[12]]);
    if mv == 0 {
        return AsusStrixGoReply::Offline;
    }
    let charging = (1..=4).contains(&r[10]) || r[9] == 0x0A || pid == ASUS_ROG_STRIX_GO_CABLE_PID;
    let level = strix_go_mv_to_step(mv, charging);
    AsusStrixGoReply::Fresh {
        level,
        charging,
        mv,
    }
}

/// Round-half-to-even integer interpolation on the 13-point Li-ion table, then rounded UP
/// to 25% steps (`((pct + 24) / 25) * 25`).
pub fn tuf_h3_mv_to_percent(mv: u16) -> u8 {
    let raw_pct = if mv >= TUF_H3_CURVE[0].0 {
        100u8
    } else if mv <= TUF_H3_CURVE[TUF_H3_CURVE.len() - 1].0 {
        0u8
    } else {
        let mut interpolated = 0u8;
        for pair in TUF_H3_CURVE.windows(2) {
            let (v1, p1) = pair[0];
            let (v2, p2) = pair[1];
            if mv >= v2 {
                let num = u32::from(mv - v2) * u32::from(p1 - p2);
                let den = u32::from(v1 - v2);
                let q = num / den;
                let rem2 = (num % den) * 2;
                let rounded = if rem2 > den || (rem2 == den && (q & 1) == 1) {
                    q + 1
                } else {
                    q
                };
                interpolated = p2 + rounded as u8;
                break;
            }
        }
        interpolated
    };
    (u16::from(raw_pct).div_ceil(25) * 25).min(100) as u8
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsusTufH3Reply {
    pub level: u8,
    pub charging: Option<bool>,
    pub mv: u16,
}

/// Parses a TUF Gaming H3 Wireless (`0B05:1963`) 64-byte Feature Report `0xFF`.
pub fn parse_asus_tuf_h3_reply(raw: &[u8]) -> Option<AsusTufH3Reply> {
    let r = normalize_ff_feature(raw);
    if r.len() < 13 || r[0] != 0xFF {
        return None;
    }
    if (r[1] == 0xFF && r[2] == 0xAA) || (r[1] == 0 && r[2] == 0 && r[3] == 0) || r[1] != 0x12 {
        return None;
    }
    let mv = u16::from_le_bytes([r[11], r[12]]);
    if !(3000..=4500).contains(&mv) {
        return None;
    }
    let charging = match r[9] {
        0x05 => Some(true),
        0x03 => Some(false),
        _ => None,
    };
    Some(AsusTufH3Reply {
        level: tuf_h3_mv_to_percent(mv),
        charging,
        mv,
    })
}

// ---------------------------------------------------------------------------
// Per-session monotonic hold state for Strix Go 2.4
// ---------------------------------------------------------------------------

static STRIX_GO_HOLD: OnceLock<Mutex<HashMap<String, (bool, u8)>>> = OnceLock::new();

pub fn clear_asus_audio_state() {
    if let Some(lock) = STRIX_GO_HOLD.get() {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

fn apply_strix_go_hold(id: &str, charging: bool, step: u8) -> u8 {
    let mut map = STRIX_GO_HOLD
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let held = match map.get(id).copied() {
        Some((prev_chg, prev_step)) if prev_chg == charging => {
            if charging {
                prev_step.max(step)
            } else {
                prev_step.min(step)
            }
        }
        _ => step,
    };
    if map.len() < 16 {
        map.insert(id.to_owned(), (charging, held));
    }
    drop(map);
    held
}

fn clear_strix_go_hold_entry(id: &str) {
    let Some(lock) = STRIX_GO_HOLD.get() else {
        return;
    };
    let mut map = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.remove(id);
    drop(map);
}

// ---------------------------------------------------------------------------
// Live probing
// ---------------------------------------------------------------------------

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

fn drain_input_reports(session: &HidSession, buf_len: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..16 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

fn logical_id(d: &HidDevice, profile: AsusAudioProfile) -> String {
    if profile.paired_dedup {
        let serial = d.serial.trim();
        if !serial.is_empty() {
            return build_device_id("asus", ASUS_AUDIO_VID, profile.logical_pid, serial, "");
        }
        return format!(
            "asus:{ASUS_AUDIO_VID:04X}:{:04X}:paired",
            profile.logical_pid
        );
    }
    d.id("asus")
}

fn display_name(d: &HidDevice, fallback: &str) -> String {
    let trimmed = d.product.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn probe_pelta_or_delta_ii(
    d: &HidDevice,
    profile: AsusAudioProfile,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    if budget.expired(cancel) || budget.remaining_ms() < 80 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    let in_len = usize::from(d.input_len).max(64);
    let out_len = usize::from(d.output_len).max(64);
    drain_input_reports(&session, in_len);

    let req07 = build_asus_cc_request(0x07, out_len);
    let mut resp = vec![0u8; in_len];
    let wait1 = budget.remaining_ms().min(550);
    if wait1 < 40 {
        return None;
    }
    let mut level = None;
    if let Some(n) = session.transact_bounded(
        &req07,
        &mut resp,
        wait1,
        24,
        |pkt| {
            !matches!(
                parse_asus_cc_battery_reply(pkt, 0x07),
                AsusCcBatteryReply::Ignore
            )
        },
        cancel,
    ) {
        match parse_asus_cc_battery_reply(&resp[..n], 0x07) {
            AsusCcBatteryReply::Level(pct) => level = Some(pct),
            AsusCcBatteryReply::Asleep => return None,
            AsusCcBatteryReply::UnknownYet | AsusCcBatteryReply::Ignore => {}
        }
    }

    // Delta II fallback CC 12 09 only when 07 yielded no valid percentage (not asleep).
    if level.is_none()
        && profile.protocol == AsusAudioProtocol::DeltaII
        && !budget.expired(cancel)
        && budget.remaining_ms() >= 80
    {
        let req09 = build_asus_cc_request(0x09, out_len);
        let wait2 = budget.remaining_ms().min(300);
        if let Some(n) = session.transact_bounded(
            &req09,
            &mut resp,
            wait2,
            16,
            |pkt| {
                !matches!(
                    parse_asus_cc_battery_reply(pkt, 0x09),
                    AsusCcBatteryReply::Ignore
                )
            },
            cancel,
        ) && let AsusCcBatteryReply::Level(pct) = parse_asus_cc_battery_reply(&resp[..n], 0x09)
        {
            level = Some(pct);
        }
    }

    let pct = level?;
    let mut charging = profile.protocol == AsusAudioProtocol::PeltaCable;
    if !charging && !budget.expired(cancel) && budget.remaining_ms() >= 80 {
        let req08 = build_asus_cc_request(0x08, out_len);
        let wait3 = budget.remaining_ms().min(250);
        if let Some(n) = session.transact_bounded(
            &req08,
            &mut resp,
            wait3,
            16,
            |pkt| parse_asus_cc_charging_reply(pkt).is_some(),
            cancel,
        ) && let Some(chg) = parse_asus_cc_charging_reply(&resp[..n])
        {
            charging = chg;
        }
    }
    Some((pct, charging))
}

fn probe_cetra_open(
    d: &HidDevice,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<AsusCetraOpenReply> {
    if budget.expired(cancel) || budget.remaining_ms() < 80 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    let in_len = usize::from(d.input_len).max(64);
    let out_len = usize::from(d.output_len).max(64);
    drain_input_reports(&session, in_len);

    let req = build_asus_cc_request(0x12, out_len);
    let mut resp = vec![0u8; in_len];
    let wait_ms = budget.remaining_ms().min(500);
    if wait_ms < 40 {
        return None;
    }
    let n = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        24,
        |pkt| !matches!(parse_asus_cetra_open_reply(pkt), AsusCetraParse::Ignore),
        cancel,
    )?;
    match parse_asus_cetra_open_reply(&resp[..n]) {
        AsusCetraParse::Buds(buds) => Some(buds),
        AsusCetraParse::Asleep | AsusCetraParse::Ignore => None,
    }
}

fn probe_delta_s(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 80 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    drain_input_reports(&session, 65);
    let req = build_asus_delta_s_request();
    let mut resp = [0u8; 65];
    let wait_ms = budget.remaining_ms().min(500);
    if wait_ms < 40 {
        return None;
    }
    let n = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        24,
        |pkt| !matches!(parse_asus_delta_s_reply(pkt), AsusDeltaSReply::Ignore),
        cancel,
    )?;
    match parse_asus_delta_s_reply(&resp[..n]) {
        AsusDeltaSReply::Level(pct) => Some(pct),
        AsusDeltaSReply::Offline | AsusDeltaSReply::Ignore => None,
    }
}

fn probe_strix_go(
    d: &HidDevice,
    id: &str,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    let session = HidSession::open(&d.path, true)?;
    let feat_len = usize::from(d.feature_len).max(64);
    let req = build_asus_strix_go_feature_request(feat_len);
    let mut resp = vec![0u8; feat_len];

    for _attempt in 0..4u8 {
        if budget.expired(cancel) || budget.remaining_ms() < 50 {
            break;
        }
        if !session.set_feature(&req) {
            continue;
        }
        if !sleep_cancellable(35, cancel, budget) {
            return None;
        }
        resp.fill(0);
        resp[0] = 0xFF;
        if !session.get_feature(&mut resp) {
            continue;
        }
        match parse_asus_strix_go_reply(&resp, d.pid) {
            AsusStrixGoReply::Fresh {
                level, charging, ..
            } => {
                let held = apply_strix_go_hold(id, charging, level);
                return Some((held, charging));
            }
            AsusStrixGoReply::Offline => {
                clear_strix_go_hold_entry(id);
                return None;
            }
            AsusStrixGoReply::Stale | AsusStrixGoReply::Invalid => {}
        }
    }
    None
}

fn probe_tuf_h3(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<(u8, bool)> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    let session = HidSession::open(&d.path, true)?;
    let feat_len = usize::from(d.feature_len).max(64);
    let req = build_asus_tuf_h3_feature_request(feat_len);
    let mut resp = vec![0u8; feat_len];

    for _attempt in 0..3u8 {
        if budget.expired(cancel) || budget.remaining_ms() < 50 {
            break;
        }
        if !session.set_feature(&req) {
            continue;
        }
        if !sleep_cancellable(35, cancel, budget) {
            return None;
        }
        resp.fill(0);
        resp[0] = 0xFF;
        if !session.get_feature(&mut resp) {
            continue;
        }
        if let Some(parsed) = parse_asus_tuf_h3_reply(&resp) {
            return Some((parsed.level, parsed.charging.unwrap_or(false)));
        }
    }
    None
}

/// Probes connected ASUS ROG & TUF audio headsets. Zero I/O when absent, when
/// `policy.listen_only` is set, or when `"asus"` / `"rog"` / `"asusrog"` is disabled.
pub fn probe_asus_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if policy.listen_only
        || budget.expired(cancel)
        || policy.is_vid_disabled(ASUS_AUDIO_VID, "ASUS")
        || policy.has_disabled_token("rog")
        || policy.has_disabled_token("asusrog")
    {
        return;
    }

    let mut candidates: Vec<(&HidDevice, AsusAudioProfile)> = devices
        .iter()
        .filter_map(|d| {
            let profile = asus_audio_profile(d.vid, d.pid)?;
            asus_audio_collection_match(d).ok()?;
            Some((d, profile))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    // Poll USB cable PIDs before dongles (Pelta 1B82 before 1B84) and prefer vendor pages on TUF H3.
    candidates.sort_by_key(|(d, p)| {
        let cable_rank = match p.protocol {
            AsusAudioProtocol::PeltaCable => 0u8,
            _ => 1u8,
        };
        let page_rank = if d.usage_page >= 0xFF00 { 0u8 } else { 1u8 };
        (cable_rank, page_rank)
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
        let name = display_name(d, profile.default_name);
        match profile.protocol {
            AsusAudioProtocol::PeltaCable
            | AsusAudioProtocol::PeltaDongle
            | AsusAudioProtocol::DeltaII => {
                if let Some((pct, charging)) = probe_pelta_or_delta_ii(d, profile, budget, cancel) {
                    resolved.insert(id.clone());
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
            AsusAudioProtocol::CetraOpen => {
                if let Some(buds) = probe_cetra_open(d, budget, cancel) {
                    resolved.insert(id.clone());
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
            }
            AsusAudioProtocol::DeltaS => {
                if let Some(pct) = probe_delta_s(d, budget, cancel) {
                    resolved.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(pct)),
                        true,
                        false,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            AsusAudioProtocol::StrixGo => {
                if let Some((pct, charging)) = probe_strix_go(d, &id, budget, cancel) {
                    resolved.insert(id.clone());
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
            AsusAudioProtocol::TufH3 => {
                if let Some((pct, charging)) = probe_tuf_h3(d, budget, cancel) {
                    resolved.insert(id.clone());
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
        }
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
            vid: ASUS_AUDIO_VID,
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
    fn asus_audio_collections_and_pelta_cable_dedup() {
        // Pelta (1B82 cable / 1B84 dongle) share logical_pid 1B84
        let p_cable = asus_audio_profile(ASUS_AUDIO_VID, ASUS_ROG_PELTA_CABLE_PID).unwrap();
        let p_dongle = asus_audio_profile(ASUS_AUDIO_VID, ASUS_ROG_PELTA_DONGLE_PID).unwrap();
        assert_eq!(p_cable.protocol, AsusAudioProtocol::PeltaCable);
        assert_eq!(p_dongle.protocol, AsusAudioProtocol::PeltaDongle);
        assert_eq!(p_cable.logical_pid, p_dongle.logical_pid);

        assert_eq!(
            asus_audio_collection_match(&hid(
                ASUS_ROG_PELTA_DONGLE_PID,
                0xFF00,
                0x0001,
                64,
                64,
                0,
                r"\\?\HID#VID_0B05&PID_1B84&MI_03#1"
            )),
            Ok("asus_cc_ff00")
        );
        assert_eq!(
            asus_audio_collection_match(&hid(ASUS_ROG_DELTA_S_PID, 0xFF00, 0x0001, 65, 65, 0, "p")),
            Ok("asus_deltas_65")
        );
        assert_eq!(
            asus_audio_collection_match(&hid(ASUS_ROG_DELTA_S_PID, 0xFF00, 0x0001, 64, 64, 0, "p")),
            Err("report_length")
        );
        assert_eq!(
            asus_audio_collection_match(&hid(
                ASUS_ROG_STRIX_GO_PID,
                0xFF00,
                0x0001,
                0,
                0,
                64,
                r"\\?\HID#VID_0B05&PID_18D6&MI_03#1"
            )),
            Ok("asus_strix_go_ff")
        );
        assert_eq!(
            asus_audio_collection_match(&hid(ASUS_TUF_H3_PID, 0xFF00, 0x0001, 0, 0, 64, "p")),
            Ok("asus_tuf_h3_ff")
        );
    }

    #[test]
    fn asus_audio_five_protocol_vectors() {
        // Vector 1: ROG Pelta (1B84, 64% charging)
        let req07 = build_asus_cc_request(0x07, 64);
        assert_eq!(&req07[..3], &[0xCC, 0x12, 0x07]);
        let mut rep07 = [0u8; 64];
        rep07[..8].copy_from_slice(&[0xCC, 0x12, 0x07, 0x00, 0x00, 0x0A, 0x40, 0x0F]);
        assert_eq!(
            parse_asus_cc_battery_reply(&rep07, 0x07),
            AsusCcBatteryReply::Level(64)
        );
        // Stripped leading 0xCC tolerated; asleep FF AA detected
        assert_eq!(
            parse_asus_cc_battery_reply(&rep07[1..], 0x07),
            AsusCcBatteryReply::Level(64)
        );
        assert_eq!(
            parse_asus_cc_battery_reply(&[0xCC, 0xFF, 0xAA, 0, 0, 0, 0, 0], 0x07),
            AsusCcBatteryReply::Asleep
        );
        let mut rep08 = [0u8; 64];
        rep08[..6].copy_from_slice(&[0xCC, 0x12, 0x08, 0x00, 0x00, 0x01]);
        assert_eq!(parse_asus_cc_charging_reply(&rep08), Some(true));

        // Vector 2: ROG Cetra Open (1CAC, L=99%, R=absent, Case=86%)
        let mut rep12 = [0u8; 64];
        rep12[..8].copy_from_slice(&[0xCC, 0x12, 0x12, 0x00, 0x00, 0x63, 0x00, 0x56]);
        assert_eq!(
            parse_asus_cetra_open_reply(&rep12),
            AsusCetraParse::Buds(AsusCetraOpenReply {
                left: Some(99),
                right: None,
                case: Some(86),
                overall: 99,
            })
        );

        // Vector 3: ROG Delta S (1A31, 73%)
        let ds_req = build_asus_delta_s_request();
        assert_eq!(&ds_req[..3], &[0x00, 0x12, 0x07]);
        let mut ds_rep = [0u8; 65];
        ds_rep[..7].copy_from_slice(&[0x00, 0x12, 0x07, 0x00, 0x00, 0x00, 0x49]);
        assert_eq!(
            parse_asus_delta_s_reply(&ds_rep),
            AsusDeltaSReply::Level(73)
        );
        ds_rep[6] = 0x00;
        assert_eq!(parse_asus_delta_s_reply(&ds_rep), AsusDeltaSReply::Offline);

        // Vector 4: ROG Strix Go 2.4 (discharging 3744 mV -> 50%, charging 3870 mV -> 25%)
        let sg_req = build_asus_strix_go_feature_request(64);
        assert_eq!(&sg_req[..10], &STRIX_GO_REQ_PREFIX);
        let mut sg_dis = [0u8; 64];
        sg_dis[..13].copy_from_slice(&[
            0xFF, 0x1B, 0x05, 0xFE, 0x12, 0x04, 0x1F, 0x14, 0x01, 0x03, 0x05, 0xA0, 0x0E,
        ]);
        assert_eq!(
            parse_asus_strix_go_reply(&sg_dis, ASUS_ROG_STRIX_GO_PID),
            AsusStrixGoReply::Fresh {
                level: 50,
                charging: false,
                mv: 3744,
            }
        );
        let mut sg_chg = [0u8; 64];
        sg_chg[..13].copy_from_slice(&[
            0xFF, 0x1B, 0x05, 0xFE, 0x12, 0x04, 0x1F, 0x14, 0x01, 0x0A, 0x01, 0x1E, 0x0F,
        ]);
        assert_eq!(
            parse_asus_strix_go_reply(&sg_chg, ASUS_ROG_STRIX_GO_PID),
            AsusStrixGoReply::Fresh {
                level: 25,
                charging: true,
                mv: 3870,
            }
        );
        // Stale copy (r[1] == 0x01 < 0x12) detected
        let mut sg_stale = sg_dis;
        sg_stale[1] = 0x01;
        assert_eq!(
            parse_asus_strix_go_reply(&sg_stale, ASUS_ROG_STRIX_GO_PID),
            AsusStrixGoReply::Stale
        );

        // Vector 5: TUF Gaming H3 Wireless (3874 mV -> 75% dischg; 4230 mV -> 100% chg)
        let tuf_req = build_asus_tuf_h3_feature_request(64);
        assert_eq!(&tuf_req[..9], &TUF_H3_REQ_PREFIX);
        let mut tuf_dis = [0u8; 64];
        tuf_dis[..13].copy_from_slice(&[
            0xFF, 0x12, 0x00, 0xFE, 0x0C, 0x04, 0x1F, 0x14, 0x01, 0x03, 0x00, 0x22, 0x0F,
        ]);
        assert_eq!(
            parse_asus_tuf_h3_reply(&tuf_dis),
            Some(AsusTufH3Reply {
                level: 75,
                charging: Some(false),
                mv: 3874,
            })
        );
        let mut tuf_chg = [0u8; 64];
        tuf_chg[..13].copy_from_slice(&[
            0xFF, 0x12, 0x00, 0xFE, 0x0C, 0x04, 0x1F, 0x14, 0x01, 0x05, 0x00, 0x86, 0x10,
        ]);
        assert_eq!(
            parse_asus_tuf_h3_reply(&tuf_chg),
            Some(AsusTufH3Reply {
                level: 100,
                charging: Some(true),
                mv: 4230,
            })
        );
    }
}
