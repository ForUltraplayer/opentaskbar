#![allow(clippy::undocumented_unsafe_blocks)]
//! Razer wireless audio (`VID 0x1532`) battery readers.
//!
//! Covers only explicitly listed read-only headset/earbud PIDs across:
//! - MediaTek Report `0x02` (`FF14:0001`, optional `FF00:0001` fallback on hub models)
//! - Barracuda X Chroma (`0574`, interface 3 `FF14:0001`)
//! - BlackShark V3 / V3 Pro (`FF14:0001`, persistent input handle + 300 s active query limit)
//! - BlackShark V3 X (`FF82:0001` interface 0, 64 B Feature Report `0x07`, 300 s limit)
//! - Hammerhead V3 X (`FF82:0001` interface 0, 64 B Feature Report `0x02`, L/R earbuds)
//! - Avnera Feature Report `0xFF` (`FF00:0001`, Nari / BlackShark V2 Pro 2020 / Barracuda X 2021)
//! - Kraken V3 Pro (`052C`, USB CDC serial port interface 4 at 9600 8N1 when Synapse is absent)
//!
//! Deferred models that require radio/OTA mode switches (`1014`, `054E`, `0550`, `0552`, `053A`,
//! `053C`, `0555`, `0556`, `0583`, `0A49`) and cable-only `052E` are intentionally excluded.

use crate::wireless_battery::vendors::*;

pub const RAZER_AUDIO_VID: u16 = 0x1532;
pub const RAZER_BARRACUDA_X_2022_RX_PID: u16 = 0x0552;
pub const RAZER_KRAKEN_V3_PRO_PID: u16 = 0x052C;

const RAZER_MTK_USAGE_PAGE: u16 = 0xFF14;
const RAZER_FEATURE_USAGE_PAGE: u16 = 0xFF82;
const RAZER_VENDOR_USAGE_PAGE: u16 = 0xFF00;

const RAZER_V3_MIN_QUERY_INTERVAL: Duration = Duration::from_secs(300);
const RAZER_V3_LINK_UP_DELAY: Duration = Duration::from_millis(600);
const RAZER_V3X_MIN_QUERY_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RazerAudioProtocol {
    MtkStandard,
    BarracudaXChroma,
    BlackSharkV3,
    Feature07,
    HammerheadV3X,
    AvneraFeatureFf,
    KrakenV3ProCdc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RazerAudioLink {
    Receiver,
    Wired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RazerChargingMode {
    Standard,
    StrictBool,
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RazerAudioProfile {
    pub pid: u16,
    pub logical_pid: u16,
    pub paired_family: bool,
    pub link: RazerAudioLink,
    pub protocol: RazerAudioProtocol,
    pub default_name: &'static str,
    pub allow_ff00_fallback: bool,
    pub charging_mode: RazerChargingMode,
    pub required_interface: Option<u8>,
    pub preferred_interface: Option<u8>,
}

const fn mtk_profile(
    pid: u16,
    logical_pid: u16,
    link: RazerAudioLink,
    default_name: &'static str,
    allow_ff00_fallback: bool,
    charging_mode: RazerChargingMode,
) -> RazerAudioProfile {
    RazerAudioProfile {
        pid,
        logical_pid,
        paired_family: true,
        link,
        protocol: RazerAudioProtocol::MtkStandard,
        default_name,
        allow_ff00_fallback,
        charging_mode,
        required_interface: None,
        preferred_interface: None,
    }
}

const fn v3_profile(
    pid: u16,
    logical_pid: u16,
    link: RazerAudioLink,
    default_name: &'static str,
) -> RazerAudioProfile {
    RazerAudioProfile {
        pid,
        logical_pid,
        paired_family: true,
        link,
        protocol: RazerAudioProtocol::BlackSharkV3,
        default_name,
        allow_ff00_fallback: false,
        charging_mode: RazerChargingMode::Standard,
        required_interface: None,
        preferred_interface: None,
    }
}

const fn feat07_profile(
    pid: u16,
    logical_pid: u16,
    paired_family: bool,
    link: RazerAudioLink,
    default_name: &'static str,
) -> RazerAudioProfile {
    RazerAudioProfile {
        pid,
        logical_pid,
        paired_family,
        link,
        protocol: RazerAudioProtocol::Feature07,
        default_name,
        allow_ff00_fallback: false,
        charging_mode: RazerChargingMode::StrictBool,
        required_interface: Some(0),
        preferred_interface: Some(0),
    }
}

const RAZER_NARI_ULTIMATE_PID: u16 = 0x051A;

const fn avnera_profile(
    pid: u16,
    default_name: &'static str,
    preferred_interface: Option<u8>,
) -> RazerAudioProfile {
    RazerAudioProfile {
        pid,
        logical_pid: pid,
        paired_family: false,
        link: RazerAudioLink::Receiver,
        protocol: RazerAudioProtocol::AvneraFeatureFf,
        default_name,
        allow_ff00_fallback: false,
        charging_mode: RazerChargingMode::Unsupported,
        required_interface: None,
        preferred_interface,
    }
}

pub const RAZER_AUDIO_PROFILES: &[RazerAudioProfile] = &[
    // 1. MediaTek Report 0x02 (standard)
    mtk_profile(
        0x0565,
        0x0565,
        RazerAudioLink::Receiver,
        "Razer BlackShark V2 HyperSpeed",
        false,
        RazerChargingMode::Standard,
    ),
    mtk_profile(
        0x056E,
        0x0565,
        RazerAudioLink::Wired,
        "Razer BlackShark V2 HyperSpeed",
        false,
        RazerChargingMode::Standard,
    ),
    mtk_profile(
        0x056C,
        0x056C,
        RazerAudioLink::Receiver,
        "Razer Kraken V4",
        false,
        RazerChargingMode::StrictBool,
    ),
    mtk_profile(
        0x056B,
        0x056C,
        RazerAudioLink::Wired,
        "Razer Kraken V4",
        false,
        RazerChargingMode::StrictBool,
    ),
    mtk_profile(
        0x0568,
        0x0568,
        RazerAudioLink::Receiver,
        "Razer Kraken V4 Pro",
        true,
        RazerChargingMode::StrictBool,
    ),
    mtk_profile(
        0x0567,
        0x0568,
        RazerAudioLink::Wired,
        "Razer Kraken V4 Pro",
        true,
        RazerChargingMode::Unsupported,
    ),
    mtk_profile(
        0x0588,
        0x0588,
        RazerAudioLink::Receiver,
        "Razer Kraken Kitty V3 Pro",
        true,
        RazerChargingMode::StrictBool,
    ),
    mtk_profile(
        0x0587,
        0x0588,
        RazerAudioLink::Wired,
        "Razer Kraken Kitty V3 Pro",
        true,
        RazerChargingMode::StrictBool,
    ),
    // 2. Barracuda X Chroma (iface 3, fixed tid 0x60)
    RazerAudioProfile {
        pid: 0x0574,
        logical_pid: 0x0574,
        paired_family: false,
        link: RazerAudioLink::Receiver,
        protocol: RazerAudioProtocol::BarracudaXChroma,
        default_name: "Razer Barracuda X Chroma",
        allow_ff00_fallback: false,
        charging_mode: RazerChargingMode::Standard,
        required_interface: Some(3),
        preferred_interface: Some(3),
    },
    // 3. BlackShark V3 / V3 Pro (persistent input reader + 300 s active query limit)
    v3_profile(
        0x057A,
        0x057A,
        RazerAudioLink::Receiver,
        "Razer BlackShark V3",
    ),
    v3_profile(0x0579, 0x057A, RazerAudioLink::Wired, "Razer BlackShark V3"),
    v3_profile(
        0x0577,
        0x0577,
        RazerAudioLink::Receiver,
        "Razer BlackShark V3 Pro",
    ),
    v3_profile(
        0x0576,
        0x0577,
        RazerAudioLink::Wired,
        "Razer BlackShark V3 Pro",
    ),
    v3_profile(
        0x0A55,
        0x0A55,
        RazerAudioLink::Receiver,
        "Razer BlackShark V3 Pro (Xbox)",
    ),
    v3_profile(
        0x0A4E,
        0x0A55,
        RazerAudioLink::Wired,
        "Razer BlackShark V3 Pro (Xbox)",
    ),
    v3_profile(
        0x101B,
        0x101B,
        RazerAudioLink::Receiver,
        "Razer BlackShark V3 Pro (PlayStation)",
    ),
    // 4. BlackShark V3 X HyperSpeed & Xbox (iface 0 FF82:0001, Feature Report 0x07, 300 s limit)
    feat07_profile(
        0x057D,
        0x057D,
        true,
        RazerAudioLink::Receiver,
        "Razer BlackShark V3 X HyperSpeed",
    ),
    feat07_profile(
        0x057C,
        0x057D,
        true,
        RazerAudioLink::Wired,
        "Razer BlackShark V3 X HyperSpeed",
    ),
    feat07_profile(
        0x0A5B,
        0x0A5B,
        false,
        RazerAudioLink::Receiver,
        "Razer BlackShark V3 X Xbox",
    ),
    // 5. Hammerhead V3 X HyperSpeed (iface 0 FF82:0001, Feature Report 0x02, L/R earbuds)
    RazerAudioProfile {
        pid: 0x0A64,
        logical_pid: 0x0A64,
        paired_family: false,
        link: RazerAudioLink::Receiver,
        protocol: RazerAudioProtocol::HammerheadV3X,
        default_name: "Razer Hammerhead V3 X HyperSpeed",
        allow_ff00_fallback: false,
        charging_mode: RazerChargingMode::Unsupported,
        required_interface: Some(0),
        preferred_interface: Some(0),
    },
    // 6. Avnera Feature Report 0xFF (FF00:0001)
    avnera_profile(RAZER_NARI_ULTIMATE_PID, "Razer Nari Ultimate", Some(5)),
    avnera_profile(0x051C, "Razer Nari", Some(5)),
    avnera_profile(0x051E, "Razer Nari Essential", None),
    avnera_profile(0x0528, "Razer BlackShark V2 Pro (2020)", None),
    avnera_profile(0x0536, "Razer Barracuda X (2021)", None),
    // 7. Kraken V3 Pro (USB CDC serial port, interface 4)
    RazerAudioProfile {
        pid: RAZER_KRAKEN_V3_PRO_PID,
        logical_pid: RAZER_KRAKEN_V3_PRO_PID,
        paired_family: false,
        link: RazerAudioLink::Receiver,
        protocol: RazerAudioProtocol::KrakenV3ProCdc,
        default_name: "Razer Kraken V3 Pro",
        allow_ff00_fallback: false,
        charging_mode: RazerChargingMode::Unsupported,
        required_interface: Some(4),
        preferred_interface: Some(4),
    },
];

pub fn razer_audio_profile(pid: u16) -> Option<RazerAudioProfile> {
    RAZER_AUDIO_PROFILES.iter().copied().find(|p| p.pid == pid)
}

pub fn is_razer_audio_pid(pid: u16) -> bool {
    razer_audio_profile(pid).is_some()
}

/// Shared collection matcher used by both live probing and `--dump-wireless-hid`.
pub fn razer_audio_collection_match(d: &HidDevice) -> Result<RazerAudioProfile, &'static str> {
    if d.vid != RAZER_AUDIO_VID {
        return Err("vid");
    }
    let Some(profile) = razer_audio_profile(d.pid) else {
        return Err("unlisted_pid");
    };
    if profile.protocol == RazerAudioProtocol::KrakenV3ProCdc {
        return Err("cdc_serial_transport");
    }
    let iface = hid_interface_number(&d.path);
    if let Some(req_mi) = profile.required_interface
        && iface.is_some_and(|mi| mi != req_mi)
    {
        return Err("interface");
    }
    let io64 = matches!(d.input_len, 64 | 65) && matches!(d.output_len, 64 | 65);
    let feat64 = matches!(d.feature_len, 64 | 65);
    match profile.protocol {
        RazerAudioProtocol::MtkStandard => {
            let page_ok = (d.usage_page == RAZER_MTK_USAGE_PAGE && d.usage == 0x0001)
                || (profile.allow_ff00_fallback
                    && d.usage_page == RAZER_VENDOR_USAGE_PAGE
                    && d.usage == 0x0001);
            if !page_ok {
                return Err("usage_page_or_usage");
            }
            if !io64 {
                return Err("report_length");
            }
            Ok(profile)
        }
        RazerAudioProtocol::BarracudaXChroma | RazerAudioProtocol::BlackSharkV3 => {
            if d.usage_page != RAZER_MTK_USAGE_PAGE || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if !io64 {
                return Err("report_length");
            }
            Ok(profile)
        }
        RazerAudioProtocol::Feature07 | RazerAudioProtocol::HammerheadV3X => {
            if d.usage_page != RAZER_FEATURE_USAGE_PAGE || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if !feat64 {
                return Err("report_length");
            }
            Ok(profile)
        }
        RazerAudioProtocol::AvneraFeatureFf => {
            if d.usage_page != RAZER_VENDOR_USAGE_PAGE || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if !feat64 {
                return Err("report_length");
            }
            Ok(profile)
        }
        RazerAudioProtocol::KrakenV3ProCdc => Err("cdc_serial_transport"),
    }
}

pub fn razer_audio_collection_priority(d: &HidDevice, profile: RazerAudioProfile) -> (u8, u8, u8) {
    let page_rank = match profile.protocol {
        RazerAudioProtocol::MtkStandard => {
            if d.usage_page == RAZER_MTK_USAGE_PAGE {
                0
            } else {
                1
            }
        }
        _ => 0,
    };
    let iface_rank = match (profile.preferred_interface, hid_interface_number(&d.path)) {
        (Some(pref), Some(actual)) if actual == pref => 0,
        (Some(_), Some(_)) => 1,
        _ => 0,
    };
    let wired_rank = u8::from(profile.link == RazerAudioLink::Wired);
    (page_rank, iface_rank, wired_rank)
}

/// Filters and prioritizes Razer Audio HID candidates. Skips `0536` whenever Barracuda X 2022
/// receiver `0552` is present because `0536` doubles as its wired USB mode.
pub fn razer_audio_select_candidates(
    devices: &[HidDevice],
) -> Vec<(&HidDevice, RazerAudioProfile)> {
    let has_barracuda_2022_rx = devices
        .iter()
        .any(|d| d.vid == RAZER_AUDIO_VID && d.pid == RAZER_BARRACUDA_X_2022_RX_PID);
    let mut out: Vec<(&HidDevice, RazerAudioProfile)> = devices
        .iter()
        .filter_map(|d| {
            let profile = razer_audio_collection_match(d).ok()?;
            if profile.pid == 0x0536 && has_barracuda_2022_rx {
                return None;
            }
            Some((d, profile))
        })
        .collect();
    out.sort_by_key(|(d, p)| (p.logical_pid, razer_audio_collection_priority(d, *p)));
    out
}

pub fn razer_audio_logical_id(d: &HidDevice, profile: RazerAudioProfile) -> String {
    if profile.paired_family {
        let serial = d.serial.trim();
        if !serial.is_empty() {
            return build_device_id("razer", RAZER_AUDIO_VID, profile.logical_pid, serial, "");
        }
        return format!(
            "razer:{RAZER_AUDIO_VID:04X}:{:04X}:paired",
            profile.logical_pid
        );
    }
    d.id("razer")
}

fn razer_audio_display_name(d: &HidDevice, profile: RazerAudioProfile) -> String {
    let trimmed = d.product.trim();
    if trimmed.is_empty() {
        profile.default_name.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn xor_bytes(slice: &[u8]) -> u8 {
    slice.iter().fold(0u8, |acc, &b| acc ^ b)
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

// ---------------------------------------------------------------------------
// 1. MediaTek Report 0x02 (BlackShark V2 HS, Kraken V4/V4 Pro/Kitty V3 Pro)
// ---------------------------------------------------------------------------

pub fn build_razer_mtk_request(seq: u8, domain: u8, cmd: u8, out_len: usize) -> Vec<u8> {
    let len = out_len.max(64);
    let mut frame = vec![0u8; len];
    frame[0] = 0x02;
    frame[2] = 0x60 | (seq & 0x1F);
    frame[6] = 0x04;
    frame[9] = domain;
    frame[10] = cmd;
    frame[62] = xor_bytes(&frame[..62]);
    frame
}

pub fn parse_razer_mtk_reply(
    raw: &[u8],
    expected_seq: u8,
    domain: u8,
    cmd: u8,
    strict_bool_charging: bool,
) -> Option<u8> {
    if raw.len() < 63 || raw[0] != 0x02 {
        return None;
    }
    let p = &raw[1..];
    if p.len() < 62 {
        return None;
    }
    if (p[1] & 0x1F) != (expected_seq & 0x1F) {
        return None;
    }
    if p[7] != 0x80 {
        return None;
    }
    let domain_ok = p[8] == domain || (domain == 0x00 && p[8] == 0x80);
    if !domain_ok || p[9] != cmd || p[10] != 0x01 || !(1..=48).contains(&p[11]) {
        return None;
    }
    let calc = xor_bytes(&p[..61]);
    if p[61] != calc && p[61] != (calc ^ 0x02) {
        return None;
    }
    let val = p[12];
    if cmd == 0x21 && val > 100 {
        return None;
    }
    if cmd == 0x2A && strict_bool_charging && val > 1 {
        return None;
    }
    Some(val)
}

// ---------------------------------------------------------------------------
// 2. Barracuda X Chroma (0574)
// ---------------------------------------------------------------------------

pub fn parse_barracuda_x_chroma_reply(raw: &[u8], cmd: u8) -> Option<u8> {
    if raw.len() < 63 {
        return None;
    }
    if raw[0] != 0x02
        || raw[1] != 0x02
        || raw[2] != 0x60
        || raw[3] != 0x00
        || raw[4] != 0x00
        || raw[5] != 0x00
        || raw[6] != 0x05
        || raw[7] != 0x00
        || raw[8] != 0x80
        || raw[9] != 0x80
        || raw[10] != cmd
        || raw[11] != 0x01
        || raw[12] != 0x01
    {
        return None;
    }
    let xor_no_id = xor_bytes(&raw[1..62]);
    let xor_with_id = xor_no_id ^ raw[0];
    if raw[62] != xor_no_id && raw[62] != xor_with_id {
        return None;
    }
    let val = raw[13];
    if cmd == 0x21 && val > 100 {
        return None;
    }
    Some(val)
}

// ---------------------------------------------------------------------------
// 3. BlackShark V3 / V3 Pro (persistent input reader + 300 s active limit)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlackSharkV3Event {
    Battery(u8),
    Charging(bool),
    Link(bool),
}

pub fn parse_blackshark_v3_event(raw: &[u8]) -> Option<BlackSharkV3Event> {
    if raw.len() < 63 || raw[0] != 0x02 {
        return None;
    }
    if raw[62] != xor_bytes(&raw[..62]) {
        return None;
    }
    if !matches!(raw[11], 0x01 | 0x02) || raw[12] < 1 {
        return None;
    }
    match raw[10] {
        0x21 if raw[13] <= 100 => Some(BlackSharkV3Event::Battery(raw[13])),
        0x2A => Some(BlackSharkV3Event::Charging(raw[13] != 0)),
        0x20 => Some(BlackSharkV3Event::Link(raw[13] == 1)),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct BlackSharkV3Tracker {
    pub level: Option<u8>,
    pub charging: bool,
    pub woke_once: bool,
    pub last_query_at: Option<Instant>,
    pub last_activity_at: Option<Instant>,
    pub pending_link_up_at: Option<Instant>,
}

impl BlackSharkV3Tracker {
    pub fn new() -> Self {
        Self {
            level: None,
            charging: false,
            woke_once: false,
            last_query_at: None,
            last_activity_at: None,
            pending_link_up_at: None,
        }
    }

    pub fn apply_event(&mut self, event: BlackSharkV3Event, now: Instant) {
        self.last_activity_at = Some(now);
        match event {
            BlackSharkV3Event::Battery(lvl) => {
                self.level = Some(lvl);
            }
            BlackSharkV3Event::Charging(chg) => {
                self.charging = chg;
            }
            BlackSharkV3Event::Link(up) => {
                if up {
                    self.pending_link_up_at = Some(now);
                } else {
                    self.pending_link_up_at = None;
                    self.level = None;
                    self.charging = false;
                }
            }
        }
    }

    /// Enforces the BlackShark V3 anti-radio-reset rate limit: active queries are only
    /// permitted on startup, 600 ms after a link-up event, or after >= 300 s of silence.
    pub fn should_active_query(&self, now: Instant) -> bool {
        let Some(last_query) = self.last_query_at else {
            return true;
        };
        if let Some(link_up) = self.pending_link_up_at
            && now.saturating_duration_since(link_up) >= RAZER_V3_LINK_UP_DELAY
        {
            return true;
        }
        let silent_long_enough = self
            .last_activity_at
            .is_none_or(|t| now.saturating_duration_since(t) >= RAZER_V3_MIN_QUERY_INTERVAL);
        silent_long_enough
            && now.saturating_duration_since(last_query) >= RAZER_V3_MIN_QUERY_INTERVAL
    }

    pub fn record_query_attempt(&mut self, now: Instant, received_battery: bool) {
        self.last_query_at = Some(now);
        self.pending_link_up_at = None;
        self.woke_once = true;
        if received_battery {
            self.last_activity_at = Some(now);
        } else if self
            .last_activity_at
            .is_none_or(|t| now.saturating_duration_since(t) >= RAZER_V3_MIN_QUERY_INTERVAL)
        {
            self.level = None;
            self.charging = false;
        }
    }
}

impl Default for BlackSharkV3Tracker {
    fn default() -> Self {
        Self::new()
    }
}

struct BlackSharkV3SessionState {
    path: String,
    session: Option<HidSession>,
    tracker: BlackSharkV3Tracker,
}

static BLACKSHARK_V3_STATES: OnceLock<Mutex<HashMap<String, BlackSharkV3SessionState>>> =
    OnceLock::new();

// ---------------------------------------------------------------------------
// 4. BlackShark V3 X HyperSpeed & Xbox (Feature Report 0x07, 300 s limit)
// ---------------------------------------------------------------------------

pub fn build_razer_feature07_request(tid: u8, cmd: u8, feat_len: usize) -> Vec<u8> {
    let len = feat_len.max(64);
    let mut frame = vec![0u8; len];
    frame[0] = 0x07;
    frame[2] = tid;
    frame[6] = 0x02;
    frame[7] = 0x07;
    frame[8] = cmd;
    frame[62] = xor_bytes(&frame[3..=60]);
    frame
}

pub fn parse_razer_feature07_reply(raw: &[u8], expected_tid: u8, expected_cmd: u8) -> Option<u8> {
    if raw.len() < 63
        || raw[0] != 0x07
        || raw[1] != 0x02
        || raw[2] != expected_tid
        || raw[7] != 0x07
        || raw[8] != expected_cmd
    {
        return None;
    }
    if raw[62] != xor_bytes(&raw[3..=60]) {
        return None;
    }
    let val = raw[10];
    if expected_cmd == 0x80 && val > 100 {
        return None;
    }
    if expected_cmd == 0x84 && val > 1 {
        return None;
    }
    Some(val)
}

#[derive(Clone, Debug)]
struct Feature07CachedState {
    last_query_at: Instant,
    next_tid: u8,
    reading: Option<(u8, bool)>,
}

static RAZER_V3X_STATES: OnceLock<Mutex<HashMap<String, Feature07CachedState>>> = OnceLock::new();

// ---------------------------------------------------------------------------
// 5. Hammerhead V3 X HyperSpeed (0A64, Feature Report 0x02, L/R earbuds)
// ---------------------------------------------------------------------------

pub fn build_razer_hammerhead_request(
    tid: u8,
    cmd: [u8; 2],
    args: &[u8],
    feat_len: usize,
) -> Vec<u8> {
    let len = feat_len.max(64);
    let mut frame = vec![0u8; len];
    let n = args.len().min(53);
    frame[0] = 0x02;
    frame[2] = tid;
    frame[6] = n as u8;
    frame[7] = cmd[0];
    frame[8] = cmd[1];
    frame[9..9 + n].copy_from_slice(&args[..n]);
    frame[62] = xor_bytes(&frame[3..62]);
    frame
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HammerheadReply<'a> {
    Matched(&'a [u8]),
    ForeignValid,
    NotReady,
}

pub fn classify_razer_hammerhead_reply(
    raw: &[u8],
    expected_tid: u8,
    expected_cmd: [u8; 2],
) -> HammerheadReply<'_> {
    if raw.len() < 63 || raw[0] != 0x02 || raw[1] != 0x02 {
        return HammerheadReply::NotReady;
    }
    if raw[62] != xor_bytes(&raw[3..62]) {
        return HammerheadReply::NotReady;
    }
    if raw[2] == expected_tid && raw[7] == expected_cmd[0] && raw[8] == expected_cmd[1] {
        let payload_len = usize::from(raw[6]).min(raw.len().saturating_sub(9));
        HammerheadReply::Matched(&raw[9..9 + payload_len])
    } else {
        HammerheadReply::ForeignValid
    }
}

pub fn parse_razer_hammerhead_link(payload: &[u8]) -> Option<u8> {
    if payload.len() < 3 || payload[0] != 0x01 {
        return None;
    }
    let mask = payload[1];
    matches!(mask, 1..=3).then_some(mask)
}

pub fn parse_razer_hammerhead_levels(payload: &[u8], link_mask: u8) -> (Option<u8>, Option<u8>) {
    if payload.len() < 2 {
        return (None, None);
    }
    let left = ((link_mask & 0x01) != 0 && payload[0] <= 100).then_some(payload[0]);
    let right = ((link_mask & 0x02) != 0 && payload[1] <= 100).then_some(payload[1]);
    (left, right)
}

pub fn hammerhead_overall_level(left: Option<u8>, right: Option<u8>) -> Option<u8> {
    match (left, right) {
        (Some(l), Some(r)) => Some(l.min(r)),
        (Some(l), None) => Some(l),
        (None, Some(r)) => Some(r),
        (None, None) => None,
    }
}

// ---------------------------------------------------------------------------
// 6. Avnera Feature Report 0xFF (Nari, BlackShark V2 Pro 2020, Barracuda X 2021)
// ---------------------------------------------------------------------------

const AVNERA_REQ_HEADER: [u8; 9] = [0xFF, 0x0A, 0x00, 0xFD, 0x04, 0x12, 0xF1, 0x02, 0x05];
const AVNERA_STALE_HEADER: [u8; 9] = [0xFF, 0x01, 0x00, 0xFE, 0x12, 0x04, 0x1F, 0x08, 0x05];
const AVNERA_FRESH_HEADER: [u8; 9] = [0xFF, 0x0F, 0x05, 0xFE, 0x12, 0x04, 0x1F, 0x08, 0x05];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RazerAvneraReply {
    Fresh {
        level: Option<u8>,
        charging: bool,
        mv: u16,
    },
    Stale,
    Offline,
    Invalid,
}

pub fn build_razer_avnera_request(feat_len: usize) -> Vec<u8> {
    let len = feat_len.max(64);
    let mut frame = vec![0u8; len];
    frame[..AVNERA_REQ_HEADER.len()].copy_from_slice(&AVNERA_REQ_HEADER);
    frame
}

/// The Nari Ultimate keeps its state in byte 9, not in byte 11 like the other Avnera headsets.
/// Its level is omitted while external power is connected, because it follows the raised voltage.
pub fn parse_razer_nari_ultimate_reply(raw: &[u8]) -> RazerAvneraReply {
    if raw.len() < 15 {
        return RazerAvneraReply::Invalid;
    }
    if raw[..9] == AVNERA_STALE_HEADER {
        return RazerAvneraReply::Stale;
    }
    if raw[..9] != AVNERA_FRESH_HEADER {
        return RazerAvneraReply::Invalid;
    }
    let mv = u16::from_be_bytes([raw[12], raw[13]]);
    if mv == 0 {
        return RazerAvneraReply::Offline;
    }
    let (level, charging) = match (raw[9], raw[14]) {
        (0x03, level @ 1..=100) => (Some(level), false),
        (0x05, _) => (None, true),
        (0x06, _) => (Some(100), false),
        _ => return RazerAvneraReply::Invalid,
    };
    RazerAvneraReply::Fresh {
        level,
        charging,
        mv,
    }
}

pub fn parse_razer_avnera_reply(raw: &[u8]) -> RazerAvneraReply {
    if raw.len() < 15 {
        return RazerAvneraReply::Invalid;
    }
    if raw[..9] == AVNERA_STALE_HEADER {
        return RazerAvneraReply::Stale;
    }
    if raw[..9] != AVNERA_FRESH_HEADER {
        return RazerAvneraReply::Invalid;
    }
    let state = raw[11];
    let mv = u16::from_be_bytes([raw[12], raw[13]]);
    if mv == 0 {
        return RazerAvneraReply::Offline;
    }
    let coarse = raw[14];
    match state {
        0x01..=0x03 => {
            if coarse > 100 {
                return RazerAvneraReply::Invalid;
            }
            RazerAvneraReply::Fresh {
                level: Some(coarse),
                charging: false,
                mv,
            }
        }
        0x06 => RazerAvneraReply::Fresh {
            level: Some(100),
            charging: false,
            mv,
        },
        0x09 => RazerAvneraReply::Fresh {
            level: None,
            charging: true,
            mv,
        },
        _ => RazerAvneraReply::Invalid,
    }
}

// ---------------------------------------------------------------------------
// 7. Kraken V3 Pro (052C) — USB CDC Serial COM port (9600 8N1, iface 4)
// ---------------------------------------------------------------------------

pub fn build_kraken_v3_pro_request() -> [u8; 28] {
    let mut req = [0u8; 28];
    req[..7].copy_from_slice(&[0x01, 0xF3, 0xFF, 0x18, 0x02, 0x20, 0x24]);
    req
}

/// Parses an HCI event stream from Kraken V3 Pro (`0x04 <evt> <len> <payload>`), skipping
/// `04 FF 01 E8`/`E9` link events and returning `(level_percent, charging)`.
pub fn parse_kraken_v3_pro_stream(stream: &[u8]) -> Option<(u8, bool)> {
    let mut i = 0usize;
    while i + 3 <= stream.len() {
        if stream[i] != 0x04 {
            i += 1;
            continue;
        }
        let evt = stream[i + 1];
        let plen = usize::from(stream[i + 2]);
        let end = i + 3 + plen;
        if end > stream.len() {
            // Incomplete trailing packet; advance past this byte in case a nested 0x04 follows.
            i += 1;
            continue;
        }
        let pkt = &stream[i..end];
        if evt == 0xFF && plen == 1 && matches!(pkt[3], 0xE8 | 0xE9) {
            i = end;
            continue;
        }
        if pkt.len() >= 14
            && pkt[..6] == [0x04, 0x0E, 0x1C, 0x01, 0xF3, 0xFF]
            && pkt[7..10] == [0x02, 0x20, 0x24]
            && pkt[13] <= 100
        {
            let charging = (pkt[10] & 0x04) != 0;
            return Some((pkt[13], charging));
        }
        i = end;
    }
    None
}

pub fn is_razer_synapse_process_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    let stem = lower.rsplit(['\\', '/']).next().unwrap_or(lower.as_str());
    stem.contains("razer synapse") || stem.contains("razersynapse")
}

pub fn parse_com_port_device_path(port_name: &str) -> Option<String> {
    let trimmed = port_name.trim().to_ascii_uppercase();
    let digits = trimmed.strip_prefix("COM")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(format!(r"\\.\{trimmed}"))
}

pub fn matches_kraken_v3_pro_com_instance(instance_id: &str) -> bool {
    let upper = instance_id.trim().to_ascii_uppercase();
    if !upper.contains("VID_1532&PID_052C") {
        return false;
    }
    // Interface 4 when composite MI_XX tag is present.
    hid_interface_number(&upper).is_none_or(|mi| mi == 4)
}

#[repr(C)]
struct Win32Dcb {
    dcb_length: u32,
    baud_rate: u32,
    flags: u32,
    w_reserved: u16,
    xon_lim: u16,
    xoff_lim: u16,
    byte_size: u8,
    parity: u8,
    stop_bits: u8,
    xon_char: u8,
    xoff_char: u8,
    error_char: u8,
    eof_char: u8,
    evt_char: u8,
    w_reserved1: u16,
}

#[repr(C)]
struct Win32CommTimeouts {
    read_interval_timeout: u32,
    read_total_timeout_multiplier: u32,
    read_total_timeout_constant: u32,
    write_total_timeout_multiplier: u32,
    write_total_timeout_constant: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCommState(file: Handle, dcb: *mut Win32Dcb) -> i32;
    fn SetCommState(file: Handle, dcb: *const Win32Dcb) -> i32;
    fn SetCommTimeouts(file: Handle, timeouts: *const Win32CommTimeouts) -> i32;
    fn PurgeComm(file: Handle, flags: u32) -> i32;
}

fn is_razer_synapse_running() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle as WinCloseHandle;
    use windows_sys::Win32::System::ProcessStatus::EnumProcesses;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    let mut pids = vec![0u32; 1024];
    let mut bytes_returned = 0u32;
    loop {
        let cb = (pids.len() * size_of::<u32>()) as u32;
        if unsafe { EnumProcesses(pids.as_mut_ptr(), cb, &raw mut bytes_returned) } == 0 {
            // Fail safe: avoid contending for the COM port when process enumeration fails.
            return true;
        }
        let count = (bytes_returned as usize) / size_of::<u32>();
        if count < pids.len() || pids.len() >= 8192 {
            pids.truncate(count);
            break;
        }
        pids.resize(pids.len() * 2, 0);
    }
    let mut name_buf = [0u16; 520];
    for pid in pids {
        if pid == 0 {
            continue;
        }
        let proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if proc.is_null() {
            continue;
        }
        let mut len = name_buf.len() as u32;
        let ok =
            unsafe { QueryFullProcessImageNameW(proc, 0, name_buf.as_mut_ptr(), &raw mut len) };
        unsafe { WinCloseHandle(proc) };
        if ok != 0 && len > 0 {
            let path = String::from_utf16_lossy(&name_buf[..(len as usize).min(name_buf.len())]);
            if is_razer_synapse_process_name(&path) {
                return true;
            }
        }
    }
    false
}

pub(crate) fn find_usb_com_ports(
    vid: u16,
    pid: u16,
    required_iface: Option<u8>,
) -> Vec<(String, String)> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        DICS_FLAG_GLOBAL, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, DIREG_DEV, SP_DEVINFO_DATA,
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDeviceInstanceIdW, SetupDiOpenDevRegKey,
    };
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Registry::{
        HKEY, KEY_READ as WIN_KEY_READ, REG_SZ as WIN_REG_SZ, RegCloseKey as WinRegCloseKey,
        RegQueryValueExW as WinRegQueryValueExW,
    };

    let vid_pid_tag = format!("VID_{vid:04X}&PID_{pid:04X}");
    // GUID_DEVINTERFACE_COMPORT: {86E0D1E0-8089-11D0-9CE4-08003E301F73}
    let guid_comport =
        windows_sys::core::GUID::from_u128(0x86e0_d1e0_8089_11d0_9ce4_0800_3e30_1f73);
    let set = unsafe {
        SetupDiGetClassDevsW(
            &raw const guid_comport,
            std::ptr::null(),
            HWND::default(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if set == -1 {
        return Vec::new();
    }
    let mut ports = Vec::new();
    let mut index = 0u32;
    while index < 128 {
        let mut devinfo: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        devinfo.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set, index, &raw mut devinfo) } == 0 {
            break;
        }
        index += 1;
        let mut id_buf = [0u16; 512];
        let mut req = 0u32;
        if unsafe {
            SetupDiGetDeviceInstanceIdW(
                set,
                &raw const devinfo,
                id_buf.as_mut_ptr(),
                id_buf.len() as u32,
                &raw mut req,
            )
        } == 0
        {
            continue;
        }
        let nul = id_buf.iter().position(|&c| c == 0).unwrap_or(id_buf.len());
        let instance_id = String::from_utf16_lossy(&id_buf[..nul]);
        let upper = instance_id.trim().to_ascii_uppercase();
        if !upper.contains(&vid_pid_tag) {
            continue;
        }
        if let Some(req_mi) = required_iface
            && hid_interface_number(&upper).is_some_and(|mi| mi != req_mi)
        {
            continue;
        }
        let hkey: HKEY = unsafe {
            SetupDiOpenDevRegKey(
                set,
                &raw const devinfo,
                DICS_FLAG_GLOBAL,
                0,
                DIREG_DEV,
                WIN_KEY_READ,
            )
        };
        if hkey.is_null() || hkey as isize == -1 {
            continue;
        }
        let mut val_buf = [0u8; 128];
        let mut val_len = val_buf.len() as u32;
        let mut val_type = 0u32;
        let value_name = wide("PortName");
        let status = unsafe {
            WinRegQueryValueExW(
                hkey,
                value_name.as_ptr(),
                std::ptr::null_mut(),
                &raw mut val_type,
                val_buf.as_mut_ptr(),
                &raw mut val_len,
            )
        };
        unsafe { WinRegCloseKey(hkey) };
        if status == 0 && val_type == WIN_REG_SZ {
            let port_name = utf16_from_bytes(&val_buf[..(val_len as usize).min(val_buf.len())]);
            if let Some(dev_path) = parse_com_port_device_path(&port_name) {
                ports.push((instance_id, dev_path));
            }
        }
    }
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    ports
}

/// Opens a matched USB CDC serial port exclusively without blocking (`FILE_FLAG_OVERLAPPED`,
/// `share_mode = 0`, skipping immediately if in use) and configures `baud` 8N1.
pub(crate) fn open_usb_com_port(com_path: &str, baud: u32) -> Option<OwnedHandle> {
    let path_w = wide(com_path);
    let raw_handle = unsafe {
        CreateFileW(
            path_w.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            0,
        )
    };
    let handle = OwnedHandle::new(raw_handle)?;
    let mut dcb: Win32Dcb = unsafe { std::mem::zeroed() };
    dcb.dcb_length = size_of::<Win32Dcb>() as u32;
    if unsafe { GetCommState(handle.raw(), &raw mut dcb) } == 0 {
        return None;
    }
    dcb.baud_rate = baud;
    dcb.byte_size = 8;
    dcb.parity = 0; // NOPARITY
    dcb.stop_bits = 0; // ONESTOPBIT
    // fBinary=1, DTR_CONTROL_ENABLE (0x10), RTS_CONTROL_ENABLE (0x1000), no flow control.
    dcb.flags = 0x0001 | 0x0010 | 0x1000;
    if unsafe { SetCommState(handle.raw(), &raw const dcb) } == 0 {
        return None;
    }
    let timeouts = Win32CommTimeouts {
        read_interval_timeout: 50,
        read_total_timeout_multiplier: 0,
        read_total_timeout_constant: 150,
        write_total_timeout_multiplier: 0,
        write_total_timeout_constant: 150,
    };
    if unsafe { SetCommTimeouts(handle.raw(), &raw const timeouts) } == 0 {
        return None;
    }
    // PURGE_TXABORT | PURGE_RXABORT | PURGE_TXCLEAR | PURGE_RXCLEAR
    unsafe { PurgeComm(handle.raw(), 0x000F) };
    Some(handle)
}

fn probe_kraken_v3_pro_cdc(budget: &Budget, cancel: &AtomicBool, emit: &dyn Fn(WirelessReading)) {
    if budget.expired(cancel) || budget.remaining_ms() < 150 {
        return;
    }
    let ports = find_usb_com_ports(RAZER_AUDIO_VID, RAZER_KRAKEN_V3_PRO_PID, Some(4));
    if ports.is_empty() || is_razer_synapse_running() {
        return;
    }
    let req = build_kraken_v3_pro_request();
    for (instance_id, com_path) in ports {
        if budget.expired(cancel) || budget.remaining_ms() < 150 {
            break;
        }
        let Some(handle) = open_usb_com_port(&com_path, 9600) else {
            continue;
        };

        let write_ms = budget.remaining_ms().min(150);
        if overlapped_io(&handle, true, write_ms, &req, None).is_none_or(|n| n == 0) {
            continue;
        }
        let read_deadline =
            Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(700)));
        let mut acc = Vec::with_capacity(128);
        let mut chunk = [0u8; 64];
        while Instant::now() < read_deadline && !budget.expired(cancel) && acc.len() < 512 {
            let slice_ms = read_deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(180) as u32;
            if slice_ms < 25 {
                break;
            }
            if let Some(n) = overlapped_io(&handle, false, slice_ms, &[], Some(&mut chunk))
                && n > 0
            {
                acc.extend_from_slice(&chunk[..n]);
                if let Some((level, charging)) = parse_kraken_v3_pro_stream(&acc) {
                    let id = build_device_id(
                        "razer",
                        RAZER_AUDIO_VID,
                        RAZER_KRAKEN_V3_PRO_PID,
                        "",
                        &instance_id,
                    );
                    emit(reading_with_meta(
                        id,
                        "Razer Kraken V3 Pro".to_owned(),
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::RazerHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                    return;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Live HID Sub-Family Probers
// ---------------------------------------------------------------------------

fn probe_mtk_standard(
    d: &HidDevice,
    profile: RazerAudioProfile,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    let session = HidSession::open(&d.path, false)?;
    let out_len = usize::from(d.output_len).max(64);
    let in_len = usize::from(d.input_len).max(64);
    drain_input_reports(&session, in_len);

    let domain = match profile.link {
        RazerAudioLink::Wired => 0x00,
        RazerAudioLink::Receiver => 0x80,
    };
    let strict_bool_charging = profile.charging_mode == RazerChargingMode::StrictBool;
    let seq = 0x01u8;
    let req = build_razer_mtk_request(seq, domain, 0x21, out_len);
    let mut resp = vec![0u8; in_len];
    let bat_ms = budget.remaining_ms().min(350);
    if bat_ms < 40 {
        return None;
    }
    let bytes = session.transact_bounded(
        &req,
        &mut resp,
        bat_ms,
        16,
        |pkt| parse_razer_mtk_reply(pkt, seq, domain, 0x21, strict_bool_charging).is_some(),
        cancel,
    )?;
    let level = parse_razer_mtk_reply(&resp[..bytes], seq, domain, 0x21, strict_bool_charging)?;

    let mut charging = false;
    if profile.charging_mode != RazerChargingMode::Unsupported && !budget.expired(cancel) {
        if strict_bool_charging && !sleep_cancellable(20, cancel, budget) {
            return Some((level, false));
        }
        let chg_seq = (seq + 1) & 0x1F;
        let chg_req = build_razer_mtk_request(chg_seq, domain, 0x2A, out_len);
        let mut chg_resp = vec![0u8; in_len];
        let chg_ms = budget.remaining_ms().min(200);
        if chg_ms >= 40
            && let Some(n) = session.transact_bounded(
                &chg_req,
                &mut chg_resp,
                chg_ms,
                12,
                |pkt| {
                    parse_razer_mtk_reply(pkt, chg_seq, domain, 0x2A, strict_bool_charging)
                        .is_some()
                },
                cancel,
            )
            && let Some(raw_chg) =
                parse_razer_mtk_reply(&chg_resp[..n], chg_seq, domain, 0x2A, strict_bool_charging)
        {
            charging = raw_chg != 0;
        }
    }
    Some((level, charging))
}

fn probe_barracuda_x_chroma(
    d: &HidDevice,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    let session = HidSession::open(&d.path, false)?;
    let out_len = usize::from(d.output_len).max(64);
    let in_len = usize::from(d.input_len).max(64);
    drain_input_reports(&session, in_len);

    let req = build_razer_mtk_request(0x00, 0x80, 0x21, out_len);
    let mut resp = vec![0u8; in_len];
    let bat_ms = budget.remaining_ms().min(650);
    if bat_ms < 40 {
        return None;
    }
    let bytes = session.transact_bounded(
        &req,
        &mut resp,
        bat_ms,
        16,
        |pkt| parse_barracuda_x_chroma_reply(pkt, 0x21).is_some(),
        cancel,
    )?;
    let level = parse_barracuda_x_chroma_reply(&resp[..bytes], 0x21)?;

    let mut charging = false;
    let chg_ms = budget.remaining_ms().min(250);
    if chg_ms >= 40 && !budget.expired(cancel) {
        let chg_req = build_razer_mtk_request(0x00, 0x80, 0x2A, out_len);
        let mut chg_resp = vec![0u8; in_len];
        if let Some(n) = session.transact_bounded(
            &chg_req,
            &mut chg_resp,
            chg_ms,
            12,
            |pkt| parse_barracuda_x_chroma_reply(pkt, 0x2A).is_some(),
            cancel,
        ) && let Some(raw_chg) = parse_barracuda_x_chroma_reply(&chg_resp[..n], 0x2A)
        {
            charging = raw_chg != 0;
        }
    }
    Some((level, charging))
}

fn drain_blackshark_v3_events(
    session: &HidSession,
    in_len: usize,
    listen_ms: u32,
    tracker: &mut BlackSharkV3Tracker,
    budget: &Budget,
    cancel: &AtomicBool,
) -> bool {
    let mut got_battery = false;
    let mut buf = vec![0u8; in_len];
    let deadline = Instant::now() + Duration::from_millis(u64::from(listen_ms));
    for _ in 0..32 {
        if budget.expired(cancel) || Instant::now() >= deadline {
            break;
        }
        let rem = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(100) as u32;
        let Some(n) = session.read_report(&mut buf, rem.max(20)) else {
            break;
        };
        if let Some(ev) = parse_blackshark_v3_event(&buf[..n]) {
            if matches!(ev, BlackSharkV3Event::Battery(_)) {
                got_battery = true;
            }
            tracker.apply_event(ev, Instant::now());
        }
    }
    got_battery
}

fn probe_blackshark_v3(
    d: &HidDevice,
    logical_id: &str,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    let out_len = usize::from(d.output_len).max(64);
    let in_len = usize::from(d.input_len).max(64);

    // Take session state out of the global map while performing bounded I/O so the mutex is
    // never held across blocking HID operations.
    let mut state = {
        let mut map = BLACKSHARK_V3_STATES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let taken = map.remove(logical_id);
        drop(map);
        taken
    }
    .unwrap_or_else(|| BlackSharkV3SessionState {
        path: d.path.clone(),
        session: None,
        tracker: BlackSharkV3Tracker::new(),
    });

    if state.path != d.path || state.session.is_none() {
        state.path.clone_from(&d.path);
        state.session = HidSession::open(&d.path, false);
    }

    let mut output = None;
    if let Some(session) = state.session.as_ref() {
        // Always drain buffered unsolicited push reports first.
        drain_blackshark_v3_events(session, in_len, 40, &mut state.tracker, budget, cancel);

        let now = Instant::now();
        if state.tracker.should_active_query(now) && !budget.expired(cancel) {
            let mut got_battery = false;
            for attempt in 0..3u8 {
                if attempt > 0 && !sleep_cancellable(250, cancel, budget) {
                    break;
                }
                if budget.expired(cancel) || budget.remaining_ms() < 80 {
                    break;
                }
                if !state.tracker.woke_once {
                    for (seq, cmd) in [(0x01u8, 0x02u8), (0x02u8, 0x2Au8)] {
                        let req = build_razer_mtk_request(seq, 0x00, cmd, out_len);
                        let _ = session.write_report(&req, budget.remaining_ms().min(80));
                        if drain_blackshark_v3_events(
                            session,
                            in_len,
                            budget.remaining_ms().min(50),
                            &mut state.tracker,
                            budget,
                            cancel,
                        ) {
                            got_battery = true;
                        }
                    }
                }
                let chg_req = build_razer_mtk_request(0x03, 0x80, 0x2A, out_len);
                let _ = session.write_report(&chg_req, budget.remaining_ms().min(80));
                if drain_blackshark_v3_events(
                    session,
                    in_len,
                    budget.remaining_ms().min(50),
                    &mut state.tracker,
                    budget,
                    cancel,
                ) {
                    got_battery = true;
                }
                let bat_req = build_razer_mtk_request(0x04, 0x80, 0x21, out_len);
                let _ = session.write_report(&bat_req, budget.remaining_ms().min(80));
                if drain_blackshark_v3_events(
                    session,
                    in_len,
                    budget.remaining_ms().min(300),
                    &mut state.tracker,
                    budget,
                    cancel,
                ) {
                    got_battery = true;
                }
                if got_battery {
                    break;
                }
            }
            state
                .tracker
                .record_query_attempt(Instant::now(), got_battery);
        }

        if let Some(level) = state.tracker.level {
            output = Some((level, state.tracker.charging));
        }
    }

    let mut map = BLACKSHARK_V3_STATES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if map.len() < 8 {
        map.insert(logical_id.to_owned(), state);
    }
    drop(map);
    output
}

fn query_feature07_cmd(
    session: &HidSession,
    tid: u8,
    cmd: u8,
    feat_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<u8> {
    let req = build_razer_feature07_request(tid, cmd, feat_len);
    if !session.set_feature(&req) {
        return None;
    }
    if !sleep_cancellable(55, cancel, budget) {
        return None;
    }
    let mut resp = vec![0u8; feat_len];
    for attempt in 0..4u8 {
        if attempt > 0 && !sleep_cancellable(15, cancel, budget) {
            break;
        }
        resp.fill(0);
        resp[0] = 0x07;
        if session.get_feature(&mut resp)
            && let Some(val) = parse_razer_feature07_reply(&resp, tid, cmd)
        {
            return Some(val);
        }
    }
    None
}

fn probe_feature07(
    d: &HidDevice,
    logical_id: &str,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    let now = Instant::now();
    let cached = {
        let map = RAZER_V3X_STATES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = map.get(logical_id).cloned();
        drop(map);
        entry
    };
    if let Some(state) = &cached
        && now.saturating_duration_since(state.last_query_at) < RAZER_V3X_MIN_QUERY_INTERVAL
    {
        return state.reading;
    }

    let session = HidSession::open(&d.path, true)?;
    let feat_len = usize::from(d.feature_len).max(64);
    let tid_bat = cached.as_ref().map_or(0x03u8, |s| s.next_tid);
    let tid_chg = tid_bat.wrapping_add(1).max(1);
    let next_tid = tid_chg.wrapping_add(1).max(1);

    let level = query_feature07_cmd(&session, tid_bat, 0x80, feat_len, budget, cancel);
    let reading = level.map(|lvl| {
        let charging = !budget.expired(cancel)
            && query_feature07_cmd(&session, tid_chg, 0x84, feat_len, budget, cancel)
                .is_some_and(|v| v != 0);
        (lvl, charging)
    });

    let mut map = RAZER_V3X_STATES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if map.len() < 16 {
        map.insert(
            logical_id.to_owned(),
            Feature07CachedState {
                last_query_at: Instant::now(),
                next_tid,
                reading,
            },
        );
    }
    drop(map);
    reading
}

fn query_hammerhead_cmd(
    session: &HidSession,
    tid: u8,
    cmd: [u8; 2],
    args: &[u8],
    feat_len: usize,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<Vec<u8>> {
    let req = build_razer_hammerhead_request(tid, cmd, args, feat_len);
    let mut resp = vec![0u8; feat_len];
    // Resend up to 3 times only when a valid foreign reply from other software collides.
    for _send_attempt in 0..3u8 {
        if budget.expired(cancel) {
            return None;
        }
        if !session.set_feature(&req) {
            return None;
        }
        if !sleep_cancellable(110, cancel, budget) {
            return None;
        }
        let mut saw_foreign = false;
        for read_attempt in 0..3u8 {
            if read_attempt > 0 && !sleep_cancellable(20, cancel, budget) {
                return None;
            }
            resp.fill(0);
            resp[0] = 0x02;
            if !session.get_feature(&mut resp) {
                continue;
            }
            match classify_razer_hammerhead_reply(&resp, tid, cmd) {
                HammerheadReply::Matched(payload) => return Some(payload.to_vec()),
                HammerheadReply::ForeignValid => {
                    saw_foreign = true;
                    break;
                }
                HammerheadReply::NotReady => {}
            }
        }
        if !saw_foreign {
            return None;
        }
    }
    None
}

fn probe_hammerhead_v3x(
    d: &HidDevice,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(Option<u8>, Option<u8>)> {
    let session = HidSession::open(&d.path, true)?;
    let feat_len = usize::from(d.feature_len).max(64);
    let link_payload = query_hammerhead_cmd(
        &session,
        0x02,
        [0x18, 0x9A],
        &[0x01],
        feat_len,
        budget,
        cancel,
    )?;
    let mask = parse_razer_hammerhead_link(&link_payload)?;
    let level_payload =
        query_hammerhead_cmd(&session, 0x03, [0x07, 0x80], &[], feat_len, budget, cancel)?;
    let (left, right) = parse_razer_hammerhead_levels(&level_payload, mask);
    (left.is_some() || right.is_some()).then_some((left, right))
}

fn probe_avnera_feature_ff(
    d: &HidDevice,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<RazerAvneraReply> {
    let session = HidSession::open(&d.path, true)?;
    let feat_len = usize::from(d.feature_len).max(64);
    let req = build_razer_avnera_request(feat_len);
    if !session.set_feature(&req) {
        return None;
    }
    let mut resp = vec![0u8; feat_len];
    for _ in 0..5u8 {
        if !sleep_cancellable(100, cancel, budget) {
            return None;
        }
        resp.fill(0);
        resp[0] = 0xFF;
        if !session.get_feature(&mut resp) {
            return None;
        }
        let reply = if d.pid == RAZER_NARI_ULTIMATE_PID {
            parse_razer_nari_ultimate_reply(&resp)
        } else {
            parse_razer_avnera_reply(&resp)
        };
        match reply {
            RazerAvneraReply::Stale => {}
            outcome @ (RazerAvneraReply::Fresh { .. } | RazerAvneraReply::Offline) => {
                return Some(outcome);
            }
            RazerAvneraReply::Invalid => return None,
        }
    }
    Some(RazerAvneraReply::Offline)
}

/// Drops cached BlackShark V3 / V3 X persistent handles and rate-limit state.
pub fn clear_razer_audio_state() {
    if let Some(lock) = BLACKSHARK_V3_STATES.get() {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
    if let Some(lock) = RAZER_V3X_STATES.get() {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

fn prune_disconnected_v3_sessions(devices: &[HidDevice]) {
    let Some(lock) = BLACKSHARK_V3_STATES.get() else {
        return;
    };
    let live_paths: HashSet<&str> = devices
        .iter()
        .filter(|d| d.vid == RAZER_AUDIO_VID)
        .map(|d| d.path.as_str())
        .collect();
    let mut map = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.retain(|_, state| live_paths.contains(state.path.as_str()));
    drop(map);
}

pub fn probe_razer_audio_with_emit(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    let budget = Budget::new(950);
    probe_razer_audio_with_budget(devices, &budget, cancel, emit);
}

pub(crate) fn probe_razer_audio_with_budget(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    prune_disconnected_v3_sessions(devices);
    let mut seen: HashSet<String> = HashSet::new();

    for (d, profile) in razer_audio_select_candidates(devices) {
        if budget.expired(cancel) {
            break;
        }
        let logical_id = razer_audio_logical_id(d, profile);
        if seen.contains(&logical_id) {
            continue;
        }
        let name = razer_audio_display_name(d, profile);
        match profile.protocol {
            RazerAudioProtocol::MtkStandard => {
                if let Some((level, charging)) = probe_mtk_standard(d, profile, budget, cancel) {
                    seen.insert(logical_id.clone());
                    emit(reading_with_meta(
                        logical_id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::RazerHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            RazerAudioProtocol::BarracudaXChroma => {
                if let Some((level, charging)) = probe_barracuda_x_chroma(d, budget, cancel) {
                    seen.insert(logical_id.clone());
                    emit(reading_with_meta(
                        logical_id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::RazerHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            RazerAudioProtocol::BlackSharkV3 => {
                if let Some((level, charging)) = probe_blackshark_v3(d, &logical_id, budget, cancel)
                {
                    seen.insert(logical_id.clone());
                    emit(reading_with_meta(
                        logical_id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::RazerHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            RazerAudioProtocol::Feature07 => {
                if let Some((level, charging)) = probe_feature07(d, &logical_id, budget, cancel) {
                    seen.insert(logical_id.clone());
                    emit(reading_with_meta(
                        logical_id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::RazerHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            RazerAudioProtocol::HammerheadV3X => {
                if let Some((left, right)) = probe_hammerhead_v3x(d, budget, cancel) {
                    seen.insert(logical_id.clone());
                    if let Some(lvl) = left {
                        emit(reading_with_meta(
                            logical_id.clone(),
                            format!("{name} (L)"),
                            percent_01(i32::from(lvl)),
                            true,
                            false,
                            BatterySource::RazerHid,
                            WirelessDeviceKind::Headphones,
                            None,
                        ));
                    }
                    if let Some(lvl) = right {
                        emit(reading_with_meta(
                            format!("{logical_id}#2"),
                            format!("{name} (R)"),
                            percent_01(i32::from(lvl)),
                            true,
                            false,
                            BatterySource::RazerHid,
                            WirelessDeviceKind::Headphones,
                            None,
                        ));
                    }
                }
            }
            RazerAudioProtocol::AvneraFeatureFf => {
                match probe_avnera_feature_ff(d, budget, cancel) {
                    Some(RazerAvneraReply::Fresh {
                        level, charging, ..
                    }) => {
                        seen.insert(logical_id.clone());
                        let mut row = reading_with_meta(
                            logical_id,
                            name,
                            level.map_or(-1.0, |v| percent_01(i32::from(v))),
                            true,
                            charging,
                            BatterySource::RazerHid,
                            WirelessDeviceKind::Headphones,
                            None,
                        );
                        if level.is_none() {
                            row.level_01 = -1.0;
                        }
                        emit(row);
                    }
                    Some(RazerAvneraReply::Offline) => {
                        seen.insert(logical_id);
                    }
                    Some(RazerAvneraReply::Stale | RazerAvneraReply::Invalid) | None => {}
                }
            }
            RazerAudioProtocol::KrakenV3ProCdc => {}
        }
    }

    // Kraken V3 Pro (052C) uses a CDC serial COM port rather than HID; probe only when
    // budget remains and no Synapse process owns the port.
    probe_kraken_v3_pro_cdc(budget, cancel, emit);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_hid(
        pid: u16,
        path: &str,
        usage_page: u16,
        usage: u16,
        in_len: u16,
        out_len: u16,
        feat_len: u16,
    ) -> HidDevice {
        HidDevice {
            path: path.to_owned(),
            vid: RAZER_AUDIO_VID,
            pid,
            usage_page,
            usage,
            input_len: in_len,
            output_len: out_len,
            feature_len: feat_len,
            product: String::new(),
            serial: String::new(),
            container: "{11111111-1111-1111-1111-111111111111}".to_owned(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn razer_audio_collection_filters_cover_all_26_pids_and_reject_deferred_or_unlisted() {
        assert_eq!(RAZER_AUDIO_PROFILES.len(), 26);
        // All 10 deferred Airoha PIDs + cable 052E + unlisted Razer mouse PID must be rejected.
        for pid in [
            0x1014u16, 0x054E, 0x0550, 0x0552, 0x053A, 0x053C, 0x0555, 0x0556, 0x0583, 0x0A49,
            0x052E, 0x0098, 0x101E,
        ] {
            assert!(!is_razer_audio_pid(pid), "PID {pid:04X} must not be listed");
            let dev = mk_hid(pid, r"\\?\hid#vid_1532&mi_00", 0xFF14, 0x0001, 64, 64, 64);
            assert_eq!(razer_audio_collection_match(&dev), Err("unlisted_pid"));
        }

        // Kraken V4 Pro (0568) prefers FF14 over FF00 regardless of order and falls back to FF00.
        let ff00 = mk_hid(
            0x0568,
            r"\\?\hid#vid_1532&pid_0568&mi_03",
            0xFF00,
            1,
            64,
            64,
            0,
        );
        let ff14 = mk_hid(
            0x0568,
            r"\\?\hid#vid_1532&pid_0568&mi_04",
            0xFF14,
            1,
            64,
            64,
            0,
        );
        let pair_a = [ff00.clone(), ff14.clone()];
        let pair_b = [ff14, ff00.clone()];
        assert_eq!(
            razer_audio_select_candidates(&pair_a)[0].0.usage_page,
            0xFF14
        );
        assert_eq!(
            razer_audio_select_candidates(&pair_b)[0].0.usage_page,
            0xFF14
        );
        let single_ff00 = [ff00];
        assert_eq!(
            razer_audio_select_candidates(&single_ff00)[0].0.usage_page,
            0xFF00
        );

        // BlackShark V2 HyperSpeed (0565) does NOT allow FF00 fallback.
        let bs2_ff00 = mk_hid(
            0x0565,
            r"\\?\hid#vid_1532&pid_0565&mi_03",
            0xFF00,
            1,
            64,
            64,
            0,
        );
        assert_eq!(
            razer_audio_collection_match(&bs2_ff00),
            Err("usage_page_or_usage")
        );

        // Barracuda X Chroma (0574) requires interface 3 + FF14:0001.
        let chroma_mi2 = mk_hid(
            0x0574,
            r"\\?\hid#vid_1532&pid_0574&mi_02",
            0xFF14,
            1,
            64,
            64,
            0,
        );
        let chroma_mi3 = mk_hid(
            0x0574,
            r"\\?\hid#vid_1532&pid_0574&mi_03",
            0xFF14,
            1,
            64,
            64,
            0,
        );
        assert_eq!(razer_audio_collection_match(&chroma_mi2), Err("interface"));
        assert!(razer_audio_collection_match(&chroma_mi3).is_ok());

        // BlackShark V3 X (057D) & Hammerhead V3 X (0A64) require iface 0 + FF82:0001 + 64B feature.
        let v3x_mi1 = mk_hid(
            0x057D,
            r"\\?\hid#vid_1532&pid_057d&mi_01",
            0xFF82,
            1,
            0,
            0,
            64,
        );
        let v3x_mi0 = mk_hid(
            0x057D,
            r"\\?\hid#vid_1532&pid_057d&mi_00",
            0xFF82,
            1,
            0,
            0,
            64,
        );
        let v3x_badlen = mk_hid(
            0x057D,
            r"\\?\hid#vid_1532&pid_057d&mi_00",
            0xFF82,
            1,
            0,
            0,
            90,
        );
        assert_eq!(razer_audio_collection_match(&v3x_mi1), Err("interface"));
        assert!(razer_audio_collection_match(&v3x_mi0).is_ok());
        assert_eq!(
            razer_audio_collection_match(&v3x_badlen),
            Err("report_length")
        );

        // Nari (051C) prefers interface 5 over interface 3 on FF00:0001.
        let nari_mi3 = mk_hid(
            0x051C,
            r"\\?\hid#vid_1532&pid_051c&mi_03",
            0xFF00,
            1,
            0,
            0,
            64,
        );
        let nari_mi5 = mk_hid(
            0x051C,
            r"\\?\hid#vid_1532&pid_051c&mi_05",
            0xFF00,
            1,
            0,
            0,
            64,
        );
        let nari_pair = [nari_mi3, nari_mi5];
        assert_eq!(
            hid_interface_number(&razer_audio_select_candidates(&nari_pair)[0].0.path),
            Some(5)
        );

        // Barracuda X 2021 (0536) is skipped when Barracuda X 2022 receiver (0552) is present.
        let barracuda_2021 = mk_hid(
            0x0536,
            r"\\?\hid#vid_1532&pid_0536&mi_03",
            0xFF00,
            1,
            0,
            0,
            64,
        );
        let barracuda_2022 = mk_hid(
            0x0552,
            r"\\?\hid#vid_1532&pid_0552&mi_03",
            0xFF00,
            1,
            0,
            0,
            64,
        );
        let alone = [barracuda_2021.clone()];
        let both = [barracuda_2021, barracuda_2022];
        assert_eq!(razer_audio_select_candidates(&alone).len(), 1);
        assert_eq!(razer_audio_select_candidates(&both).len(), 0);

        // Kraken V3 Pro (052C) never probes HID collections.
        let kv3p = mk_hid(
            0x052C,
            r"\\?\hid#vid_1532&pid_052c&mi_03",
            0xFF00,
            1,
            64,
            64,
            64,
        );
        assert_eq!(
            razer_audio_collection_match(&kv3p),
            Err("cdc_serial_transport")
        );
    }

    #[test]
    fn razer_mtk_and_barracuda_chroma_test_vectors_and_edge_cases() {
        // Spec test vector: seq=0, domain=0x80, cmd=0x21 -> [62] = 0xC7.
        let req = build_razer_mtk_request(0, 0x80, 0x21, 64);
        assert_eq!(req[0], 0x02);
        assert_eq!(req[2], 0x60);
        assert_eq!(req[6], 0x04);
        assert_eq!(req[9], 0x80);
        assert_eq!(req[10], 0x21);
        assert_eq!(req[62], 0xC7);
        // Request echo must be rejected by both parsers.
        assert_eq!(parse_razer_mtk_reply(&req, 0, 0x80, 0x21, false), None);
        assert_eq!(parse_barracuda_x_chroma_reply(&req, 0x21), None);

        // Spec reply vector (78% = 0x4E): XOR(0..62) = 0x0A, XOR(1..62) = 0x08.
        let mut reply_with_id_xor = vec![0u8; 64];
        reply_with_id_xor[..14].copy_from_slice(&[
            0x02, 0x02, 0x60, 0x00, 0x00, 0x00, 0x05, 0x00, 0x80, 0x80, 0x21, 0x01, 0x01, 0x4E,
        ]);
        reply_with_id_xor[62] = 0x0A;
        let mut reply_no_id_xor = reply_with_id_xor.clone();
        reply_no_id_xor[62] = 0x08;

        assert_eq!(
            parse_razer_mtk_reply(&reply_with_id_xor, 0, 0x80, 0x21, false),
            Some(78)
        );
        assert_eq!(
            parse_razer_mtk_reply(&reply_no_id_xor, 0, 0x80, 0x21, false),
            Some(78)
        );
        assert_eq!(
            parse_barracuda_x_chroma_reply(&reply_no_id_xor, 0x21),
            Some(78)
        );
        assert_eq!(
            parse_barracuda_x_chroma_reply(&reply_with_id_xor, 0x21),
            Some(78)
        );

        // USB cable domain 0x00 accepts p[8] == 0x80 as well as 0x00.
        assert_eq!(
            parse_razer_mtk_reply(&reply_with_id_xor, 0, 0x00, 0x21, true),
            Some(78)
        );

        // Boundary 0% and 100%, reject >100%, bad checksum, short frame, wrong seq/cmd.
        let mut zero = reply_with_id_xor.clone();
        zero[13] = 0;
        zero[62] = xor_bytes(&zero[..62]);
        assert_eq!(parse_razer_mtk_reply(&zero, 0, 0x80, 0x21, false), Some(0));

        let mut full = reply_with_id_xor.clone();
        full[13] = 100;
        full[62] = xor_bytes(&full[..62]);
        assert_eq!(
            parse_razer_mtk_reply(&full, 0, 0x80, 0x21, false),
            Some(100)
        );

        let mut over = reply_with_id_xor.clone();
        over[13] = 101;
        over[62] = xor_bytes(&over[..62]);
        assert_eq!(parse_razer_mtk_reply(&over, 0, 0x80, 0x21, false), None);
        assert_eq!(parse_barracuda_x_chroma_reply(&over, 0x21), None);

        let mut bad_crc = reply_with_id_xor.clone();
        bad_crc[62] ^= 0xFF;
        assert_eq!(parse_razer_mtk_reply(&bad_crc, 0, 0x80, 0x21, false), None);
        assert_eq!(parse_barracuda_x_chroma_reply(&bad_crc, 0x21), None);
        assert_eq!(
            parse_razer_mtk_reply(&reply_with_id_xor[..20], 0, 0x80, 0x21, false),
            None
        );
        assert_eq!(
            parse_razer_mtk_reply(&reply_with_id_xor, 1, 0x80, 0x21, false),
            None
        );
        assert_eq!(
            parse_razer_mtk_reply(&reply_with_id_xor, 0, 0x80, 0x2A, false),
            None
        );

        // Kraken strict 0|1 charging vs non-Kraken (>0) charging.
        let mut chg2 = reply_with_id_xor;
        chg2[10] = 0x2A;
        chg2[13] = 2;
        chg2[62] = xor_bytes(&chg2[..62]);
        assert_eq!(parse_razer_mtk_reply(&chg2, 0, 0x80, 0x2A, false), Some(2));
        assert_eq!(parse_razer_mtk_reply(&chg2, 0, 0x80, 0x2A, true), None);

        // Kraken V4 Pro USB (0567) does not query 0x2A.
        assert_eq!(
            razer_audio_profile(0x0567).unwrap().charging_mode,
            RazerChargingMode::Unsupported
        );
        assert_eq!(
            razer_audio_profile(0x0568).unwrap().charging_mode,
            RazerChargingMode::StrictBool
        );
    }

    #[test]
    fn razer_blackshark_v3_events_rate_limit_and_key_dedup() {
        // Unsolicited push battery (r[11]=0x02) and query reply (r[11]=0x01) both parse.
        let mut push_bat = vec![0u8; 64];
        push_bat[0] = 0x02;
        push_bat[10] = 0x21;
        push_bat[11] = 0x02;
        push_bat[12] = 0x01;
        push_bat[13] = 84;
        push_bat[62] = xor_bytes(&push_bat[..62]);
        assert_eq!(
            parse_blackshark_v3_event(&push_bat),
            Some(BlackSharkV3Event::Battery(84))
        );

        let mut push_chg = vec![0u8; 64];
        push_chg[0] = 0x02;
        push_chg[10] = 0x2A;
        push_chg[11] = 0x02;
        push_chg[12] = 0x01;
        push_chg[13] = 1;
        push_chg[62] = xor_bytes(&push_chg[..62]);
        assert_eq!(
            parse_blackshark_v3_event(&push_chg),
            Some(BlackSharkV3Event::Charging(true))
        );

        let mut push_link = vec![0u8; 64];
        push_link[0] = 0x02;
        push_link[10] = 0x20;
        push_link[11] = 0x02;
        push_link[12] = 0x01;
        push_link[13] = 1;
        push_link[62] = xor_bytes(&push_link[..62]);
        assert_eq!(
            parse_blackshark_v3_event(&push_link),
            Some(BlackSharkV3Event::Link(true))
        );

        // Request echo (r[11]=0, r[12]=0) and >100% battery are rejected.
        let req = build_razer_mtk_request(1, 0x80, 0x21, 64);
        assert_eq!(parse_blackshark_v3_event(&req), None);
        push_bat[13] = 101;
        push_bat[62] = xor_bytes(&push_bat[..62]);
        assert_eq!(parse_blackshark_v3_event(&push_bat), None);

        // Rate-limit state machine: startup allowed, <300s blocked, link-up waits 600ms, >=300s allowed.
        let t0 = Instant::now();
        let mut tracker = BlackSharkV3Tracker::new();
        assert!(tracker.should_active_query(t0));
        tracker.apply_event(BlackSharkV3Event::Battery(84), t0);
        tracker.record_query_attempt(t0, true);
        assert!(!tracker.should_active_query(t0 + Duration::from_secs(30)));
        assert!(!tracker.should_active_query(t0 + Duration::from_secs(299)));
        assert!(tracker.should_active_query(t0 + Duration::from_secs(300)));

        // Link-up triggers a query only after 600 ms.
        let t1 = t0 + Duration::from_secs(40);
        tracker.apply_event(BlackSharkV3Event::Link(true), t1);
        assert!(!tracker.should_active_query(t1 + Duration::from_millis(599)));
        assert!(tracker.should_active_query(t1 + Duration::from_millis(600)));

        // Link-down clears live battery.
        tracker.apply_event(BlackSharkV3Event::Link(false), t1 + Duration::from_secs(1));
        assert_eq!(tracker.level, None);

        // Cable/dongle pairs deduplicate onto the receiver logical PID.
        let rx = mk_hid(0x0A55, r"\\?\hid#vid_1532&pid_0a55", 0xFF14, 1, 64, 64, 0);
        let usb = mk_hid(0x0A4E, r"\\?\hid#vid_1532&pid_0a4e", 0xFF14, 1, 64, 64, 0);
        assert_eq!(
            razer_audio_logical_id(&rx, razer_audio_profile(0x0A55).unwrap()),
            razer_audio_logical_id(&usb, razer_audio_profile(0x0A4E).unwrap())
        );
    }

    #[test]
    fn razer_feature07_v3x_test_vectors_and_pc_vs_xbox_keys() {
        // Spec test vectors: tid=3, cmd=0x80 -> [62]=0x85; cmd=0x84 -> [62]=0x81.
        let bat_req = build_razer_feature07_request(0x03, 0x80, 64);
        assert_eq!(bat_req[0], 0x07);
        assert_eq!(bat_req[2], 0x03);
        assert_eq!(bat_req[6], 0x02);
        assert_eq!(bat_req[7], 0x07);
        assert_eq!(bat_req[8], 0x80);
        assert_eq!(bat_req[62], 0x85);

        let chg_req = build_razer_feature07_request(0x03, 0x84, 64);
        assert_eq!(chg_req[62], 0x81);

        // Request echo (r[1]=0x00) rejected.
        assert_eq!(parse_razer_feature07_reply(&bat_req, 0x03, 0x80), None);

        let mut bat_resp = bat_req;
        bat_resp[1] = 0x02;
        bat_resp[10] = 63;
        bat_resp[62] = xor_bytes(&bat_resp[3..=60]);
        assert_eq!(parse_razer_feature07_reply(&bat_resp, 0x03, 0x80), Some(63));
        assert_eq!(parse_razer_feature07_reply(&bat_resp, 0x04, 0x80), None);
        assert_eq!(parse_razer_feature07_reply(&bat_resp, 0x03, 0x84), None);

        // Boundary 0%, 100%, reject 101%.
        bat_resp[10] = 0;
        bat_resp[62] = xor_bytes(&bat_resp[3..=60]);
        assert_eq!(parse_razer_feature07_reply(&bat_resp, 0x03, 0x80), Some(0));
        bat_resp[10] = 100;
        bat_resp[62] = xor_bytes(&bat_resp[3..=60]);
        assert_eq!(
            parse_razer_feature07_reply(&bat_resp, 0x03, 0x80),
            Some(100)
        );
        bat_resp[10] = 101;
        bat_resp[62] = xor_bytes(&bat_resp[3..=60]);
        assert_eq!(parse_razer_feature07_reply(&bat_resp, 0x03, 0x80), None);

        // Charging reply 0|1 valid, 2 rejected.
        let mut chg_resp = chg_req;
        chg_resp[1] = 0x02;
        chg_resp[10] = 1;
        chg_resp[62] = xor_bytes(&chg_resp[3..=60]);
        assert_eq!(parse_razer_feature07_reply(&chg_resp, 0x03, 0x84), Some(1));
        chg_resp[10] = 2;
        chg_resp[62] = xor_bytes(&chg_resp[3..=60]);
        assert_eq!(parse_razer_feature07_reply(&chg_resp, 0x03, 0x84), None);

        // PC pair (057D/057C) shares logical key, distinct from Xbox (0A5B).
        let pc_rx = mk_hid(
            0x057D,
            r"\\?\hid#vid_1532&pid_057d&mi_00",
            0xFF82,
            1,
            0,
            0,
            64,
        );
        let pc_usb = mk_hid(
            0x057C,
            r"\\?\hid#vid_1532&pid_057c&mi_00",
            0xFF82,
            1,
            0,
            0,
            64,
        );
        let xbox = mk_hid(
            0x0A5B,
            r"\\?\hid#vid_1532&pid_0a5b&mi_00",
            0xFF82,
            1,
            0,
            0,
            64,
        );
        let id_pc_rx = razer_audio_logical_id(&pc_rx, razer_audio_profile(0x057D).unwrap());
        let id_pc_usb = razer_audio_logical_id(&pc_usb, razer_audio_profile(0x057C).unwrap());
        let id_xbox = razer_audio_logical_id(&xbox, razer_audio_profile(0x0A5B).unwrap());
        assert_eq!(id_pc_rx, id_pc_usb);
        assert_ne!(id_pc_rx, id_xbox);
    }

    #[test]
    fn razer_hammerhead_v3x_test_vectors_and_lr_parsing() {
        // Spec test vectors: link tid=2 [62]=0x82; battery tid=3 [62]=0x87.
        let link_req = build_razer_hammerhead_request(0x02, [0x18, 0x9A], &[0x01], 64);
        assert_eq!(link_req[0], 0x02);
        assert_eq!(link_req[2], 0x02);
        assert_eq!(link_req[6], 0x01);
        assert_eq!(link_req[7], 0x18);
        assert_eq!(link_req[8], 0x9A);
        assert_eq!(link_req[9], 0x01);
        assert_eq!(link_req[62], 0x82);

        let bat_req = build_razer_hammerhead_request(0x03, [0x07, 0x80], &[], 64);
        assert_eq!(bat_req[62], 0x87);

        // Request echo -> NotReady.
        assert_eq!(
            classify_razer_hammerhead_reply(&link_req, 0x02, [0x18, 0x9A]),
            HammerheadReply::NotReady
        );

        // Valid link reply with both buds linked (mask=0x03).
        let mut link_resp = vec![0u8; 64];
        link_resp[0] = 0x02;
        link_resp[1] = 0x02;
        link_resp[2] = 0x02;
        link_resp[6] = 0x03;
        link_resp[7] = 0x18;
        link_resp[8] = 0x9A;
        link_resp[9] = 0x01;
        link_resp[10] = 0x03;
        link_resp[62] = xor_bytes(&link_resp[3..62]);
        let HammerheadReply::Matched(lp) =
            classify_razer_hammerhead_reply(&link_resp, 0x02, [0x18, 0x9A])
        else {
            panic!("expected matched link reply");
        };
        assert_eq!(parse_razer_hammerhead_link(lp), Some(0x03));

        // Valid foreign reply (different tid/cmd) -> ForeignValid (triggers resend).
        assert_eq!(
            classify_razer_hammerhead_reply(&link_resp, 0x03, [0x07, 0x80]),
            HammerheadReply::ForeignValid
        );

        // Mask 0 (neither bud linked) -> offline (None).
        assert_eq!(parse_razer_hammerhead_link(&[0x01, 0x00, 0x00]), None);

        // L/R levels parsing with 0xFF unavailable and overall = min(active).
        assert_eq!(
            parse_razer_hammerhead_levels(&[85, 72], 0x03),
            (Some(85), Some(72))
        );
        assert_eq!(hammerhead_overall_level(Some(85), Some(72)), Some(72));
        assert_eq!(
            parse_razer_hammerhead_levels(&[85, 0xFF], 0x03),
            (Some(85), None)
        );
        assert_eq!(hammerhead_overall_level(Some(85), None), Some(85));
        assert_eq!(
            parse_razer_hammerhead_levels(&[85, 72], 0x02),
            (None, Some(72))
        );
    }

    #[test]
    fn razer_avnera_nari_test_vector_stale_offline_and_charging_omit() {
        let req = build_razer_avnera_request(64);
        assert_eq!(&req[..9], &AVNERA_REQ_HEADER);
        assert_eq!(parse_razer_avnera_reply(&req), RazerAvneraReply::Invalid);

        // Spec test vector: state=0x02 discharging, 0x0DE0 = 3552 mV, 0x1E = 30%.
        let mut fresh = vec![0u8; 64];
        fresh[..15].copy_from_slice(&[
            0xFF, 0x0F, 0x05, 0xFE, 0x12, 0x04, 0x1F, 0x08, 0x05, 0x03, 0x05, 0x02, 0x0D, 0xE0,
            0x1E,
        ]);
        assert_eq!(
            parse_razer_avnera_reply(&fresh),
            RazerAvneraReply::Fresh {
                level: Some(30),
                charging: false,
                mv: 3552,
            }
        );

        // Stale header triggers retry.
        let mut stale = vec![0u8; 64];
        stale[..9].copy_from_slice(&AVNERA_STALE_HEADER);
        assert_eq!(parse_razer_avnera_reply(&stale), RazerAvneraReply::Stale);

        // Charging (0x09) omits level (None) while keeping charging=true.
        let mut chg = fresh.clone();
        chg[11] = 0x09;
        assert_eq!(
            parse_razer_avnera_reply(&chg),
            RazerAvneraReply::Fresh {
                level: None,
                charging: true,
                mv: 3552,
            }
        );

        // Full (0x06) reports 100%, not charging.
        let mut full = fresh.clone();
        full[11] = 0x06;
        assert_eq!(
            parse_razer_avnera_reply(&full),
            RazerAvneraReply::Fresh {
                level: Some(100),
                charging: false,
                mv: 3552,
            }
        );

        // mv == 0 means headset is off.
        let mut off = fresh;
        off[12] = 0;
        off[13] = 0;
        assert_eq!(parse_razer_avnera_reply(&off), RazerAvneraReply::Offline);
        assert_eq!(
            parse_razer_avnera_reply(&[0xFF; 10]),
            RazerAvneraReply::Invalid
        );
    }

    #[test]
    fn razer_nari_ultimate_reads_its_state_from_byte_nine() {
        let reply = |state, level, mv: u16| {
            let mut raw = vec![0u8; 64];
            raw[..9].copy_from_slice(&AVNERA_FRESH_HEADER);
            // Byte 11 holds a value that the other Avnera headsets would read as a state.
            (raw[9], raw[11], raw[14]) = (state, 0x02, level);
            raw[12..14].copy_from_slice(&mv.to_be_bytes());
            parse_razer_nari_ultimate_reply(&raw)
        };
        let fresh = |level, charging| RazerAvneraReply::Fresh {
            level,
            charging,
            mv: 3800,
        };
        assert_eq!(reply(3, 55, 3800), fresh(Some(55), false));
        // A charging headset must not show its level as if it ran on battery.
        assert_eq!(reply(5, 55, 3800), fresh(None, true));
        assert_eq!(reply(6, 99, 3800), fresh(Some(100), false));
        for state in [0, 1, 2, 4, 7, 9, 0xFF] {
            assert_eq!(reply(state, 55, 3800), RazerAvneraReply::Invalid);
        }
        assert_eq!(reply(3, 0, 3800), RazerAvneraReply::Invalid);
        assert_eq!(reply(3, 101, 3800), RazerAvneraReply::Invalid);
        assert_eq!(reply(3, 55, 0), RazerAvneraReply::Offline);
        let mut stale = [0u8; 64];
        stale[..9].copy_from_slice(&AVNERA_STALE_HEADER);
        assert_eq!(
            parse_razer_nari_ultimate_reply(&stale),
            RazerAvneraReply::Stale
        );
    }

    #[test]
    fn razer_kraken_v3_pro_cdc_request_stream_synapse_and_port_guards() {
        let req = build_kraken_v3_pro_request();
        assert_eq!(req.len(), 28);
        assert_eq!(&req[..7], &[0x01, 0xF3, 0xFF, 0x18, 0x02, 0x20, 0x24]);
        assert!(req[7..].iter().all(|&b| b == 0));

        // Stream with leading noise + link events (04 FF 01 E8 / E9) + valid battery reply.
        let mut stream = vec![0x00, 0xAA, 0x04, 0xFF, 0x01, 0xE8, 0x04, 0xFF, 0x01, 0xE9];
        let mut pkt = vec![0u8; 31];
        pkt[..6].copy_from_slice(&[0x04, 0x0E, 0x1C, 0x01, 0xF3, 0xFF]);
        pkt[7..10].copy_from_slice(&[0x02, 0x20, 0x24]);
        pkt[10] = 0x04; // charging bit set
        pkt[13] = 70;
        stream.extend_from_slice(&pkt);
        assert_eq!(parse_kraken_v3_pro_stream(&stream), Some((70, true)));

        // Discharging + 0% boundary valid; >100% rejected; truncated stream rejected.
        pkt[10] = 0x00;
        pkt[13] = 0;
        assert_eq!(parse_kraken_v3_pro_stream(&pkt), Some((0, false)));
        pkt[13] = 101;
        assert_eq!(parse_kraken_v3_pro_stream(&pkt), None);
        assert_eq!(parse_kraken_v3_pro_stream(&pkt[..12]), None);

        // Synapse process guard.
        assert!(is_razer_synapse_process_name(
            r"C:\Program Files (x86)\Razer\Synapse3\Service\Razer Synapse Service.exe"
        ));
        assert!(is_razer_synapse_process_name("RazerSynapse.exe"));
        assert!(!is_razer_synapse_process_name(r"C:\Windows\explorer.exe"));

        // COM port validation and VID/PID/MI_04 instance matching.
        assert_eq!(
            parse_com_port_device_path("COM5"),
            Some(r"\\.\COM5".to_owned())
        );
        assert_eq!(
            parse_com_port_device_path("COM12"),
            Some(r"\\.\COM12".to_owned())
        );
        assert_eq!(parse_com_port_device_path("LPT1"), None);
        assert!(matches_kraken_v3_pro_com_instance(
            r"USB\VID_1532&PID_052C&MI_04\7&12345&0&0004"
        ));
        assert!(!matches_kraken_v3_pro_com_instance(
            r"USB\VID_1532&PID_052C&MI_03\7&12345&0&0003"
        ));
        assert!(!matches_kraken_v3_pro_com_instance(
            r"USB\VID_1532&PID_0565&MI_04\7&12345&0&0004"
        ));
    }
}
