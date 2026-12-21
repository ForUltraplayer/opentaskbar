#![allow(clippy::undocumented_unsafe_blocks)]
//! Xiberia (`VID 0x36F9`), HECATE G5 Max (`VID 0x35BB`), and Moondrop GM01 Pro (`VID 0x35D8`)
//! wireless headset battery readers.
//!
//! - Xiberia: `36F9:C001` (`55 65 01`), `36F9:F002` K06S (`55 65 00` ignoring bogus `55 65 00 64`,
//!   waiting for delayed `55 10 09 01 <lvl>` via persistent handle), `36F9:F001`/`F008`/`F016`
//!   (`55 65 00` primary + `55 10 01` fallback). No charging flag reported.
//! - HECATE G5 Max: `35BB:A211` USB cable (`E0 35 BB 01` -> `E0 35 BB 07`) and `35BB:A00B`
//!   receiver (`D0 35 BB 01` -> `D0 35 BB 0A`) on `0xFF02:0x0002`, omitting the optional `ED 01`
//!   wake command to prevent audio crackle. `35BB:A009` and `35BB:A209` are strictly deferred.
//! - Moondrop GM01 Pro (`35D8:0133`): interface 3 `0x000C:0x0001` Report `0x4B` (`4B 80 31`
//!   link + 50 ms + `4B 80 27` battery, rate-limited to `>= 60 s` to protect Windows idle timer).

use crate::wireless_battery::vendors::*;

pub const XIBERIA_VID: u16 = 0x36F9;
pub const HECATE_VID: u16 = 0x35BB;
pub const MOONDROP_VID: u16 = 0x35D8;

pub const HECATE_G5_MAX_RX_PID: u16 = 0xA00B;
pub const HECATE_G5_MAX_CABLE_PID: u16 = 0xA211;
pub const HECATE_DEFERRED_G2_RX_PID: u16 = 0xA009;
pub const HECATE_DEFERRED_G2_CABLE_PID: u16 = 0xA209;
pub const MOONDROP_GM01_PRO_PID: u16 = 0x0133;

const REPORT_LEN_64: usize = 64;
const MOONDROP_MIN_POLL_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XhmProtocol {
    XiberiaC001,
    XiberiaK06sF002,
    XiberiaT7T10,
    HecateG5MaxCable,
    HecateG5MaxRx,
    MoondropGm01Pro,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XhmAudioProfile {
    pub vid: u16,
    pub pid: u16,
    pub protocol: XhmProtocol,
    pub default_name: &'static str,
}

const XHM_PROFILES: &[XhmAudioProfile] = &[
    XhmAudioProfile {
        vid: XIBERIA_VID,
        pid: 0xC001,
        protocol: XhmProtocol::XiberiaC001,
        default_name: "Xiberia K03S",
    },
    XhmAudioProfile {
        vid: XIBERIA_VID,
        pid: 0xF001,
        protocol: XhmProtocol::XiberiaT7T10,
        default_name: "Xiberia T10",
    },
    XhmAudioProfile {
        vid: XIBERIA_VID,
        pid: 0xF002,
        protocol: XhmProtocol::XiberiaK06sF002,
        default_name: "Xiberia K06S",
    },
    XhmAudioProfile {
        vid: XIBERIA_VID,
        pid: 0xF008,
        protocol: XhmProtocol::XiberiaT7T10,
        default_name: "Xiberia T7",
    },
    XhmAudioProfile {
        vid: XIBERIA_VID,
        pid: 0xF016,
        protocol: XhmProtocol::XiberiaT7T10,
        default_name: "Xiberia K03S",
    },
    XhmAudioProfile {
        vid: HECATE_VID,
        pid: HECATE_G5_MAX_CABLE_PID,
        protocol: XhmProtocol::HecateG5MaxCable,
        default_name: "HECATE G5 Max Wireless",
    },
    XhmAudioProfile {
        vid: HECATE_VID,
        pid: HECATE_G5_MAX_RX_PID,
        protocol: XhmProtocol::HecateG5MaxRx,
        default_name: "HECATE G5 Max Wireless",
    },
    XhmAudioProfile {
        vid: MOONDROP_VID,
        pid: MOONDROP_GM01_PRO_PID,
        protocol: XhmProtocol::MoondropGm01Pro,
        default_name: "Moondrop GM01 Pro",
    },
];

pub fn xhm_audio_profile(vid: u16, pid: u16) -> Option<XhmAudioProfile> {
    if vid == HECATE_VID
        && matches!(
            pid,
            HECATE_DEFERRED_G2_RX_PID | HECATE_DEFERRED_G2_CABLE_PID
        )
    {
        return None;
    }
    XHM_PROFILES
        .iter()
        .copied()
        .find(|p| p.vid == vid && p.pid == pid)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XhmCollectionKind {
    XiberiaHid64,
    HecateFf02,
    MoondropControl,
    MoondropUsbCablePresence,
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn xhm_audio_collection_match(d: &HidDevice) -> Result<XhmCollectionKind, &'static str> {
    if d.vid == HECATE_VID
        && matches!(
            d.pid,
            HECATE_DEFERRED_G2_RX_PID | HECATE_DEFERRED_G2_CABLE_PID
        )
    {
        return Err("deferred_pid");
    }
    let Some(profile) = xhm_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    let mi = hid_interface_number(&d.path);
    match profile.protocol {
        XhmProtocol::XiberiaC001 => {
            if d.usage_page != 0xFF90 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len < 64 || d.output_len < 64 {
                return Err("report_length");
            }
            Ok(XhmCollectionKind::XiberiaHid64)
        }
        XhmProtocol::XiberiaK06sF002 | XhmProtocol::XiberiaT7T10 => {
            if !matches!(d.usage_page, 0xFF90 | 0xFF82 | 0xFF00) || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 64 || d.output_len != 64 {
                return Err("report_length");
            }
            Ok(XhmCollectionKind::XiberiaHid64)
        }
        XhmProtocol::HecateG5MaxCable | XhmProtocol::HecateG5MaxRx => {
            if mi.is_some_and(|n| n != 4) {
                return Err("interface");
            }
            if d.usage_page != 0xFF02 || d.usage != 0x0002 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 64 || d.output_len != 64 {
                return Err("report_length");
            }
            Ok(XhmCollectionKind::HecateFf02)
        }
        XhmProtocol::MoondropGm01Pro => {
            if mi.is_some_and(|n| n != 3) {
                return Err("interface");
            }
            if d.usage_page != 0x000C || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.output_len >= 4 && d.input_len >= 10 {
                return Ok(XhmCollectionKind::MoondropControl);
            }
            if !d.path.to_ascii_lowercase().contains("&col") {
                return Ok(XhmCollectionKind::MoondropUsbCablePresence);
            }
            Err("report_length")
        }
    }
}

pub fn xhm_diagnostic_label(kind: XhmCollectionKind) -> &'static str {
    match kind {
        XhmCollectionKind::XiberiaHid64 => "xiberia_hid64",
        XhmCollectionKind::HecateFf02 => "hecate_ff02_64",
        XhmCollectionKind::MoondropControl => "moondrop_4b_cc",
        XhmCollectionKind::MoondropUsbCablePresence => "moondrop_usb_cable",
    }
}

// ---------------------------------------------------------------------------
// 1. Xiberia pure builders & parsers
// ---------------------------------------------------------------------------

pub fn build_xiberia_request(b1: u8, b2: u8) -> [u8; REPORT_LEN_64] {
    let mut frame = [0u8; REPORT_LEN_64];
    frame[0] = 0x55;
    frame[1] = b1;
    frame[2] = b2;
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XiberiaC001Reply {
    Level(u8),
    Offline,
    Ignore,
}

pub fn parse_xiberia_c001_reply(raw: &[u8]) -> XiberiaC001Reply {
    if raw.len() < 4 || raw[0] != 0x55 || raw[1] != 0x65 {
        return XiberiaC001Reply::Ignore;
    }
    match raw[3] {
        0x1A => XiberiaC001Reply::Offline,
        0x02 if (1..=100).contains(&raw[2]) => XiberiaC001Reply::Level(raw[2]),
        0x04 if raw[2] == 100 => XiberiaC001Reply::Level(100),
        _ => XiberiaC001Reply::Ignore,
    }
}

/// K06S (`36F9:F002`): ignores bogus immediate `55 65 00 64` and accepts ONLY delayed
/// `55 10 09 01 <level 1..=100>`.
pub fn parse_xiberia_k06s_delayed_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() >= 5 && raw[..4] == [0x55, 0x10, 0x09, 0x01] && (1..=100).contains(&raw[4]) {
        return Some(raw[4]);
    }
    None
}

/// T7 / T10 / K03S (`F008`, `F001`, `F016`) primary `55 65 00` reply (`r[3] in 1..=100`).
pub fn parse_xiberia_t7_primary_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() >= 4 && raw[..3] == [0x55, 0x65, 0x00] && (1..=100).contains(&raw[3]) {
        return Some(raw[3]);
    }
    None
}

/// T10 / K03S (`F001`, `F016`) fallback `55 10 01` reply (`r[4] == 0x01` link, `r[7] & 0x7F <= 100`).
pub fn parse_xiberia_t10_fallback_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() >= 8 && raw[..3] == [0x55, 0x10, 0x01] && raw[4] == 0x01 {
        let level = raw[7] & 0x7F;
        if level <= 100 {
            return Some(level);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 2. HECATE G5 Max pure builders & parsers (no optional ED 01 wake)
// ---------------------------------------------------------------------------

pub fn build_hecate_g5_max_request(is_cable: bool) -> [u8; REPORT_LEN_64] {
    let mut frame = [0u8; REPORT_LEN_64];
    frame[0] = if is_cable { 0xE0 } else { 0xD0 };
    frame[1] = 0x35;
    frame[2] = 0xBB;
    frame[3] = 0x01;
    frame
}

/// Parses a HECATE G5 Max reply: cable uses `[E0 35 BB 07 00]`, receiver uses `[D0 35 BB 0A 00]`.
pub fn parse_hecate_g5_max_reply(raw: &[u8], is_cable: bool) -> Option<(u8, bool)> {
    let (expected_id, expected_tag) = if is_cable {
        (0xE0u8, 0x07u8)
    } else {
        (0xD0u8, 0x0Au8)
    };
    if raw.len() < 8
        || raw[0] != expected_id
        || raw[1] != 0x35
        || raw[2] != 0xBB
        || raw[3] != expected_tag
        || raw[4] != 0x00
        || raw[5] > 1
        || !(1..=100).contains(&raw[6])
    {
        return None;
    }
    Some((raw[6], raw[7] != 0))
}

// ---------------------------------------------------------------------------
// 3. Moondrop GM01 Pro (`35D8:0133`) pure builders & parsers
// ---------------------------------------------------------------------------

pub fn build_moondrop_read_request(cmd: u8) -> [u8; REPORT_LEN_64] {
    let mut frame = [0u8; REPORT_LEN_64];
    frame[0] = 0x4B;
    frame[1] = 0x80;
    frame[2] = cmd;
    frame
}

pub fn parse_moondrop_link_reply(raw: &[u8]) -> Option<bool> {
    if raw.len() >= 5 && raw[..3] == [0x4B, 0x80, 0x31] && raw[3] >= 1 {
        return Some(raw[4] != 0);
    }
    None
}

pub fn parse_moondrop_battery_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() >= 10
        && raw[..3] == [0x4B, 0x80, 0x27]
        && raw[3] >= 6
        && raw[8] != 0
        && raw[9] <= 100
    {
        return Some(raw[9]);
    }
    None
}

// ---------------------------------------------------------------------------
// Persistent state for K06S delayed reports & Moondrop 60 s idle protection
// ---------------------------------------------------------------------------

struct K06sState {
    path: String,
    session: Option<HidSession>,
    last_query_at: Option<Instant>,
    last_level: Option<(u8, Instant)>,
}

struct MoondropCachedState {
    last_query_at: Instant,
    level: Option<u8>,
}

static K06S_STATES: OnceLock<Mutex<HashMap<String, K06sState>>> = OnceLock::new();
static MOONDROP_STATES: OnceLock<Mutex<HashMap<String, MoondropCachedState>>> = OnceLock::new();

pub fn clear_xhm_audio_state() {
    if let Some(lock) = K06S_STATES.get() {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
    if let Some(lock) = MOONDROP_STATES.get() {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

fn prune_k06s_states(devices: &[HidDevice]) {
    let Some(lock) = K06S_STATES.get() else {
        return;
    };
    let live_paths: HashSet<&str> = devices
        .iter()
        .filter(|d| d.vid == XIBERIA_VID && d.pid == 0xF002)
        .map(|d| d.path.as_str())
        .collect();
    let mut map = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.retain(|_, st| live_paths.contains(st.path.as_str()));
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
    for _ in 0..8 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

fn display_name(d: &HidDevice, fallback: &str) -> String {
    let trimmed = d.product.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn probe_xiberia_c001(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> XiberiaC001Reply {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return XiberiaC001Reply::Ignore;
    }
    let Some(session) = HidSession::open(&d.path, false) else {
        return XiberiaC001Reply::Ignore;
    };
    drain_input_reports(&session, REPORT_LEN_64);
    let req = build_xiberia_request(0x65, 0x01);
    let mut resp = [0u8; REPORT_LEN_64];
    let wait_ms = budget.remaining_ms().min(450);
    if wait_ms < 40 {
        return XiberiaC001Reply::Ignore;
    }
    let Some(n) = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        16,
        |pkt| !matches!(parse_xiberia_c001_reply(pkt), XiberiaC001Reply::Ignore),
        cancel,
    ) else {
        return XiberiaC001Reply::Ignore;
    };
    parse_xiberia_c001_reply(&resp[..n])
}

fn probe_xiberia_k06s(d: &HidDevice, id: &str, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    let mut st = {
        let mut map = K06S_STATES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = map.remove(id);
        drop(map);
        entry.unwrap_or_else(|| K06sState {
            path: d.path.clone(),
            session: None,
            last_query_at: None,
            last_level: None,
        })
    };
    if st.path != d.path {
        st.path.clone_from(&d.path);
        st.session = None;
    }
    if st.session.is_none() {
        st.session = HidSession::open(&d.path, false);
    }

    let now = Instant::now();
    if let Some(session) = st.session.take() {
        let mut buf = [0u8; REPORT_LEN_64];
        // Drain any delayed `55 10 09 01` reports that arrived since the previous poll.
        for _ in 0..16u8 {
            if budget.expired(cancel) {
                break;
            }
            let Some(n) = session.read_report(&mut buf, 10) else {
                break;
            };
            if let Some(lvl) = parse_xiberia_k06s_delayed_reply(&buf[..n]) {
                st.last_level = Some((lvl, Instant::now()));
            }
        }
        // Send `55 65 00` at most every 12 s so the 6-9 s delayed report is not restarted early.
        let should_send = st
            .last_query_at
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(12));
        if should_send && !budget.expired(cancel) && budget.remaining_ms() >= 60 {
            let req = build_xiberia_request(0x65, 0x00);
            if session.write_report(&req, budget.remaining_ms().min(80)) {
                st.last_query_at = Some(Instant::now());
            }
        }
        st.session = Some(session);
    }

    let result = st
        .last_level
        .filter(|(_, ts)| now.saturating_duration_since(*ts) <= Duration::from_secs(300))
        .map(|(lvl, _)| lvl);

    let mut map = K06S_STATES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if map.len() < 8 {
        map.insert(id.to_owned(), st);
    }
    drop(map);
    result
}

fn probe_xiberia_t7_t10(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    drain_input_reports(&session, REPORT_LEN_64);
    let mut resp = [0u8; REPORT_LEN_64];

    // Primary 55 65 00
    let req1 = build_xiberia_request(0x65, 0x00);
    let wait1 = budget.remaining_ms().min(300);
    if wait1 >= 40
        && let Some(n) = session.transact_bounded(
            &req1,
            &mut resp,
            wait1,
            12,
            |pkt| parse_xiberia_t7_primary_reply(pkt).is_some(),
            cancel,
        )
        && let Some(lvl) = parse_xiberia_t7_primary_reply(&resp[..n])
    {
        return Some(lvl);
    }

    // Fallback 55 10 01 (T10 / K03S F016)
    if !budget.expired(cancel) && budget.remaining_ms() >= 60 {
        let req2 = build_xiberia_request(0x10, 0x01);
        let wait2 = budget.remaining_ms().min(300);
        if let Some(n) = session.transact_bounded(
            &req2,
            &mut resp,
            wait2,
            12,
            |pkt| parse_xiberia_t10_fallback_reply(pkt).is_some(),
            cancel,
        ) {
            return parse_xiberia_t10_fallback_reply(&resp[..n]);
        }
    }
    None
}

fn probe_hecate_g5_max(
    d: &HidDevice,
    is_cable: bool,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    drain_input_reports(&session, REPORT_LEN_64);
    let req = build_hecate_g5_max_request(is_cable);
    let mut resp = [0u8; REPORT_LEN_64];
    let wait_ms = budget.remaining_ms().min(450);
    if wait_ms < 40 {
        return None;
    }
    let n = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        16,
        |pkt| parse_hecate_g5_max_reply(pkt, is_cable).is_some(),
        cancel,
    )?;
    parse_hecate_g5_max_reply(&resp[..n], is_cable)
}

fn probe_moondrop_control(
    d: &HidDevice,
    id: &str,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<u8> {
    let now = Instant::now();
    {
        let map = MOONDROP_STATES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(st) = map.get(id)
            && now.saturating_duration_since(st.last_query_at) < MOONDROP_MIN_POLL_INTERVAL
        {
            let lvl = st.level;
            drop(map);
            return lvl;
        }
        drop(map);
    }

    if budget.expired(cancel) || budget.remaining_ms() < 160 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    drain_input_reports(&session, REPORT_LEN_64);
    let mut resp = [0u8; REPORT_LEN_64];

    let link_req = build_moondrop_read_request(0x31);
    let wait1 = budget.remaining_ms().min(300);
    if wait1 < 40 {
        return None;
    }
    let linked = session
        .transact_bounded(
            &link_req,
            &mut resp,
            wait1,
            12,
            |pkt| parse_moondrop_link_reply(pkt).is_some(),
            cancel,
        )
        .and_then(|n| parse_moondrop_link_reply(&resp[..n]))
        .unwrap_or(false);

    let level = if linked && sleep_cancellable(50, cancel, budget) && budget.remaining_ms() >= 60 {
        let bat_req = build_moondrop_read_request(0x27);
        let wait2 = budget.remaining_ms().min(300);
        session
            .transact_bounded(
                &bat_req,
                &mut resp,
                wait2,
                12,
                |pkt| parse_moondrop_battery_reply(pkt).is_some(),
                cancel,
            )
            .and_then(|n| parse_moondrop_battery_reply(&resp[..n]))
    } else {
        None
    };

    let mut map = MOONDROP_STATES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if map.len() < 8 {
        map.insert(
            id.to_owned(),
            MoondropCachedState {
                last_query_at: Instant::now(),
                level,
            },
        );
    }
    drop(map);
    level
}

/// Probes connected Xiberia, HECATE G5 Max, and Moondrop GM01 Pro headsets.
/// Zero I/O when absent or vendor-disabled; passive Moondrop USB cable presence stays
/// available in `listen_only`.
pub fn probe_xhm_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    prune_k06s_states(devices);
    if budget.expired(cancel) {
        return;
    }
    let mut candidates: Vec<(&HidDevice, XhmAudioProfile, XhmCollectionKind)> = devices
        .iter()
        .filter_map(|d| {
            let profile = xhm_audio_profile(d.vid, d.pid)?;
            let kind = xhm_audio_collection_match(d).ok()?;
            Some((d, profile, kind))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    // Poll HECATE cable (A211) before receiver (A00B), and Moondrop control before cable presence.
    candidates.sort_by_key(|(_, p, k)| match (p.protocol, k) {
        (XhmProtocol::HecateG5MaxCable, _) => 0u8,
        (XhmProtocol::HecateG5MaxRx, _) => 1u8,
        (XhmProtocol::MoondropGm01Pro, XhmCollectionKind::MoondropControl) => 0u8,
        (XhmProtocol::MoondropGm01Pro, XhmCollectionKind::MoondropUsbCablePresence) => 1u8,
        _ => 2u8,
    });

    let xiberia_disabled = policy.is_vid_disabled(XIBERIA_VID, "Xiberia");
    let hecate_disabled =
        policy.is_vid_disabled(HECATE_VID, "HECATE") || policy.has_disabled_token("edifier");
    let moondrop_disabled = policy.is_vid_disabled(MOONDROP_VID, "Moondrop");

    let mut resolved: HashSet<String> = HashSet::new();
    let mut has_moondrop_control = false;
    for (d, profile, kind) in &candidates {
        if profile.protocol == XhmProtocol::MoondropGm01Pro
            && *kind == XhmCollectionKind::MoondropControl
        {
            has_moondrop_control = true;
        }
        let _ = d;
    }

    for (d, profile, kind) in candidates {
        if budget.expired(cancel) {
            break;
        }
        match profile.protocol {
            XhmProtocol::XiberiaC001 | XhmProtocol::XiberiaK06sF002 | XhmProtocol::XiberiaT7T10 => {
                if policy.listen_only || xiberia_disabled {
                    continue;
                }
                let id = d.id("xiberia");
                if resolved.contains(&id) {
                    continue;
                }
                let lvl = match profile.protocol {
                    XhmProtocol::XiberiaC001 => match probe_xiberia_c001(d, budget, cancel) {
                        XiberiaC001Reply::Level(v) => Some(v),
                        XiberiaC001Reply::Offline => {
                            resolved.insert(id.clone());
                            None
                        }
                        XiberiaC001Reply::Ignore => None,
                    },
                    XhmProtocol::XiberiaK06sF002 => probe_xiberia_k06s(d, &id, budget, cancel),
                    XhmProtocol::XiberiaT7T10 => probe_xiberia_t7_t10(d, budget, cancel),
                    _ => None,
                };
                if let Some(level) = lvl {
                    resolved.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        display_name(d, profile.default_name),
                        percent_01(i32::from(level)),
                        true,
                        false,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            XhmProtocol::HecateG5MaxCable | XhmProtocol::HecateG5MaxRx => {
                if policy.listen_only || hecate_disabled {
                    continue;
                }
                let serial = d.serial.trim();
                let id = if serial.is_empty() {
                    format!("hecate:{HECATE_VID:04X}:{HECATE_G5_MAX_RX_PID:04X}:paired")
                } else {
                    build_device_id("hecate", HECATE_VID, HECATE_G5_MAX_RX_PID, serial, "")
                };
                if resolved.contains(&id) {
                    continue;
                }
                let is_cable = profile.protocol == XhmProtocol::HecateG5MaxCable;
                if let Some((level, charging)) = probe_hecate_g5_max(d, is_cable, budget, cancel) {
                    resolved.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        display_name(d, profile.default_name),
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            XhmProtocol::MoondropGm01Pro => {
                if moondrop_disabled {
                    continue;
                }
                let id = d.id("moondrop");
                if resolved.contains(&id) {
                    continue;
                }
                match kind {
                    XhmCollectionKind::MoondropControl => {
                        if policy.listen_only {
                            continue;
                        }
                        if let Some(level) = probe_moondrop_control(d, &id, budget, cancel) {
                            resolved.insert(id.clone());
                            emit(reading_with_meta(
                                id,
                                display_name(d, profile.default_name),
                                percent_01(i32::from(level)),
                                true,
                                false,
                                BatterySource::StandardHid,
                                WirelessDeviceKind::Headphones,
                                None,
                            ));
                        }
                    }
                    XhmCollectionKind::MoondropUsbCablePresence if !has_moondrop_control => {
                        resolved.insert(id.clone());
                        let mut row = reading_with_meta(
                            id,
                            display_name(d, profile.default_name),
                            -1.0,
                            true,
                            true,
                            BatterySource::StandardHid,
                            WirelessDeviceKind::Headphones,
                            None,
                        );
                        row.level_01 = -1.0;
                        emit(row);
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hid(
        vid: u16,
        pid: u16,
        page: u16,
        usage: u16,
        in_len: u16,
        out_len: u16,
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
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn xiberia_hecate_moondrop_gates_and_deferred_g2() {
        // HECATE G2 (A009 / A209) strictly deferred
        for pid in [HECATE_DEFERRED_G2_RX_PID, HECATE_DEFERRED_G2_CABLE_PID] {
            assert_eq!(xhm_audio_profile(HECATE_VID, pid), None);
            assert_eq!(
                xhm_audio_collection_match(&hid(
                    HECATE_VID,
                    pid,
                    0xFF02,
                    0x0002,
                    64,
                    64,
                    r"\\?\HID#VID_35BB&PID_A009&MI_04#1"
                )),
                Err("deferred_pid")
            );
        }

        // HECATE G5 Max: iface 4, FF02:0002, 64/64
        assert_eq!(
            xhm_audio_collection_match(&hid(
                HECATE_VID,
                HECATE_G5_MAX_RX_PID,
                0xFF02,
                0x0002,
                64,
                64,
                r"\\?\HID#VID_35BB&PID_A00B&MI_04#1"
            )),
            Ok(XhmCollectionKind::HecateFf02)
        );

        // Moondrop GM01 Pro: iface 3, 000C:0001 control vs plain USB cable presence
        assert_eq!(
            xhm_audio_collection_match(&hid(
                MOONDROP_VID,
                MOONDROP_GM01_PRO_PID,
                0x000C,
                0x0001,
                64,
                64,
                r"\\?\HID#VID_35D8&PID_0133&MI_03&COL02#1"
            )),
            Ok(XhmCollectionKind::MoondropControl)
        );
        assert_eq!(
            xhm_audio_collection_match(&hid(
                MOONDROP_VID,
                MOONDROP_GM01_PRO_PID,
                0x000C,
                0x0001,
                2,
                0,
                r"\\?\HID#VID_35D8&PID_0133&MI_03#1"
            )),
            Ok(XhmCollectionKind::MoondropUsbCablePresence)
        );
    }

    #[test]
    fn xiberia_hecate_and_moondrop_vectors() {
        // Vector 1: Xiberia C001 (79%), F002 K06S (skip bogus 55 65 00 64, accept 55 10 09 01 2C -> 44%), F001 T10 (64%)
        assert_eq!(
            parse_xiberia_c001_reply(&[0x55, 0x65, 0x4F, 0x02]),
            XiberiaC001Reply::Level(79)
        );
        assert_eq!(
            parse_xiberia_c001_reply(&[0x55, 0x65, 0x00, 0x1A]),
            XiberiaC001Reply::Offline
        );
        assert_eq!(
            parse_xiberia_k06s_delayed_reply(&[0x55, 0x65, 0x00, 0x64]),
            None
        );
        assert_eq!(
            parse_xiberia_k06s_delayed_reply(&[0x55, 0x10, 0x09, 0x01, 0x2C]),
            Some(44)
        );
        assert_eq!(
            parse_xiberia_t10_fallback_reply(&[0x55, 0x10, 0x01, 0x00, 0x01, 0x00, 0x00, 0xC0]),
            Some(64)
        );
        assert_eq!(
            parse_xiberia_t7_primary_reply(&[0x55, 0x65, 0x00, 0x00]),
            None
        );

        // Vector 2: HECATE G5 Max (rx A00B 0x0A -> 73% dischg; cable A211 0x07 -> 40% chg)
        let rx_req = build_hecate_g5_max_request(false);
        assert_eq!(&rx_req[..4], &[0xD0, 0x35, 0xBB, 0x01]);
        assert_eq!(
            parse_hecate_g5_max_reply(&[0xD0, 0x35, 0xBB, 0x0A, 0x00, 0x01, 0x49, 0x00], false),
            Some((73, false))
        );
        // Wrong tag 0x07 on receiver must be rejected
        assert_eq!(
            parse_hecate_g5_max_reply(&[0xD0, 0x35, 0xBB, 0x07, 0x00, 0x01, 0x49, 0x00], false),
            None
        );
        let cab_req = build_hecate_g5_max_request(true);
        assert_eq!(&cab_req[..4], &[0xE0, 0x35, 0xBB, 0x01]);
        assert_eq!(
            parse_hecate_g5_max_reply(&[0xE0, 0x35, 0xBB, 0x07, 0x00, 0x01, 0x28, 0x01], true),
            Some((40, true))
        );

        // Vector 3: Moondrop GM01 Pro (35D8:0133 -> link + 50%)
        assert_eq!(&build_moondrop_read_request(0x31)[..3], &[0x4B, 0x80, 0x31]);
        assert_eq!(
            parse_moondrop_link_reply(&[0x4B, 0x80, 0x31, 0x01, 0x01]),
            Some(true)
        );
        assert_eq!(
            parse_moondrop_link_reply(&[0x4B, 0x80, 0x31, 0x01, 0x00]),
            Some(false)
        );
        assert_eq!(&build_moondrop_read_request(0x27)[..3], &[0x4B, 0x80, 0x27]);
        assert_eq!(
            parse_moondrop_battery_reply(&[
                0x4B, 0x80, 0x27, 0x06, 0x00, 0x00, 0x00, 0x00, 0x01, 0x32
            ]),
            Some(50)
        );
    }
}
