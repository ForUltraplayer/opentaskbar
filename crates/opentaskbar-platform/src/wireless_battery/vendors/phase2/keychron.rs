//! Keychron wireless mice, receivers, trackballs, and patched keyboards (`0x3434`, `0x362D`).
//!
//! Implements wire specification §4.1 (42 `implement` entries; `3434:0000_STOCK_KB` deferred):
//! 1. 1K Link Legacy (`0x008C`, Feature `0x51 0x06`)
//! 2. 8K `B3 06` (`0xFFC1:0x0001` 64B, Feature-first then Output fallback on `FFC1:0001`)
//! 3. 4K Link (`3434:D038`, `0xFF0A:0x0001`, 65B, `b[5]` state / `b[6]` level)
//! 4. 8K-Nordic (`3434:D05B/D078` rx, `D077/2801` cables, `0xFF0A:0x0001`, 65B, `b[10]`/`b[11]`)
//! 5. ZMK Raw HID (`3434:D026/0440/1260`, `0xFF60:0x0061`, 33B, `0xB2` + `0xA7 0x31`)
//! 6. Patched QMK (`3434:0A50..=0A58`, `0A80..=0A85`, `0EA0` passive push, `0xFF60:0x0061`, 33B)

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::phase2::{
    path_interface_number, remaining_budget_ms, sleep_capped, sum8,
};
use crate::wireless_battery::vendors::*;

pub const KEYCHRON_VID: u16 = 0x3434;
pub const LEMOKEY_JZ_VID: u16 = 0x362D;

pub const KEYCHRON_1K_LINK_PIDS: &[u16] = &[
    0xD030, 0xD031, 0xD032, 0xD033, 0xD035, 0xD036, 0xD03B, 0xD03D, 0xD03E, 0xD03F, 0xD044,
];
pub const KEYCHRON_1K_RECEIVER_PIDS: &[u16] = &[0xD030, 0xD031];

pub const KEYCHRON_8K_BRIDGE_PIDS: &[u16] = &[0xD024, 0xD027, 0xD05A];
pub const KEYCHRON_8K_PIDS_3434: &[u16] = &[
    0xD024, 0xD026, 0xD027, 0xD028, 0xD029, 0xD048, 0xD049, 0xD050, 0xD051, 0xD052, 0xD053, 0xD054,
    0xD055, 0xD056, 0xD05A, 0xD060, 0xD062, 0xD09D,
];
pub const KEYCHRON_8K_PIDS_362D: &[u16] = &[0xD107, 0xD108];

pub const KEYCHRON_4K_LINK_PID: u16 = 0xD038;
pub const KEYCHRON_8K_NORDIC_RX_PIDS: &[u16] = &[0xD05B, 0xD078];
pub const KEYCHRON_8K_NORDIC_CABLE_PIDS: &[u16] = &[0xD077, 0x2801];

pub const KEYCHRON_ZMK_PIDS: &[u16] = &[0xD026, 0x0440, 0x1260];
pub const KEYCHRON_K10_HE_PID: u16 = 0x0EA0;
pub const KEYCHRON_NAPE_SLOT_PID: u16 = 0x4004;

const QMK_SILENT_BACKOFF: Duration = Duration::from_mins(30);
const K10_HE_SILENT_BACKOFF: Duration = Duration::from_mins(5);

static KEYCHRON_QMK_BACKOFF: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn qmk_backoff() -> &'static Mutex<HashMap<String, Instant>> {
    KEYCHRON_QMK_BACKOFF.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeychronSubProtocol {
    Legacy1k,
    Link8kB306,
    Link4k,
    Nordic8k { routed: bool },
    Zmk,
    PatchedQmkDirect,
    PatchedQmkK10HePassive,
    Receiver1kQmk,
}

pub fn is_patched_qmk_direct_pid(pid: u16) -> bool {
    (0x0A50..=0x0A58).contains(&pid) || (0x0A80..=0x0A85).contains(&pid)
}

pub fn is_keychron_known_pid(vid: u16, pid: u16) -> bool {
    match vid {
        KEYCHRON_VID => {
            KEYCHRON_1K_LINK_PIDS.contains(&pid)
                || KEYCHRON_8K_PIDS_3434.contains(&pid)
                || pid == KEYCHRON_4K_LINK_PID
                || KEYCHRON_8K_NORDIC_RX_PIDS.contains(&pid)
                || KEYCHRON_8K_NORDIC_CABLE_PIDS.contains(&pid)
                || KEYCHRON_ZMK_PIDS.contains(&pid)
                || is_patched_qmk_direct_pid(pid)
                || pid == KEYCHRON_K10_HE_PID
        }
        LEMOKEY_JZ_VID => pid == 0xD030 || KEYCHRON_8K_PIDS_362D.contains(&pid),
        _ => false,
    }
}

/// Reserves all Keychron/Lemokey VIDs handled by Keychron protocols so CompX never probes them
/// (fixes Bug KC1).
pub fn is_keychron_reserved_device(device: &HidDevice) -> bool {
    device.vid == KEYCHRON_VID || is_keychron_known_pid(device.vid, device.pid)
}

pub fn keychron_model_name_by_pid(vid: u16, pid: u16) -> &'static str {
    match (vid, pid) {
        (LEMOKEY_JZ_VID, 0xD030) => "Lemokey Link",
        (LEMOKEY_JZ_VID, 0xD107 | 0xD108) => "JZ M5 Wireless",
        (_, 0xD032 | 0xD033) => "Keychron M3",
        (_, 0xD035) => "Keychron M1",
        (_, 0xD036 | 0xD03E) => "Keychron M3 Mini",
        (_, 0xD03B) => "Keychron M2",
        (_, 0xD03D) => "Keychron M2 Mini",
        (_, 0xD03F) => "Keychron M6",
        (_, 0xD044) => "Keychron M7",
        (_, 0xD048) => "Keychron M5",
        (_, 0xD049 | 0xD060) => "Keychron M6 8K",
        (_, 0xD050) => "Keychron M3 8K",
        (_, 0xD051) => "Keychron M3 Mini 8K",
        (_, 0xD052) => "Keychron M2 8K",
        (_, 0xD053) => "Keychron M4 8K",
        (_, 0xD054) => "Keychron M1 8K",
        (_, 0xD055) => "Keychron M2 Mini 8K",
        (_, 0xD056) => "Keychron M7 8K",
        (_, 0xD062) => "Keychron BM25",
        (_, 0xD09D) => "Keychron G6 HE 8K",
        (_, 0xD077) => "Keychron G3 Air",
        (_, 0x2801) => "Keychron LM7 Air",
        (_, 0x0440 | KEYCHRON_NAPE_SLOT_PID) => "Keychron Nape Pro",
        (_, 0x1260) => "Keychron Q6 Ultra 8K",
        (_, 0x0A50..=0x0A58) => "Keychron K5 Max",
        (_, 0x0A80..=0x0A85) => "Keychron K8 Max",
        (_, KEYCHRON_K10_HE_PID) => "Keychron K10 HE",
        (_, 0xD038) => "Keychron 4K Mouse",
        (_, 0xD05B | 0xD078) => "Keychron 8K Mouse",
        (_, 0xD024) => "CANDYSIGN Link 8K",
        (_, 0xD026..=0xD031 | 0xD05A) => "Keychron Wireless Mouse",
        _ => "Keychron Wireless Device",
    }
}

pub fn match_keychron_collection(device: &HidDevice) -> Option<KeychronSubProtocol> {
    if !is_keychron_known_pid(device.vid, device.pid) {
        return None;
    }

    // 1. 1K Legacy (`0x008C`, Feature `0x51`)
    let is_1k_pid = (device.vid == KEYCHRON_VID && KEYCHRON_1K_LINK_PIDS.contains(&device.pid))
        || (device.vid == LEMOKEY_JZ_VID && device.pid == 0xD030);
    if is_1k_pid && device.usage_page == 0x008C && device.feature_len >= 13 {
        return Some(KeychronSubProtocol::Legacy1k);
    }

    // 2. 4K (`3434:D038`) and 8K-Nordic (`3434:D05B/D078/D077/2801`) on `0xFF0A:0x0001` 65B
    if device.vid == KEYCHRON_VID
        && device.usage_page == 0xFF0A
        && device.usage == 0x0001
        && device.input_len == 65
        && device.output_len == 65
    {
        if device.pid == KEYCHRON_4K_LINK_PID {
            return Some(KeychronSubProtocol::Link4k);
        }
        if KEYCHRON_8K_NORDIC_RX_PIDS.contains(&device.pid) {
            return Some(KeychronSubProtocol::Nordic8k { routed: true });
        }
        if KEYCHRON_8K_NORDIC_CABLE_PIDS.contains(&device.pid) {
            return Some(KeychronSubProtocol::Nordic8k { routed: false });
        }
    }

    // 3. 8K `B3 06` (`0xFFC1:0x0001`, 64B; non-bridge fallback iface 4 vendor page != 0xFF60)
    let is_8k_pid = (device.vid == KEYCHRON_VID && KEYCHRON_8K_PIDS_3434.contains(&device.pid))
        || (device.vid == LEMOKEY_JZ_VID && KEYCHRON_8K_PIDS_362D.contains(&device.pid));
    if is_8k_pid {
        let primary_ffc1 = device.usage_page == 0xFFC1
            && device.usage == 0x0001
            && device.input_len >= 64
            && (device.feature_len >= 64 || device.output_len >= 64);
        let is_bridge = device.vid == KEYCHRON_VID && KEYCHRON_8K_BRIDGE_PIDS.contains(&device.pid);
        let fallback_if4 = !is_bridge
            && path_interface_number(&device.path) == Some(4)
            && device.usage_page >= 0xFF00
            && device.usage_page != 0xFF60
            && device.input_len >= 64
            && device.feature_len >= 64;
        if primary_ffc1 || fallback_if4 {
            return Some(KeychronSubProtocol::Link8kB306);
        }
    }

    // 4. Raw HID `0xFF60:0x0061` (33B unnumbered): ZMK and Patched QMK
    if device.usage_page == 0xFF60
        && device.usage == 0x0061
        && device.input_len == 33
        && device.output_len == 33
    {
        if device.vid == KEYCHRON_VID && KEYCHRON_ZMK_PIDS.contains(&device.pid) {
            return Some(KeychronSubProtocol::Zmk);
        }
        if device.vid == KEYCHRON_VID && is_patched_qmk_direct_pid(device.pid) {
            return Some(KeychronSubProtocol::PatchedQmkDirect);
        }
        if device.vid == KEYCHRON_VID && device.pid == KEYCHRON_K10_HE_PID {
            return Some(KeychronSubProtocol::PatchedQmkK10HePassive);
        }
        if (device.vid == KEYCHRON_VID && KEYCHRON_1K_RECEIVER_PIDS.contains(&device.pid))
            || (device.vid == LEMOKEY_JZ_VID && device.pid == 0xD030)
        {
            return Some(KeychronSubProtocol::Receiver1kQmk);
        }
    }

    None
}

// ---------------------------------------------------------------------------
// Pure frame builders & parsers
// ---------------------------------------------------------------------------

/// 1K Legacy `SetFeature` request (`[0x51, 0x06, 0...]`).
pub fn build_1k_feature_request(len: usize) -> Vec<u8> {
    let mut req = vec![0u8; len.max(65)];
    req[0] = 0x51;
    req[1] = 0x06;
    req
}

/// Parses 1K Legacy `GetFeature(0x51)` reply:
/// `r.len >= 13 && r[0..3] == [0x51, 0x06, 0x01] && LE16(r[4..6]) in {0x3434, 0x362D}`
/// `&& (LE16(r[6..8]) & 0xFF00) == 0xD000 && r[11] <= 100`.
pub fn parse_1k_feature_reply(raw: &[u8]) -> Option<(u16, u8, bool)> {
    if raw.len() < 13 || raw[0] != 0x51 || raw[1] != 0x06 || raw[2] != 0x01 {
        return None;
    }
    let vid = u16::from_le_bytes([raw[4], raw[5]]);
    let pid = u16::from_le_bytes([raw[6], raw[7]]);
    if !matches!(vid, KEYCHRON_VID | LEMOKEY_JZ_VID) || (pid & 0xFF00) != 0xD000 {
        return None;
    }
    let level = raw[11];
    if level > 100 {
        return None;
    }
    let charging = raw[12] == 0x01;
    Some((pid, level, charging))
}

/// 8K `B3 06` 64-byte request (`[0xB3, 0x06, 0...]`).
pub fn build_8k_b306_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0xB3;
    req[1] = 0x06;
    req
}

/// Parses 8K `B4 06` reply (`r.len > 20 && r[0..2] == [0xB4, 0x06]`):
/// `percent = r[20] & 0x7F` (`1..=100`; `0` = asleep -> `None`), `charging = (r[20] & 0x80) != 0`.
pub fn parse_8k_b306_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() <= 20 || raw[0] != 0xB4 || raw[1] != 0x06 {
        return None;
    }
    let percent = raw[20] & 0x7F;
    if !(1..=100).contains(&percent) {
        return None;
    }
    let charging = (raw[20] & 0x80) != 0;
    Some((percent, charging))
}

/// Builds a 65-byte Keychron 4K / 8K-Nordic `0xFF0A` request:
/// `[0x00, cmd, 0x00, 0x81, 0x01, 0..., chk]` where `chk = (0xA1 - sum8(wire[1..=63])) & 0xFF`.
/// (`cmd = 0x01` -> `0x1E`; `cmd = 0x41` -> `0xDE`).
pub fn build_ff0a_request(cmd: u8) -> [u8; 65] {
    let mut req = [0u8; 65];
    req[0] = 0x00;
    req[1] = cmd;
    req[3] = 0x81;
    req[4] = 0x01;
    req[64] = 0xA1u8.wrapping_sub(sum8(&req[1..=63]));
    req
}

fn strip_ff0a_prefix(raw: &[u8]) -> &[u8] {
    if raw.len() == 65 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    }
}

/// Parses the `0x01` hello reply on `0xFF0A`:
/// Returns `Some(Ok(paired_pid))` if `LE16(b[6..8]) in {0x3434, 0x362D}` (8K-Nordic layout),
/// `Some(Err(()))` if valid `0x01` reply without Keychron/Lemokey VID (4K layout).
pub fn parse_ff0a_hello_reply(raw: &[u8]) -> Option<Result<(u16, u16), ()>> {
    let b = strip_ff0a_prefix(raw);
    if b.len() < 8 || b[0] != 0x01 || b[3] != 0x01 {
        return None;
    }
    let vid = u16::from_le_bytes([b[6], b[7]]);
    if matches!(vid, KEYCHRON_VID | LEMOKEY_JZ_VID) {
        let pid = if b.len() >= 10 {
            u16::from_le_bytes([b[8], b[9]])
        } else {
            0
        };
        Some(Ok((vid, pid)))
    } else {
        Some(Err(()))
    }
}

/// Parses Keychron 4K Link (`3434:D038`) battery reply (wire §4.1):
/// `b.len >= 13 && b[0] == 0x41 && b[3] == 0x01 && b[6] in 1..=100`,
/// `b[5]`: `1 | 3 -> charging, not full`, `2 -> charging, full`, other -> discharging.
pub fn parse_4k_battery_reply(raw: &[u8]) -> Option<(u8, bool, bool)> {
    let b = strip_ff0a_prefix(raw);
    if b.len() < 13 || b[0] != 0x41 || b[3] != 0x01 {
        return None;
    }
    let percent = b[6];
    if !(1..=100).contains(&percent) {
        return None;
    }
    let (charging, full) = match b[5] {
        1 | 3 => (true, false),
        2 => (true, true),
        _ => (false, false),
    };
    Some((percent, charging, full))
}

/// Parses Keychron 8K-Nordic (`D05B`/`D078` receivers, `D077`/`2801` cables) reply (wire §4.1):
/// `b.len >= 12 && b[0] == (if routed { 0x41 } else { 0x01 }) && b[3] == 0x01 && b[11] in 1..=100`,
/// `b[10]`: `1 -> charging`, `2 -> charging + full`, `3` or other -> discharging.
pub fn parse_8k_nordic_battery_reply(raw: &[u8], routed: bool) -> Option<(u8, bool, bool)> {
    let b = strip_ff0a_prefix(raw);
    let expected_cmd = if routed { 0x41 } else { 0x01 };
    if b.len() < 12 || b[0] != expected_cmd || b[3] != 0x01 {
        return None;
    }
    let percent = b[11];
    if !(1..=100).contains(&percent) {
        return None;
    }
    let (charging, full) = match b[10] {
        1 => (true, false),
        2 => (true, true),
        _ => (false, false),
    };
    Some((percent, charging, full))
}

fn strip_raw33_prefix(raw: &[u8]) -> &[u8] {
    if raw.len() == 33 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    }
}

/// Builds 33-byte ZMK / QMK `0xB2` paired-slot list request (`[0x00, 0xB2, 0...]`).
pub fn build_b2_slots_request() -> [u8; 33] {
    let mut req = [0u8; 33];
    req[1] = 0xB2;
    req
}

/// Parses ZMK Link-KM `0xB2` slots (3 BE16 slots at offsets `2, 7, 12`: `vid BE16, pid BE16, status == 1`).
pub fn parse_zmk_b2_slots(raw: &[u8]) -> Option<Vec<(u16, u16)>> {
    let r = strip_raw33_prefix(raw);
    if r.len() < 17 || r[0] != 0xB2 {
        return None;
    }
    let mut active = Vec::new();
    for off in [2usize, 7, 12] {
        let vid = u16::from_be_bytes([r[off], r[off + 1]]);
        let pid = u16::from_be_bytes([r[off + 2], r[off + 3]]);
        let connected = r[off + 4] == 1;
        if connected && vid != 0 && pid != 0 {
            active.push((vid, pid));
        }
    }
    Some(active)
}

/// Parses 1K Link QMK `0xB2` slots (`r[0] == 0xB2`, `count = r[1]`, 5-byte entries `(vid LE16, pid LE16, conn)`).
pub fn parse_qmk_1k_b2_slots(raw: &[u8]) -> Option<Vec<(u16, u16)>> {
    let r = strip_raw33_prefix(raw);
    if r.len() < 7 || r[0] != 0xB2 {
        return None;
    }
    let count = usize::from(r[1]).min(5);
    let mut active = Vec::new();
    for i in 0..count {
        let off = 2 + i * 5;
        if off + 5 > r.len() {
            break;
        }
        let vid = u16::from_le_bytes([r[off], r[off + 1]]);
        let pid = u16::from_le_bytes([r[off + 2], r[off + 3]]);
        let connected = r[off + 4] != 0;
        if connected && vid != 0 && pid != 0 {
            active.push((vid, pid));
        }
    }
    Some(active)
}

/// Builds 33-byte ZMK `A7 31` battery query (`[0x00, 0xA7, 0x31, 0...]`).
pub fn build_zmk_a731_request() -> [u8; 33] {
    let mut req = [0u8; 33];
    req[1] = 0xA7;
    req[2] = 0x31;
    req
}

/// Parses ZMK `A7 31` battery reply: `r[0..2] == [0xA7, 0x31] && r[2] <= 100`, `charging = r[3] != 0`.
pub fn parse_zmk_a731_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let r = strip_raw33_prefix(raw);
    if r.len() < 4 || r[0] != 0xA7 || r[1] != 0x31 || r[2] > 100 {
        return None;
    }
    Some((r[2], r[3] != 0))
}

/// Builds 33-byte Patched QMK `KC_GET_BATTERY` request (`[0x00, 0xA4, 0...]`).
pub fn build_qmk_a4_request() -> [u8; 33] {
    let mut req = [0u8; 33];
    req[1] = 0xA4;
    req
}

/// Parses Patched QMK `0xA4` reply: `[0xA4, pct, mv_lo, mv_hi, state, ...]`
/// (`state: 0=batt, 1=chg, 2=full`). For K10 HE passive pushes, also requires `r[5..7] == [0x04, 0x01]`.
pub fn parse_qmk_a4_reply(raw: &[u8], require_k10_he_trailer: bool) -> Option<(u8, bool, bool)> {
    let r = strip_raw33_prefix(raw);
    if r.len() < 5 || r[0] != 0xA4 || r[1] > 100 || r[4] > 2 {
        return None;
    }
    if require_k10_he_trailer && (r.len() < 7 || r[5] != 0x04 || r[6] != 0x01) {
        return None;
    }
    let (charging, full) = match r[4] {
        1 => (true, false),
        2 => (true, true),
        _ => (false, false),
    };
    Some((r[1], charging, full))
}

// ---------------------------------------------------------------------------
// Transport abstraction & live probe
// ---------------------------------------------------------------------------

trait KeychronIo {
    fn set_feature(&mut self, buf: &[u8]) -> bool;
    fn get_feature(&mut self, buf: &mut [u8]) -> bool;
    fn write_output(&mut self, buf: &[u8], timeout_ms: u32) -> bool;
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize>;
    fn sleep_ms(&mut self, ms: u32, budget: &Budget, cancel: &AtomicBool) -> bool;
}

struct HidKeychronIo {
    session: HidSession,
}

impl KeychronIo for HidKeychronIo {
    fn set_feature(&mut self, buf: &[u8]) -> bool {
        self.session.set_feature(buf)
    }

    fn get_feature(&mut self, buf: &mut [u8]) -> bool {
        self.session.get_feature(buf)
    }

    fn write_output(&mut self, buf: &[u8], timeout_ms: u32) -> bool {
        self.session.write_report(buf, timeout_ms) || self.session.set_output_report(buf)
    }

    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        self.session.read_report(buf, timeout_ms)
    }

    fn sleep_ms(&mut self, ms: u32, budget: &Budget, cancel: &AtomicBool) -> bool {
        sleep_capped(ms, budget, cancel)
    }
}

fn drain_io<I: KeychronIo>(io: &mut I, buf_len: usize, max_frames: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..max_frames {
        if io.read_input(&mut scratch, 30).is_none() {
            break;
        }
    }
}

fn probe_1k_legacy<I: KeychronIo>(
    device: &HidDevice,
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<WirelessReading> {
    let feat_len = usize::from(device.feature_len).max(65);
    let req = build_1k_feature_request(feat_len);
    if !io.set_feature(&req) {
        return None;
    }
    let mut reply = vec![0u8; feat_len];
    for _ in 0..5 {
        if !io.sleep_ms(40, budget, cancel) {
            return None;
        }
        reply.fill(0);
        reply[0] = 0x51;
        if io.get_feature(&mut reply)
            && let Some((paired_pid, pct, chg)) = parse_1k_feature_reply(&reply)
        {
            let name = if device.product.trim().is_empty() {
                keychron_model_name_by_pid(device.vid, paired_pid).to_owned()
            } else {
                device.product.trim().to_owned()
            };
            return Some(reading_with_meta(
                device.id("keychron"),
                name,
                percent_01(i32::from(pct)),
                true,
                chg,
                BatterySource::Keyboard24gHid,
                WirelessDeviceKind::Mouse,
                None,
            ));
        }
    }
    None
}

fn probe_8k_b306<I: KeychronIo>(
    device: &HidDevice,
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<WirelessReading> {
    let req = build_8k_b306_request();
    let is_ffc1 = device.usage_page == 0xFFC1 && device.usage == 0x0001;
    let can_output = is_ffc1 && device.output_len >= 64;
    let mut buf = vec![0u8; usize::from(device.input_len).max(64)];

    // Wire §4.1: SendFeatureReport first, read 64B input; fall back to Output Report on FFC1:0001.
    for attempt in 0..3 {
        if budget.expired(cancel) {
            return None;
        }
        let mut read_reply = |io: &mut I| -> Option<(u8, bool)> {
            let deadline =
                Instant::now() + Duration::from_millis(remaining_budget_ms(budget, 500).into());
            for _ in 0..4 {
                if budget.expired(cancel) || Instant::now() >= deadline {
                    break;
                }
                let slice = remaining_budget_ms(budget, 150).max(50);
                let Some(n) = io.read_input(&mut buf, slice) else {
                    break;
                };
                if let Some(parsed) = parse_8k_b306_reply(&buf[..n]) {
                    return Some(parsed);
                }
            }
            None
        };

        let mut parsed = None;
        if device.feature_len >= 64 && io.set_feature(&req) {
            parsed = read_reply(io);
        }
        if parsed.is_none() && can_output && !budget.expired(cancel) {
            let w_timeout = remaining_budget_ms(budget, 120).max(50);
            if io.write_output(&req, w_timeout) {
                parsed = read_reply(io);
            }
        }
        if let Some((pct, chg)) = parsed {
            let name = if device.product.trim().is_empty() {
                keychron_model_name_by_pid(device.vid, device.pid).to_owned()
            } else {
                device.product.trim().to_owned()
            };
            return Some(reading_with_meta(
                device.id("keychron"),
                name,
                percent_01(i32::from(pct)),
                true,
                chg,
                BatterySource::Keyboard24gHid,
                WirelessDeviceKind::Mouse,
                None,
            ));
        }
        if attempt + 1 < 3 && !io.sleep_ms(100, budget, cancel) {
            break;
        }
    }
    None
}

fn probe_4k_link<I: KeychronIo>(
    device: &HidDevice,
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<WirelessReading> {
    drain_io(io, 65, 4);
    let mut buf = [0u8; 65];
    let hello = build_ff0a_request(0x01);
    if !io.write_output(&hello, remaining_budget_ms(budget, 120).max(50)) {
        return None;
    }
    let mut layout_ok = false;
    for _ in 0..6 {
        if budget.expired(cancel) {
            return None;
        }
        let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
            break;
        };
        if let Some(res) = parse_ff0a_hello_reply(&buf[..n]) {
            // Wire §4.1: reject 4K parsing if VID is 3434/362D (uses 8K-Nordic layout).
            if res.is_ok() {
                return None;
            }
            layout_ok = true;
            break;
        }
    }
    if !layout_ok || budget.expired(cancel) {
        return None;
    }
    let batt_req = build_ff0a_request(0x41);
    if !io.write_output(&batt_req, remaining_budget_ms(budget, 120).max(50)) {
        return None;
    }
    for _ in 0..6 {
        if budget.expired(cancel) {
            return None;
        }
        let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
            break;
        };
        if let Some((pct, chg, _full)) = parse_4k_battery_reply(&buf[..n]) {
            let name = if device.product.trim().is_empty() {
                keychron_model_name_by_pid(device.vid, device.pid).to_owned()
            } else {
                device.product.trim().to_owned()
            };
            return Some(reading_with_meta(
                device.id("keychron"),
                name,
                percent_01(i32::from(pct)),
                true,
                chg,
                BatterySource::Keyboard24gHid,
                WirelessDeviceKind::Mouse,
                None,
            ));
        }
    }
    None
}

fn probe_8k_nordic<I: KeychronIo>(
    device: &HidDevice,
    io: &mut I,
    routed: bool,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<WirelessReading> {
    drain_io(io, 65, 4);
    let mut buf = [0u8; 65];
    let mut paired_pid = device.pid;

    if routed {
        let hello = build_ff0a_request(0x01);
        if !io.write_output(&hello, remaining_budget_ms(budget, 120).max(50)) {
            return None;
        }
        let mut matched = false;
        for _ in 0..5 {
            if budget.expired(cancel) {
                return None;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
                break;
            };
            if let Some(Ok((_vid, pid))) = parse_ff0a_hello_reply(&buf[..n]) {
                if pid != 0 {
                    paired_pid = pid;
                }
                matched = true;
                break;
            }
        }
        if !matched {
            return None;
        }
    }

    let attempts = if routed { 4 } else { 1 };
    let req = build_ff0a_request(if routed { 0x41 } else { 0x01 });
    for _ in 0..attempts {
        if budget.expired(cancel) {
            return None;
        }
        if !io.write_output(&req, remaining_budget_ms(budget, 120).max(50)) {
            return None;
        }
        for _ in 0..5 {
            if budget.expired(cancel) {
                return None;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
                break;
            };
            if let Some((pct, chg, _full)) = parse_8k_nordic_battery_reply(&buf[..n], routed) {
                let name = if device.product.trim().is_empty() {
                    keychron_model_name_by_pid(device.vid, paired_pid).to_owned()
                } else {
                    device.product.trim().to_owned()
                };
                return Some(reading_with_meta(
                    device.id("keychron"),
                    name,
                    percent_01(i32::from(pct)),
                    true,
                    chg,
                    BatterySource::Keyboard24gHid,
                    WirelessDeviceKind::Mouse,
                    None,
                ));
            }
        }
    }
    None
}

fn probe_zmk<I: KeychronIo>(
    device: &HidDevice,
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<WirelessReading> {
    let mut buf = [0u8; 33];
    let is_receiver = matches!(device.pid, 0xD026 | 0x1260);
    let mut target_pid = device.pid;

    if is_receiver {
        let req = build_b2_slots_request();
        if !io.write_output(&req, remaining_budget_ms(budget, 120).max(50)) {
            return None;
        }
        let mut slots_ok = false;
        for _ in 0..4 {
            if budget.expired(cancel) {
                return None;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
                break;
            };
            if let Some(slots) = parse_zmk_b2_slots(&buf[..n]) {
                if device.pid == 0xD026 {
                    if let Some(&(_, pid)) =
                        slots.iter().find(|&&(_, p)| p == KEYCHRON_NAPE_SLOT_PID)
                    {
                        target_pid = pid;
                        slots_ok = true;
                    }
                } else if !slots.is_empty() {
                    slots_ok = true;
                }
                break;
            }
        }
        if !slots_ok {
            return None;
        }
    }

    let req = build_zmk_a731_request();
    if !io.write_output(&req, remaining_budget_ms(budget, 120).max(50)) {
        return None;
    }
    for _ in 0..4 {
        if budget.expired(cancel) {
            return None;
        }
        let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
            break;
        };
        if let Some((pct, chg)) = parse_zmk_a731_reply(&buf[..n]) {
            let kind = if target_pid == 0x1260 {
                WirelessDeviceKind::Keyboard
            } else {
                WirelessDeviceKind::Mouse
            };
            let name = if device.product.trim().is_empty() {
                keychron_model_name_by_pid(device.vid, target_pid).to_owned()
            } else {
                device.product.trim().to_owned()
            };
            return Some(reading_with_meta(
                device.id("keychron"),
                name,
                percent_01(i32::from(pct)),
                true,
                chg,
                BatterySource::Keyboard24gHid,
                kind,
                None,
            ));
        }
    }
    None
}

fn probe_patched_qmk<I: KeychronIo>(
    device: &HidDevice,
    io: &mut I,
    sub: KeychronSubProtocol,
    backoff: &mut HashMap<String, Instant>,
    now: Instant,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<WirelessReading> {
    let key = device.path.to_ascii_lowercase();
    if let Some(&until) = backoff.get(&key)
        && now < until
    {
        return None;
    }
    let mut buf = [0u8; 33];
    let mut resolved_pid = device.pid;
    let mut passive_k10 = sub == KeychronSubProtocol::PatchedQmkK10HePassive;

    if sub == KeychronSubProtocol::Receiver1kQmk {
        let req = build_b2_slots_request();
        if !io.write_output(&req, remaining_budget_ms(budget, 120).max(50)) {
            return None;
        }
        let mut paired_patched = None;
        for _ in 0..4 {
            if budget.expired(cancel) {
                return None;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
                break;
            };
            if let Some(slots) = parse_qmk_1k_b2_slots(&buf[..n]) {
                for &(_, pid) in &slots {
                    if is_patched_qmk_direct_pid(pid) || pid == KEYCHRON_K10_HE_PID {
                        paired_patched = Some(pid);
                        break;
                    }
                }
                break;
            }
        }
        let Some(pid) = paired_patched else {
            // Stock QMK keyboard (`3434:0000_STOCK_KB`) stays deferred: never send 0xA4.
            return None;
        };
        resolved_pid = pid;
        passive_k10 = pid == KEYCHRON_K10_HE_PID;
    }

    if passive_k10 {
        for _ in 0..4 {
            if budget.expired(cancel) {
                break;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
                break;
            };
            if let Some((pct, chg, _full)) = parse_qmk_a4_reply(&buf[..n], true) {
                backoff.remove(&key);
                let name = if device.product.trim().is_empty() {
                    keychron_model_name_by_pid(device.vid, resolved_pid).to_owned()
                } else {
                    device.product.trim().to_owned()
                };
                return Some(reading_with_meta(
                    device.id("keychron"),
                    name,
                    percent_01(i32::from(pct)),
                    true,
                    chg,
                    BatterySource::Keyboard24gHid,
                    WirelessDeviceKind::Keyboard,
                    None,
                ));
            }
        }
        if backoff.len() >= 64 {
            backoff.clear();
        }
        backoff.insert(key, now + K10_HE_SILENT_BACKOFF);
        return None;
    }

    let req = build_qmk_a4_request();
    for _ in 0..2 {
        if budget.expired(cancel) {
            break;
        }
        if !io.write_output(&req, remaining_budget_ms(budget, 120).max(50)) {
            break;
        }
        for _ in 0..4 {
            if budget.expired(cancel) {
                break;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
                break;
            };
            if let Some((pct, chg, _full)) = parse_qmk_a4_reply(&buf[..n], false) {
                backoff.remove(&key);
                let name = if device.product.trim().is_empty() {
                    keychron_model_name_by_pid(device.vid, resolved_pid).to_owned()
                } else {
                    device.product.trim().to_owned()
                };
                return Some(reading_with_meta(
                    device.id("keychron"),
                    name,
                    percent_01(i32::from(pct)),
                    true,
                    chg,
                    BatterySource::Keyboard24gHid,
                    WirelessDeviceKind::Keyboard,
                    None,
                ));
            }
        }
    }
    if backoff.len() >= 64 {
        backoff.clear();
    }
    backoff.insert(key, now + QMK_SILENT_BACKOFF);
    None
}

fn probe_keychron_with_opener<F, I>(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
    backoff: &mut HashMap<String, Instant>,
    now: Instant,
    mut open_io: F,
) -> Vec<WirelessReading>
where
    F: FnMut(&HidDevice, KeychronSubProtocol) -> Option<I>,
    I: KeychronIo,
{
    if !devices
        .iter()
        .any(|d| match_keychron_collection(d).is_some())
    {
        return Vec::new();
    }
    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        let Some(sub) = match_keychron_collection(device) else {
            continue;
        };
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(mut io) = open_io(device, sub) else {
            continue;
        };
        let reading = match sub {
            KeychronSubProtocol::Legacy1k => probe_1k_legacy(device, &mut io, cancel, budget),
            KeychronSubProtocol::Link8kB306 => probe_8k_b306(device, &mut io, cancel, budget),
            KeychronSubProtocol::Link4k => probe_4k_link(device, &mut io, cancel, budget),
            KeychronSubProtocol::Nordic8k { routed } => {
                probe_8k_nordic(device, &mut io, routed, cancel, budget)
            }
            KeychronSubProtocol::Zmk => probe_zmk(device, &mut io, cancel, budget),
            KeychronSubProtocol::PatchedQmkDirect
            | KeychronSubProtocol::PatchedQmkK10HePassive
            | KeychronSubProtocol::Receiver1kQmk => {
                probe_patched_qmk(device, &mut io, sub, backoff, now, cancel, budget)
            }
        };
        if let Some(reading) = reading {
            seen.insert(device.id("hid"));
            result.push(reading);
        }
    }
    result
}

pub(crate) fn probe_keychron(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices
        .iter()
        .any(|d| match_keychron_collection(d).is_some())
    {
        return Vec::new();
    }
    let mut guard = qmk_backoff()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    probe_keychron_with_opener(
        devices,
        cancel,
        budget,
        seen,
        &mut guard,
        Instant::now(),
        |d, sub| {
            let session = match sub {
                KeychronSubProtocol::Legacy1k => HidSession::open(&d.path, true)?,
                KeychronSubProtocol::PatchedQmkK10HePassive => HidSession::open_read_only(&d.path)?,
                _ => HidSession::open(&d.path, false)?,
            };
            Some(HidKeychronIo { session })
        },
    )
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_keychron_reserved_device(device) {
        return;
    }
    let res = match match_keychron_collection(device) {
        Some(KeychronSubProtocol::Legacy1k) => Ok("1k_legacy_5106"),
        Some(KeychronSubProtocol::Link8kB306) => Ok("8k_b306"),
        Some(KeychronSubProtocol::Link4k) => Ok("4k_ff0a"),
        Some(KeychronSubProtocol::Nordic8k { routed: true }) => Ok("8k_nordic_rx"),
        Some(KeychronSubProtocol::Nordic8k { routed: false }) => Ok("8k_nordic_cable"),
        Some(KeychronSubProtocol::Zmk) => Ok("zmk_a731"),
        Some(KeychronSubProtocol::PatchedQmkDirect) => Ok("patched_qmk_a4"),
        Some(KeychronSubProtocol::PatchedQmkK10HePassive) => Ok("k10_he_passive"),
        Some(KeychronSubProtocol::Receiver1kQmk) => Ok("1k_qmk_b2"),
        None => {
            if !is_keychron_known_pid(device.vid, device.pid) {
                Err("stock_or_unlisted_pid")
            } else {
                Err("usage_page_or_length")
            }
        }
    };
    probe("Keychron", res);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[allow(clippy::too_many_arguments)]
    fn mock_dev(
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
            path: path.into(),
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

    struct MockKeychronIo {
        feature_ok: bool,
        feature_replies: VecDeque<Vec<u8>>,
        input_replies: VecDeque<Vec<u8>>,
        sent_features: Vec<Vec<u8>>,
        sent_outputs: Vec<Vec<u8>>,
    }

    impl MockKeychronIo {
        fn new() -> Self {
            Self {
                feature_ok: true,
                feature_replies: VecDeque::new(),
                input_replies: VecDeque::new(),
                sent_features: Vec::new(),
                sent_outputs: Vec::new(),
            }
        }
    }

    impl KeychronIo for MockKeychronIo {
        fn set_feature(&mut self, buf: &[u8]) -> bool {
            self.sent_features.push(buf.to_vec());
            self.feature_ok
        }

        fn get_feature(&mut self, buf: &mut [u8]) -> bool {
            let Some(rep) = self.feature_replies.pop_front() else {
                return false;
            };
            let n = buf.len().min(rep.len());
            buf[..n].copy_from_slice(&rep[..n]);
            true
        }

        fn write_output(&mut self, buf: &[u8], _timeout_ms: u32) -> bool {
            self.sent_outputs.push(buf.to_vec());
            true
        }

        fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
            if timeout_ms <= 30 {
                return None;
            }
            let rep = self.input_replies.pop_front()?;
            let n = buf.len().min(rep.len());
            buf[..n].copy_from_slice(&rep[..n]);
            Some(n)
        }

        fn sleep_ms(&mut self, _ms: u32, _budget: &Budget, _cancel: &AtomicBool) -> bool {
            true
        }
    }

    #[test]
    fn keychron_ff0a_4k_and_8k_nordic_wire_41_vectors() {
        // Wire §4.1 checksums: 01 00 81 01 -> 0x1E; 41 00 81 01 -> 0xDE
        let req_cable = build_ff0a_request(0x01);
        assert_eq!(req_cable[0..5], [0x00, 0x01, 0x00, 0x81, 0x01]);
        assert_eq!(req_cable[64], 0x1E);

        let req_rx = build_ff0a_request(0x41);
        assert_eq!(req_rx[0..5], [0x00, 0x41, 0x00, 0x81, 0x01]);
        assert_eq!(req_rx[64], 0xDE);

        // Worked vector 1 (4K D038): 41 00 00 01 00 01 48 ... -> 72%, charging=true, full=false
        let mut rep4k = [0u8; 64];
        rep4k[..7].copy_from_slice(&[0x41, 0x00, 0x00, 0x01, 0x00, 0x01, 0x48]);
        assert_eq!(parse_4k_battery_reply(&rep4k), Some((72, true, false)));
        // 4K full (state=2) and discharging (state=0) and bounds (0 / 101 / short / wrong echo)
        rep4k[5] = 2;
        rep4k[6] = 100;
        assert_eq!(parse_4k_battery_reply(&rep4k), Some((100, true, true)));
        rep4k[5] = 0;
        rep4k[6] = 1;
        assert_eq!(parse_4k_battery_reply(&rep4k), Some((1, false, false)));
        rep4k[6] = 0;
        assert_eq!(parse_4k_battery_reply(&rep4k), None);
        rep4k[6] = 101;
        assert_eq!(parse_4k_battery_reply(&rep4k), None);
        rep4k[6] = 50;
        rep4k[0] = 0x01;
        assert_eq!(parse_4k_battery_reply(&rep4k), None);
        assert_eq!(parse_4k_battery_reply(&rep4k[..12]), None);

        // Worked vector 2 (8K-Nordic D05B):
        // Hello: 01 00 00 01 00 00 34 34 77 D0 -> (0x3434, 0xD077) G3 Air
        let mut hello = [0u8; 64];
        hello[..10].copy_from_slice(&[0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x34, 0x34, 0x77, 0xD0]);
        assert_eq!(parse_ff0a_hello_reply(&hello), Some(Ok((0x3434, 0xD077))));

        // Battery: 41 00 00 01 00 00 00 00 00 00 02 64 -> 100%, charging=true, full=true
        let mut rep8k = [0u8; 64];
        rep8k[..12].copy_from_slice(&[
            0x41, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x64,
        ]);
        assert_eq!(
            parse_8k_nordic_battery_reply(&rep8k, true),
            Some((100, true, true))
        );
        // State 3 -> discharging on 8K-Nordic (unlike 4K where 3 is charging!)
        rep8k[10] = 3;
        rep8k[11] = 55;
        assert_eq!(
            parse_8k_nordic_battery_reply(&rep8k, true),
            Some((55, false, false))
        );
        // Cable (routed=false) expects cmd 0x01
        rep8k[0] = 0x01;
        rep8k[10] = 1;
        assert_eq!(
            parse_8k_nordic_battery_reply(&rep8k, false),
            Some((55, true, false))
        );
        // Wrong echo / level 0 / level 101 / short rejected
        assert_eq!(parse_8k_nordic_battery_reply(&rep8k, true), None);
        rep8k[11] = 0;
        assert_eq!(parse_8k_nordic_battery_reply(&rep8k, false), None);
        rep8k[11] = 101;
        assert_eq!(parse_8k_nordic_battery_reply(&rep8k, false), None);
        assert_eq!(parse_8k_nordic_battery_reply(&rep8k[..11], false), None);

        // End-to-end 8K-Nordic receiver D05B resolves paired G3 Air name & 100% charging
        let d05b = mock_dev(
            0x3434,
            0xD05B,
            0xFF0A,
            0x0001,
            65,
            65,
            0,
            r"\\?\hid#vid_3434&pid_d05b#1",
        );
        let mut io = MockKeychronIo::new();
        io.input_replies.push_back(hello.to_vec());
        let mut rep8k_full = [0u8; 64];
        rep8k_full[..12].copy_from_slice(&[
            0x41, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x64,
        ]);
        io.input_replies.push_back(rep8k_full.to_vec());
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let reading = probe_8k_nordic(&d05b, &mut io, true, &cancel, &budget)
            .expect("8K-Nordic D05B reading");
        assert_eq!(reading.name, "Keychron G3 Air");
        assert_eq!(reading.level_percent(), 100);
        assert!(reading.is_charging);
    }

    #[test]
    fn keychron_1k_8k_b306_zmk_and_qmk_vectors_and_stock_exclusion() {
        // 1K Legacy valid + bad VID + >100 + short
        let mut r1k = [0u8; 65];
        r1k[..13].copy_from_slice(&[
            0x51, 0x06, 0x01, 0x00, 0x34, 0x34, 0x32, 0xD0, 0x00, 0x00, 0x00, 0x4E, 0x01,
        ]);
        assert_eq!(parse_1k_feature_reply(&r1k), Some((0xD032, 78, true)));
        r1k[11] = 101;
        assert_eq!(parse_1k_feature_reply(&r1k), None);
        r1k[11] = 50;
        r1k[4] = 0x11;
        assert_eq!(parse_1k_feature_reply(&r1k), None);
        assert_eq!(parse_1k_feature_reply(&r1k[..12]), None);

        // 8K B3 06 spec vector: B4 06 ... [20]=0xD2 -> 82%, charging=true; [20]=0x00 -> asleep None
        let mut r8k = [0u8; 64];
        r8k[0] = 0xB4;
        r8k[1] = 0x06;
        r8k[20] = 0xD2;
        assert_eq!(parse_8k_b306_reply(&r8k), Some((82, true)));
        r8k[20] = 0x00;
        assert_eq!(parse_8k_b306_reply(&r8k), None);
        r8k[20] = 0x65;
        assert_eq!(parse_8k_b306_reply(&r8k), None);
        assert_eq!(parse_8k_b306_reply(&r8k[..20]), None);

        // 8K B3 06 transport order: Feature fails -> Output fallback on FFC1:0001 succeeds
        let d_8k = mock_dev(
            0x3434,
            0xD028,
            0xFFC1,
            0x0001,
            64,
            64,
            64,
            r"\\?\hid#vid_3434&pid_d028#1",
        );
        assert_eq!(
            match_keychron_collection(&d_8k),
            Some(KeychronSubProtocol::Link8kB306)
        );
        let mut io = MockKeychronIo::new();
        io.feature_ok = false;
        let mut ok_8k = [0u8; 64];
        ok_8k[0] = 0xB4;
        ok_8k[1] = 0x06;
        ok_8k[20] = 0xD2;
        io.input_replies.push_back(ok_8k.to_vec());
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let reading = probe_8k_b306(&d_8k, &mut io, &cancel, &budget).expect("output fallback");
        assert_eq!(reading.level_percent(), 82);
        assert!(reading.is_charging);
        assert_eq!(io.sent_features.len(), 1);
        assert_eq!(io.sent_outputs.len(), 1);

        // Bridge receiver D05A rejects non-FFC1 interface 4
        let bridge_if4 = mock_dev(
            0x3434,
            0xD05A,
            0xFF00,
            0x0001,
            64,
            64,
            64,
            r"\\?\hid#vid_3434&pid_d05a&mi_04#1",
        );
        assert_eq!(match_keychron_collection(&bridge_if4), None);

        // ZMK B2 BE16 slots + A7 31 reply
        let mut zmk_b2 = [0u8; 33];
        zmk_b2[1] = 0xB2;
        zmk_b2[3..8].copy_from_slice(&[0x34, 0x34, 0x40, 0x04, 0x01]);
        assert_eq!(parse_zmk_b2_slots(&zmk_b2), Some(vec![(0x3434, 0x4004)]));
        let mut zmk_bat = [0u8; 33];
        zmk_bat[1..5].copy_from_slice(&[0xA7, 0x31, 0x5A, 0x01]);
        assert_eq!(parse_zmk_a731_reply(&zmk_bat), Some((90, true)));
        zmk_bat[3] = 101;
        assert_eq!(parse_zmk_a731_reply(&zmk_bat), None);

        // Patched QMK K5/K8 Max (0xA4) & K10 HE passive push ([0x04, 0x01] trailer)
        let mut qmk = [0u8; 33];
        qmk[1..8].copy_from_slice(&[0xA4, 0x46, 0x64, 0x0F, 0x01, 0x04, 0x01]);
        assert_eq!(parse_qmk_a4_reply(&qmk, true), Some((70, true, false)));
        qmk[5] = 0x02;
        assert_eq!(parse_qmk_a4_reply(&qmk, false), Some((70, true, true)));
        qmk[6] = 0x00;
        assert_eq!(parse_qmk_a4_reply(&qmk, true), None);

        // Stock QMK keyboard (unlisted 3434:0720 Q1 Max) is deferred / never matched
        let stock_kb = mock_dev(
            0x3434,
            0x0720,
            0xFF60,
            0x0061,
            33,
            33,
            0,
            r"\\?\hid#vid_3434&pid_0720#1",
        );
        assert_eq!(match_keychron_collection(&stock_kb), None);
        assert!(is_keychron_reserved_device(&stock_kb));
    }
}
