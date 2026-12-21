#![allow(clippy::undocumented_unsafe_blocks)]
//! Additional USB/HID audio headset & wireless microphone battery readers (group 1):
//! - ENDORFY Viro Wireless (`3738:0072`): `0xFF13:0x0001`, 62 B Airoha RACE `0x0CD6`.
//! - Alienware AW920H (`413C:A515`): interface 5 `0xFF13:0x0001`, 62 B `SetOutputReport(06 C0 0A)`
//!   + `GetInputReport(07)` with XOR checksum and critical-level selector.
//! - Fractal Design Scape (`36BC:0001`): `0xFF00:0x0001`, 64 B `02 F1 21`.
//! - FIFINE HT6 (`3142:00C3`): interface 0 `0xFF90:0x0001`, 64 B `55 65 01`.
//! - MAONO PD200W (`352F:040E`) & DGM20W (`352F:041A`): interface 3 `0x000C:0x0001`, 64 B
//!   Report `0xC4` with 16-bit negated-sum checksum (rate-limited `>= 60 s`).

use crate::wireless_battery::vendors::*;

pub const ENDORFY_VID: u16 = 0x3738;
pub const ENDORFY_VIRO_PID: u16 = 0x0072;
pub const ALIENWARE_VID: u16 = 0x413C;
pub const ALIENWARE_AW920H_PID: u16 = 0xA515;
pub const FRACTAL_VID: u16 = 0x36BC;
pub const FRACTAL_SCAPE_PID: u16 = 0x0001;
pub const FIFINE_VID: u16 = 0x3142;
pub const FIFINE_HT6_PID: u16 = 0x00C3;
pub const MAONO_VID: u16 = 0x352F;
pub const MAONO_PD200W_PID: u16 = 0x040E;
pub const MAONO_DGM20W_PID: u16 = 0x041A;

const MAONO_MIN_POLL_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiscUsb1Protocol {
    EndorfyViro,
    AlienwareAw920h,
    FractalScape,
    FifineHt6,
    MaonoMic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MiscUsb1Profile {
    pub vid: u16,
    pub pid: u16,
    pub protocol: MiscUsb1Protocol,
    pub default_name: &'static str,
    pub prefix: &'static str,
}

const MISC_USB1_PROFILES: &[MiscUsb1Profile] = &[
    MiscUsb1Profile {
        vid: ENDORFY_VID,
        pid: ENDORFY_VIRO_PID,
        protocol: MiscUsb1Protocol::EndorfyViro,
        default_name: "ENDORFY Viro Wireless",
        prefix: "endorfy",
    },
    MiscUsb1Profile {
        vid: ALIENWARE_VID,
        pid: ALIENWARE_AW920H_PID,
        protocol: MiscUsb1Protocol::AlienwareAw920h,
        default_name: "Alienware AW920H",
        prefix: "alienware",
    },
    MiscUsb1Profile {
        vid: FRACTAL_VID,
        pid: FRACTAL_SCAPE_PID,
        protocol: MiscUsb1Protocol::FractalScape,
        default_name: "Fractal Design Scape",
        prefix: "fractal",
    },
    MiscUsb1Profile {
        vid: FIFINE_VID,
        pid: FIFINE_HT6_PID,
        protocol: MiscUsb1Protocol::FifineHt6,
        default_name: "FIFINE HT6",
        prefix: "fifine",
    },
    MiscUsb1Profile {
        vid: MAONO_VID,
        pid: MAONO_PD200W_PID,
        protocol: MiscUsb1Protocol::MaonoMic,
        default_name: "MAONO PD200W",
        prefix: "maono",
    },
    MiscUsb1Profile {
        vid: MAONO_VID,
        pid: MAONO_DGM20W_PID,
        protocol: MiscUsb1Protocol::MaonoMic,
        default_name: "MAONO DGM20W",
        prefix: "maono",
    },
];

pub fn misc_usb1_audio_profile(vid: u16, pid: u16) -> Option<MiscUsb1Profile> {
    MISC_USB1_PROFILES
        .iter()
        .copied()
        .find(|p| p.vid == vid && p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn misc_usb1_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    let Some(profile) = misc_usb1_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    let mi = hid_interface_number(&d.path);
    match profile.protocol {
        MiscUsb1Protocol::EndorfyViro => {
            if d.usage_page != 0xFF13 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 62 || d.output_len != 62 {
                return Err("report_length");
            }
            Ok("endorfy_race62")
        }
        MiscUsb1Protocol::AlienwareAw920h => {
            if mi.is_some_and(|n| n != 5) {
                return Err("interface");
            }
            if d.usage_page != 0xFF13 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 62 || d.output_len != 62 {
                return Err("report_length");
            }
            Ok("alienware_aw920h_62")
        }
        MiscUsb1Protocol::FractalScape => {
            if d.usage_page != 0xFF00 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len < 16 || d.output_len < 4 {
                return Err("report_length");
            }
            Ok("fractal_scape_02")
        }
        MiscUsb1Protocol::FifineHt6 => {
            if mi.is_some_and(|n| n != 0) {
                return Err("interface");
            }
            if d.usage_page != 0xFF90 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 64 || d.output_len != 64 {
                return Err("report_length");
            }
            Ok("fifine_ht6_55")
        }
        MiscUsb1Protocol::MaonoMic => {
            if mi.is_some_and(|n| n != 3) {
                return Err("interface");
            }
            if d.usage_page != 0x000C || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.input_len != 64 || d.output_len != 64 {
                return Err("report_length");
            }
            Ok("maono_c4_cc")
        }
    }
}

// ---------------------------------------------------------------------------
// 1. Alienware AW920H (`413C:A515`)
// ---------------------------------------------------------------------------

pub fn build_alienware_aw920h_request() -> [u8; 62] {
    let mut frame = [0u8; 62];
    frame[0] = 0x06;
    frame[1] = 0xC0;
    frame[2] = 0x0A;
    frame
}

/// Parses an Alienware AW920H 62-byte Input Report `0x07` with XOR checksum over `r[3..=12]`.
pub fn parse_alienware_aw920h_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 14 || raw[..4] != [0x07, 0xC0, 0x0A, 0x09] {
        return None;
    }
    let xor = raw[3..=12].iter().fold(0u8, |acc, &b| acc ^ b);
    if raw[13] != xor || raw[6] == 0 {
        return None;
    }
    let level = if raw[8] == 0x01 { raw[11] } else { raw[6] };
    if level > 100 {
        return None;
    }
    Some((level, raw[7] == 0x01))
}

// ---------------------------------------------------------------------------
// 2. Fractal Design Scape (`36BC:0001`)
// ---------------------------------------------------------------------------

pub fn build_fractal_scape_request(out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(64)];
    frame[0] = 0x02;
    frame[1] = 0xF1;
    frame[2] = 0x21;
    frame
}

pub fn parse_fractal_scape_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() >= 16 && raw[..4] == [0x02, 0xF1, 0x21, 0x00] && raw[15] <= 100 {
        return Some(raw[15]);
    }
    None
}

// ---------------------------------------------------------------------------
// 3. FIFINE HT6 (`3142:00C3`)
// ---------------------------------------------------------------------------

pub fn build_fifine_ht6_request() -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[0] = 0x55;
    frame[1] = 0x65;
    frame[2] = 0x01;
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FifineHt6Reply {
    Battery { level: u8, charging: bool },
    Offline,
    Ignore,
}

pub fn parse_fifine_ht6_reply(raw: &[u8]) -> FifineHt6Reply {
    if raw.len() < 4 || raw[0] != 0x55 {
        return FifineHt6Reply::Ignore;
    }
    if raw[1] == 0x0A || (raw[1] == 0x65 && raw[3] == 0x1A) {
        return FifineHt6Reply::Offline;
    }
    if raw[1] == 0x65 && raw[2] <= 100 && matches!(raw[3], 0x02..=0x04) {
        return FifineHt6Reply::Battery {
            level: raw[2],
            charging: raw[3] == 0x03,
        };
    }
    FifineHt6Reply::Ignore
}

// ---------------------------------------------------------------------------
// 4. MAONO PD200W (`352F:040E`) & DGM20W (`352F:041A`)
// ---------------------------------------------------------------------------

pub fn maono_checksum(bytes: &[u8]) -> u16 {
    let sum = bytes
        .iter()
        .fold(0u32, |acc, &b| acc.wrapping_add(u32::from(b)))
        & 0xFFFF;
    ((0x1_0000u32.wrapping_sub(sum)) & 0xFFFF) as u16
}

pub fn build_maono_battery_request() -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[..7].copy_from_slice(&[0xC4, 0x09, 0x00, 0x00, 0x04, 0x42, 0x00]);
    let ck = maono_checksum(&frame[..7]);
    frame[7..9].copy_from_slice(&ck.to_le_bytes());
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaonoBatteryReply {
    Level(u8),
    Offline,
    Ignore,
}

pub fn parse_maono_battery_reply(raw: &[u8]) -> MaonoBatteryReply {
    if raw.len() < 11 || raw[0] != 0xC4 {
        return MaonoBatteryReply::Ignore;
    }
    let len = usize::from(raw[1]);
    if len < 11
        || len > raw.len()
        || raw[2..5] != [0x00, 0x00, 0x04]
        || !(len - 7).is_multiple_of(4)
    {
        return MaonoBatteryReply::Ignore;
    }
    let expected = maono_checksum(&raw[..len - 2]);
    let got = u16::from_le_bytes([raw[len - 2], raw[len - 1]]);
    if got != expected {
        return MaonoBatteryReply::Ignore;
    }
    let mut pos = 5usize;
    while pos + 4 <= len - 2 {
        let reg = u16::from_le_bytes([raw[pos], raw[pos + 1]]);
        let val = u16::from_le_bytes([raw[pos + 2], raw[pos + 3]]);
        if reg == 0x0042 {
            if val == 0 {
                return MaonoBatteryReply::Offline;
            }
            if val <= 100 {
                return MaonoBatteryReply::Level(val as u8);
            }
            return MaonoBatteryReply::Ignore;
        }
        pos += 4;
    }
    MaonoBatteryReply::Ignore
}

// ---------------------------------------------------------------------------
// 5. ENDORFY Viro Wireless (`3738:0072`) strict `0x5D` parser
// ---------------------------------------------------------------------------

/// Decodes ENDORFY Viro `0x07` chunks using the Airoha RACE stream reassembler,
/// returning `Some(level)` when `type == 0x5D && body[0..3] == [0xD6, 0x0C, 0x00] && level <= 100`.
pub fn parse_endorfy_viro_report(raw: &[u8]) -> Option<u8> {
    let mut stream = AirohaRaceStream::default();
    if !stream.push_input_report(raw) {
        return None;
    }
    match stream.drain_battery_event() {
        Some(AirohaRaceBatteryEvent::Level(lvl)) => Some(lvl),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Live probing
// ---------------------------------------------------------------------------

struct MaonoCachedState {
    last_query_at: Instant,
    level: Option<u8>,
}

static MAONO_STATES: OnceLock<Mutex<HashMap<String, MaonoCachedState>>> = OnceLock::new();

pub fn clear_misc_usb1_state() {
    if let Some(lock) = MAONO_STATES.get() {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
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

fn probe_endorfy_viro(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 120 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    let req = build_audeze_battery_request();
    let mut resp = [0u8; 62];
    let mut prev = [0u8; 62];

    for _attempt in 0..2u8 {
        if budget.expired(cancel) || budget.remaining_ms() < 100 {
            break;
        }
        // Drain stale GetInputReport(0x07) snapshots
        let mut have_prev = false;
        for _ in 0..32u8 {
            resp.fill(0);
            resp[0] = 0x07;
            if !session.get_input_report(&mut resp) || resp[1] == 0 {
                break;
            }
            if have_prev && resp == prev {
                break;
            }
            prev = resp;
            have_prev = true;
        }
        let write_ms = budget.remaining_ms().min(100);
        if !session.write_report(&req, write_ms) && !session.set_output_report(&req) {
            continue;
        }
        let mut stream = AirohaRaceStream::default();
        let mut last_snap = prev;
        let mut has_last = have_prev;
        for step in 0..10u8 {
            if !sleep_cancellable(45, cancel, budget) {
                return None;
            }
            resp.fill(0);
            resp[0] = 0x07;
            if !session.get_input_report(&mut resp) {
                continue;
            }
            if has_last && resp == last_snap && step < 9 {
                continue;
            }
            last_snap = resp;
            has_last = true;
            if stream.push_input_report(&resp)
                && let Some(AirohaRaceBatteryEvent::Level(lvl)) = stream.drain_battery_event()
            {
                return Some(lvl);
            }
        }
    }
    None
}

fn probe_alienware_aw920h(
    d: &HidDevice,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    if budget.expired(cancel) || budget.remaining_ms() < 80 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    let req = build_alienware_aw920h_request();
    let mut resp = [0u8; 62];
    for _attempt in 0..3u8 {
        if budget.expired(cancel) || budget.remaining_ms() < 60 {
            break;
        }
        if !session.set_output_report(&req) && !session.write_report(&req, 80) {
            continue;
        }
        if let Some(n) = session.read_report(&mut resp, 20)
            && let Some(parsed) = parse_alienware_aw920h_reply(&resp[..n])
        {
            return Some(parsed);
        }
        let deadline =
            Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(180)));
        while Instant::now() < deadline && !budget.expired(cancel) {
            if !sleep_cancellable(15, cancel, budget) {
                return None;
            }
            resp.fill(0);
            resp[0] = 0x07;
            if session.get_input_report(&mut resp)
                && let Some(parsed) = parse_alienware_aw920h_reply(&resp)
            {
                return Some(parsed);
            }
        }
    }
    None
}

fn probe_fractal_scape(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    let in_len = usize::from(d.input_len).max(64);
    drain_input_reports(&session, in_len);
    let req = build_fractal_scape_request(usize::from(d.output_len));
    let mut resp = vec![0u8; in_len];
    let wait_ms = budget.remaining_ms().min(450);
    if wait_ms < 40 {
        return None;
    }
    let n = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        16,
        |pkt| parse_fractal_scape_reply(pkt).is_some(),
        cancel,
    )?;
    parse_fractal_scape_reply(&resp[..n])
}

fn probe_fifine_ht6(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> FifineHt6Reply {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return FifineHt6Reply::Ignore;
    }
    let Some(session) = HidSession::open(&d.path, false) else {
        return FifineHt6Reply::Ignore;
    };
    drain_input_reports(&session, 64);
    let req = build_fifine_ht6_request();
    let mut resp = [0u8; 64];
    let wait_ms = budget.remaining_ms().min(450);
    if wait_ms < 40 {
        return FifineHt6Reply::Ignore;
    }
    let Some(n) = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        24,
        |pkt| !matches!(parse_fifine_ht6_reply(pkt), FifineHt6Reply::Ignore),
        cancel,
    ) else {
        return FifineHt6Reply::Ignore;
    };
    parse_fifine_ht6_reply(&resp[..n])
}

fn probe_maono_mic(d: &HidDevice, id: &str, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    let now = Instant::now();
    {
        let map = MAONO_STATES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(st) = map.get(id)
            && now.saturating_duration_since(st.last_query_at) < MAONO_MIN_POLL_INTERVAL
        {
            let lvl = st.level;
            drop(map);
            return lvl;
        }
        drop(map);
    }

    if budget.expired(cancel) || budget.remaining_ms() < 80 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    drain_input_reports(&session, 64);
    let req = build_maono_battery_request();
    let mut resp = [0u8; 64];
    let wait_ms = budget.remaining_ms().min(450);
    if wait_ms < 40 {
        return None;
    }
    let level = session
        .transact_bounded(
            &req,
            &mut resp,
            wait_ms,
            16,
            |pkt| !matches!(parse_maono_battery_reply(pkt), MaonoBatteryReply::Ignore),
            cancel,
        )
        .and_then(|n| match parse_maono_battery_reply(&resp[..n]) {
            MaonoBatteryReply::Level(v) => Some(v),
            MaonoBatteryReply::Offline | MaonoBatteryReply::Ignore => None,
        });

    let mut map = MAONO_STATES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if map.len() < 8 {
        map.insert(
            id.to_owned(),
            MaonoCachedState {
                last_query_at: Instant::now(),
                level,
            },
        );
    }
    drop(map);
    level
}

/// Probes connected ENDORFY Viro, Alienware AW920H, Fractal Scape, FIFINE HT6, and MAONO
/// wireless audio devices. Zero I/O when absent, listen-only, or vendor-disabled.
pub fn probe_misc_usb1_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if policy.listen_only || budget.expired(cancel) {
        return;
    }
    let mut seen: HashSet<String> = HashSet::new();
    for d in devices {
        if budget.expired(cancel) {
            break;
        }
        let Some(profile) = misc_usb1_audio_profile(d.vid, d.pid) else {
            continue;
        };
        if policy.is_vid_disabled(d.vid, profile.default_name) {
            continue;
        }
        if misc_usb1_collection_match(d).is_err() {
            continue;
        }
        let id = d.id(profile.prefix);
        if seen.contains(&id) {
            continue;
        }
        let name = display_name(d, profile.default_name);
        match profile.protocol {
            MiscUsb1Protocol::EndorfyViro => {
                if let Some(level) = probe_endorfy_viro(d, budget, cancel) {
                    seen.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        false,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            MiscUsb1Protocol::AlienwareAw920h => {
                if let Some((level, charging)) = probe_alienware_aw920h(d, budget, cancel) {
                    seen.insert(id.clone());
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
            }
            MiscUsb1Protocol::FractalScape => {
                if let Some(level) = probe_fractal_scape(d, budget, cancel) {
                    seen.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        false,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            MiscUsb1Protocol::FifineHt6 => match probe_fifine_ht6(d, budget, cancel) {
                FifineHt6Reply::Battery { level, charging } => {
                    seen.insert(id.clone());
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
                FifineHt6Reply::Offline => {
                    seen.insert(id);
                }
                FifineHt6Reply::Ignore => {}
            },
            MiscUsb1Protocol::MaonoMic => {
                if let Some(level) = probe_maono_mic(d, &id, budget, cancel) {
                    seen.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(level)),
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
    fn misc_usb1_collections_and_vectors() {
        // Collection gates
        assert_eq!(
            misc_usb1_collection_match(&hid(
                ENDORFY_VID,
                ENDORFY_VIRO_PID,
                0xFF13,
                0x0001,
                62,
                62,
                "p"
            )),
            Ok("endorfy_race62")
        );
        assert_eq!(
            misc_usb1_collection_match(&hid(
                ALIENWARE_VID,
                ALIENWARE_AW920H_PID,
                0xFF13,
                0x0001,
                62,
                62,
                r"\\?\HID#VID_413C&PID_A515&MI_05#1"
            )),
            Ok("alienware_aw920h_62")
        );
        assert_eq!(
            misc_usb1_collection_match(&hid(
                MAONO_VID,
                MAONO_PD200W_PID,
                0x000C,
                0x0001,
                64,
                64,
                r"\\?\HID#VID_352F&PID_040E&MI_03#1"
            )),
            Ok("maono_c4_cc")
        );

        // Vector 1: ENDORFY Viro (77%)
        let mut ev = [0u8; 62];
        ev[..19].copy_from_slice(&[
            0x07, 0x10, 0x80, 0x05, 0x5B, 0x03, 0x00, 0xD6, 0x0C, 0x00, 0x05, 0x5D, 0x05, 0x00,
            0xD6, 0x0C, 0x00, 0x00, 0x4D,
        ]);
        assert_eq!(parse_endorfy_viro_report(&ev), Some(77));

        // Vector 2: Alienware AW920H (95% discharging & 12% critical charging)
        let aw_req = build_alienware_aw920h_request();
        assert_eq!(&aw_req[..3], &[0x06, 0xC0, 0x0A]);
        let mut aw1 = [0u8; 62];
        aw1[..14].copy_from_slice(&[
            0x07, 0xC0, 0x0A, 0x09, 0x00, 0x01, 0x5F, 0x00, 0x00, 0x1C, 0x10, 0x5F, 0x02, 0x06,
        ]);
        assert_eq!(parse_alienware_aw920h_reply(&aw1), Some((95, false)));
        let mut aw2 = [0u8; 62];
        aw2[..14].copy_from_slice(&[
            0x07, 0xC0, 0x0A, 0x09, 0x00, 0x01, 0x0F, 0x01, 0x01, 0x1C, 0x10, 0x0C, 0x02, 0x05,
        ]);
        assert_eq!(parse_alienware_aw920h_reply(&aw2), Some((12, true)));
        aw2[13] ^= 0xFF;
        assert_eq!(parse_alienware_aw920h_reply(&aw2), None);

        // Vector 3: Fractal Scape (73%)
        let fs_req = build_fractal_scape_request(64);
        assert_eq!(&fs_req[..3], &[0x02, 0xF1, 0x21]);
        let mut fs_rep = [0u8; 64];
        fs_rep[..4].copy_from_slice(&[0x02, 0xF1, 0x21, 0x00]);
        fs_rep[15] = 0x49;
        assert_eq!(parse_fractal_scape_reply(&fs_rep), Some(73));

        // Vector 4: FIFINE HT6 (82% discharging, 60% charging, echo 0x00 rejected, 0x1A offline)
        assert_eq!(
            parse_fifine_ht6_reply(&[0x55, 0x65, 0x52, 0x02]),
            FifineHt6Reply::Battery {
                level: 82,
                charging: false
            }
        );
        assert_eq!(
            parse_fifine_ht6_reply(&[0x55, 0x65, 0x3C, 0x03]),
            FifineHt6Reply::Battery {
                level: 60,
                charging: true
            }
        );
        assert_eq!(
            parse_fifine_ht6_reply(&[0x55, 0x65, 0x01, 0x00]),
            FifineHt6Reply::Ignore
        );
        assert_eq!(
            parse_fifine_ht6_reply(&[0x55, 0x65, 0x00, 0x1A]),
            FifineHt6Reply::Offline
        );

        // Vector 5: MAONO PD200W / DGM20W (87% online & 0 offline)
        let mreq = build_maono_battery_request();
        assert_eq!(
            &mreq[..9],
            &[0xC4, 0x09, 0x00, 0x00, 0x04, 0x42, 0x00, 0xED, 0xFE]
        );
        let mut mrep1 = [0u8; 64];
        mrep1[..11].copy_from_slice(&[
            0xC4, 0x0B, 0x00, 0x00, 0x04, 0x42, 0x00, 0x57, 0x00, 0x94, 0xFE,
        ]);
        assert_eq!(
            parse_maono_battery_reply(&mrep1),
            MaonoBatteryReply::Level(87)
        );
        let mut mrep2 = [0u8; 64];
        mrep2[..11].copy_from_slice(&[
            0xC4, 0x0B, 0x00, 0x00, 0x04, 0x42, 0x00, 0x00, 0x00, 0xEB, 0xFE,
        ]);
        assert_eq!(
            parse_maono_battery_reply(&mrep2),
            MaonoBatteryReply::Offline
        );
        mrep1[10] ^= 0x01;
        assert_eq!(parse_maono_battery_reply(&mrep1), MaonoBatteryReply::Ignore);
    }
}
