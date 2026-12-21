//! Phase 1 keyboard protocol fixes:
//! - SS1: SteelSeries Apex Pro Mini / TKL 2023 listen-only `GetInputReport(0)` on `FFC1:0001`
//! - K1: `3554:FA09` / `3554:FB40` BY 20-byte keyboard protocol (`13 4A 01 ... 5E`) with idle guard
//! - K2: `3151:4011` / `3151:4015` Rongyuan dual-slot Feature `0xF7` with cable-present charging
//! - K3: NuPhy `19F5` (NuPhyIO strict validation, passive Halo96 V2 `3247`, SONiX `3245`/`32F5`)

#![allow(clippy::cast_lossless)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::*;
use crate::wireless_vendors_ext::{
    NUPHY_VID, build_nuphy_request, is_valid_nuphy_reply, nuphy_model_name, parse_nuphy_reply,
};

// ---------------------------------------------------------------------------
// Shared interface-number helper
// ---------------------------------------------------------------------------

fn path_matches_interface(path: &str, expected_mi: u8) -> bool {
    let lower = path.to_ascii_lowercase();
    if !lower.contains("&mi_") {
        return true;
    }
    let needle = format!("&mi_{expected_mi:02x}");
    lower.contains(&needle)
}

// ---------------------------------------------------------------------------
// SS1: SteelSeries Apex Keyboards (1038:1624, 1626, 1630, 1632 — Listen-Only)
// ---------------------------------------------------------------------------

pub const STEELSERIES_VID: u16 = 0x1038;
pub const STEELSERIES_APEX_USAGE_PAGE: u16 = 0xFFC1;
pub const STEELSERIES_APEX_USAGE: u16 = 0x0001;
pub const STEELSERIES_APEX_REPORT_LEN: usize = 65;

pub const SS_APEX_MINI_RX_PID: u16 = 0x1624;
pub const SS_APEX_MINI_CABLE_PID: u16 = 0x1626;
pub const SS_APEX_TKL_2023_RX_PID: u16 = 0x1630;
pub const SS_APEX_TKL_2023_CABLE_PID: u16 = 0x1632;

const APEX_CACHE_TTL: Duration = Duration::from_secs(3600);

#[derive(Clone, Copy)]
struct ApexCachedLevel {
    percent: u8,
    charging: bool,
    sampled_at: Instant,
}

static APEX_CACHE: OnceLock<Mutex<HashMap<&'static str, ApexCachedLevel>>> = OnceLock::new();

fn apex_cache() -> &'static Mutex<HashMap<&'static str, ApexCachedLevel>> {
    APEX_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn is_steelseries_apex_pid(pid: u16) -> bool {
    matches!(
        pid,
        SS_APEX_MINI_RX_PID
            | SS_APEX_MINI_CABLE_PID
            | SS_APEX_TKL_2023_RX_PID
            | SS_APEX_TKL_2023_CABLE_PID
    )
}

pub fn is_steelseries_apex_collection(device: &HidDevice) -> bool {
    if device.vid != STEELSERIES_VID || !is_steelseries_apex_pid(device.pid) {
        return false;
    }
    if device.usage_page != STEELSERIES_APEX_USAGE_PAGE
        || device.usage != STEELSERIES_APEX_USAGE
        || usize::from(device.input_len) != STEELSERIES_APEX_REPORT_LEN
    {
        return false;
    }
    if device.pid == SS_APEX_TKL_2023_RX_PID && !path_matches_interface(&device.path, 4) {
        return false;
    }
    true
}

fn apex_pair_info(pid: u16) -> Option<(&'static str, u16, u16, &'static str)> {
    match pid {
        SS_APEX_MINI_RX_PID | SS_APEX_MINI_CABLE_PID => Some((
            "apex_pro_mini",
            SS_APEX_MINI_RX_PID,
            SS_APEX_MINI_CABLE_PID,
            "Apex Pro Mini Wireless",
        )),
        SS_APEX_TKL_2023_RX_PID | SS_APEX_TKL_2023_CABLE_PID => Some((
            "apex_pro_tkl_2023",
            SS_APEX_TKL_2023_RX_PID,
            SS_APEX_TKL_2023_CABLE_PID,
            "Apex Pro TKL Wireless",
        )),
        _ => None,
    }
}

/// Parses a 65-byte listen-only `GetInputReport(0)` buffer from SteelSeries Apex keyboards:
/// `r[0] == 0x00 && r[1] == 0x12`, `v = r[2] & 0x7F` in `1..=21` -> `(v - 1) * 5%`,
/// `charging = (r[2] & 0x80 != 0) || cable_present`.
pub fn parse_steelseries_apex_input_report(raw: &[u8], cable_present: bool) -> Option<(u8, bool)> {
    if raw.len() < 3 || raw[0] != 0x00 || raw[1] != 0x12 {
        return None;
    }
    let v = raw[2] & 0x7F;
    if !(1..=21).contains(&v) {
        return None;
    }
    let percent = (v - 1) * 5;
    let charging = (raw[2] & 0x80) != 0 || cable_present;
    Some((percent, charging))
}

/// Read-only transport for SteelSeries Apex: intentionally exposes NO write method (Bug SS1).
trait SteelSeriesApexIo {
    fn get_input_report(&mut self, buffer: &mut [u8]) -> bool;
}

struct HidApexIo {
    session: HidSession,
}

impl SteelSeriesApexIo for HidApexIo {
    fn get_input_report(&mut self, buffer: &mut [u8]) -> bool {
        self.session.get_input_report(buffer)
    }
}

struct ApexPairEntry<'a> {
    cable: Option<&'a HidDevice>,
    rx: Option<&'a HidDevice>,
    rx_pid: u16,
    cable_pid: u16,
    default_name: &'static str,
}

fn probe_steelseries_apex_with_opener<F, I>(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
    cache_map: &mut HashMap<&'static str, ApexCachedLevel>,
    now: Instant,
    mut open_io: F,
) -> Vec<WirelessReading>
where
    F: FnMut(&HidDevice) -> Option<I>,
    I: SteelSeriesApexIo,
{
    let mut present_pids: HashSet<u16> = HashSet::new();
    for d in devices {
        if d.vid == STEELSERIES_VID && is_steelseries_apex_pid(d.pid) {
            present_pids.insert(d.pid);
        }
    }

    let mut pairs: HashMap<&'static str, ApexPairEntry<'_>> = HashMap::new();
    let mut pair_order: Vec<&'static str> = Vec::new();

    for d in devices {
        if !is_steelseries_apex_collection(d) {
            continue;
        }
        let Some((pair_key, rx_pid, cable_pid, default_name)) = apex_pair_info(d.pid) else {
            continue;
        };
        let entry = pairs.entry(pair_key).or_insert_with(|| {
            pair_order.push(pair_key);
            ApexPairEntry {
                cable: None,
                rx: None,
                rx_pid,
                cable_pid,
                default_name,
            }
        });
        if d.pid == cable_pid {
            if entry.cable.is_none() {
                entry.cable = Some(d);
            }
        } else if entry.rx.is_none() {
            entry.rx = Some(d);
        }
    }

    let mut result = Vec::new();
    for pair_key in pair_order {
        if budget.expired(cancel) {
            break;
        }
        let entry = &pairs[pair_key];
        let (cable_dev, rx_dev, rx_pid, cable_pid, default_name) = (
            entry.cable,
            entry.rx,
            entry.rx_pid,
            entry.cable_pid,
            entry.default_name,
        );
        let cable_present = present_pids.contains(&cable_pid);
        // Poll cable first (cable level wins if present), then receiver.
        let mut live: Option<(u8, bool)> = None;
        for candidate in [cable_dev, rx_dev].into_iter().flatten() {
            if budget.expired(cancel) {
                break;
            }
            if let Some(mut io) = open_io(candidate) {
                let mut buf = [0u8; STEELSERIES_APEX_REPORT_LEN];
                buf[0] = 0x00;
                if io.get_input_report(&mut buf)
                    && let Some(parsed) = parse_steelseries_apex_input_report(&buf, cable_present)
                {
                    live = Some(parsed);
                    break;
                }
            }
        }

        let resolved = if let Some((pct, chg)) = live {
            cache_map.insert(
                pair_key,
                ApexCachedLevel {
                    percent: pct,
                    charging: chg,
                    sampled_at: now,
                },
            );
            Some((pct, chg))
        } else if let Some(cached) = cache_map.get_mut(pair_key) {
            if now.saturating_duration_since(cached.sampled_at) <= APEX_CACHE_TTL {
                // Clear cached charging bit once the cable is unplugged!
                cached.charging = cable_present;
                Some((cached.percent, cached.charging))
            } else {
                cache_map.remove(pair_key);
                None
            }
        } else {
            None
        };

        if let Some((pct, chg)) = resolved {
            for candidate in [cable_dev, rx_dev].into_iter().flatten() {
                seen.insert(candidate.id("hid"));
            }
            let primary = cable_dev.or(rx_dev);
            let name = primary
                .map(|d| d.product.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(default_name)
                .to_owned();
            // Stable pair ID anchored on the wireless receiver PID so cable + receiver dedup.
            let id = format!(
                "steelseries:{STEELSERIES_VID:04X}:{rx_pid:04X}:{}",
                pair_key.to_ascii_uppercase()
            );
            result.push(reading_with_meta(
                id,
                name,
                percent_01(i32::from(pct)),
                true,
                chg,
                BatterySource::SteelSeriesHid,
                WirelessDeviceKind::Keyboard,
                None,
            ));
        }
    }
    result
}

pub(crate) fn probe_steelseries_apex_keyboards(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut guard = apex_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    probe_steelseries_apex_with_opener(
        devices,
        cancel,
        budget,
        seen,
        &mut guard,
        Instant::now(),
        |d| HidSession::open(&d.path, true).map(|session| HidApexIo { session }),
    )
}

// ---------------------------------------------------------------------------
// K1: BY 20-Byte Keyboards (3554:FA09, 3554:FB40 on iface 1 FF02:0002, exact 20B)
// ---------------------------------------------------------------------------

pub const BY20_VID: u16 = 0x3554;
pub const BY20_FA09_PID: u16 = 0xFA09;
pub const BY20_FB40_PID: u16 = 0xFB40;
pub const BY20_USAGE_PAGE: u16 = 0xFF02;
pub const BY20_USAGE: u16 = 0x0002;
pub const BY20_REPORT_LEN: usize = 20;
const BY20_IDLE_GUARD_MS: u32 = 30_000;
const K673_MODEL_SIGNATURE: [u8; 6] = [0x03, 0x00, 0x00, 0x00, 0x00, 0xBA];

fn sum8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
}

#[repr(C)]
struct LastInputInfo {
    cb_size: u32,
    dw_time: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount() -> u32;
}

fn windows_user_idle_ms() -> Option<u32> {
    let mut info = LastInputInfo {
        cb_size: std::mem::size_of::<LastInputInfo>() as u32,
        dw_time: 0,
    };
    if unsafe { GetLastInputInfo(&raw mut info) } == 0 {
        return None;
    }
    let now = unsafe { GetTickCount() };
    Some(now.wrapping_sub(info.dw_time))
}

#[derive(Clone, Copy)]
struct BackoffState {
    next_allowed: Instant,
    failures: u32,
}

static BY20_BACKOFF: OnceLock<Mutex<HashMap<String, BackoffState>>> = OnceLock::new();
static K673_CONFIRMED_PATHS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn by20_backoff() -> &'static Mutex<HashMap<String, BackoffState>> {
    BY20_BACKOFF.get_or_init(|| Mutex::new(HashMap::new()))
}

fn k673_confirmed_paths() -> &'static Mutex<HashSet<String>> {
    K673_CONFIRMED_PATHS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn by20_backoff_duration(failures: u32) -> Duration {
    let mins = (5u64 << failures.saturating_sub(1).min(4)).min(60);
    Duration::from_secs(mins * 60)
}

/// Strictly gates `3554:FA09` and `3554:FB40` 20-byte keyboards (17-byte devices remain CompX mice).
pub fn is_by_20b_keyboard_collection(device: &HidDevice) -> bool {
    device.vid == BY20_VID
        && matches!(device.pid, BY20_FA09_PID | BY20_FB40_PID)
        && device.usage_page == BY20_USAGE_PAGE
        && device.usage == BY20_USAGE
        && usize::from(device.input_len) == BY20_REPORT_LEN
        && usize::from(device.output_len) == BY20_REPORT_LEN
        && path_matches_interface(&device.path, 1)
}

/// Builds a 20-byte BY battery query: `[0x13, 0x4A, pkt, 0.., sum(0..19)]` (`pkt=1` -> `chk=0x5E`).
pub fn build_by20_request(pkt: u8) -> [u8; BY20_REPORT_LEN] {
    let mut req = [0u8; BY20_REPORT_LEN];
    req[0] = 0x13;
    req[1] = 0x4A;
    req[2] = pkt;
    req[19] = sum8(&req[..19]);
    req
}

/// Builds the 20-byte Redragon UCAL K673 PRO identify request (`13 05 01 00 ... 19`, wire §4.3).
pub fn build_k673_identify_request() -> [u8; BY20_REPORT_LEN] {
    let mut req = [0u8; BY20_REPORT_LEN];
    req[0] = 0x13;
    req[1] = 0x05;
    req[2] = 0x01;
    req[19] = sum8(&req[..19]);
    req
}

/// Validates a 20-byte Redragon UCAL K673 PRO identify reply (`3554:FA09`, wire §4.3):
/// `r.len == 20 && r[0..4] == [0x13, 0x05, 0x01, 0x00] && r[19] == sum8(r[0..19])`
/// and model signature `r[5..11] == [0x03, 0x00, 0x00, 0x00, 0x00, 0xBA]`.
pub fn is_k673_identify_reply(raw: &[u8]) -> bool {
    raw.len() == BY20_REPORT_LEN
        && raw[0..4] == [0x13, 0x05, 0x01, 0x00]
        && raw[5..11] == K673_MODEL_SIGNATURE
        && raw[19] == sum8(&raw[..19])
}

/// Parses a 20-byte passive Redragon UCAL K673 PRO battery notification (`3554:FA09`, wire §4.3):
/// `r.len == 20 && r[0..6] == [0x13, 0x0A, 0x01, 0x00, 0x04, 0x05] && r[19] == sum8(r[0..19])`,
/// `percent = r[6]` (`<= 100`), `charging = (r[7] & 0x10) != 0`.
pub fn parse_k673_battery_push(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() != BY20_REPORT_LEN
        || raw[0..6] != [0x13, 0x0A, 0x01, 0x00, 0x04, 0x05]
        || raw[19] != sum8(&raw[..19])
    {
        return None;
    }
    let level = raw[6];
    if level > 100 {
        return None;
    }
    let charging = (raw[7] & 0x10) != 0;
    Some((level, charging))
}

/// Parses a 20-byte BY battery reply (`13 4A ...`).
/// Validates `r[0] == 0x13 && (r[1] & 0x7F) == 0x4A && r[5] in 1..=100` and additive checksum
/// `sum(r[0..19]) & 0xFF == r[19]` (allowing `r[19] == 0` on MCHOSE single-packet `r[2]==1, r[3]==0`).
pub fn parse_by20_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < BY20_REPORT_LEN || raw[0] != 0x13 || (raw[1] & 0x7F) != 0x4A {
        return None;
    }
    let expected_chk = sum8(&raw[..19]);
    let mchose_zero_chk = raw[19] == 0x00 && raw[2] == 0x01 && raw[3] == 0x00;
    if raw[19] != expected_chk && !mchose_zero_chk {
        return None;
    }
    let level = raw[5];
    if !(1..=100).contains(&level) {
        return None;
    }
    let charging = ((raw[6] >> 4) & 0x0F) == 1;
    Some((level, charging))
}

trait By20Io {
    fn transact_20(
        &mut self,
        req: &[u8; BY20_REPORT_LEN],
        expected_cmd: u8,
        timeout_ms: u32,
        cancel: &AtomicBool,
    ) -> Option<Vec<u8>>;

    fn read_report_20(&mut self, timeout_ms: u32) -> Option<Vec<u8>>;
}

struct HidBy20Io {
    session: HidSession,
}

impl By20Io for HidBy20Io {
    fn transact_20(
        &mut self,
        req: &[u8; BY20_REPORT_LEN],
        expected_cmd: u8,
        timeout_ms: u32,
        cancel: &AtomicBool,
    ) -> Option<Vec<u8>> {
        let mut resp = [0u8; BY20_REPORT_LEN];
        let len = self.session.transact(
            req,
            &mut resp,
            timeout_ms,
            |pkt| pkt.len() >= BY20_REPORT_LEN && pkt[0] == 0x13 && (pkt[1] & 0x7F) == expected_cmd,
            cancel,
        )?;
        Some(resp[..len].to_vec())
    }

    fn read_report_20(&mut self, timeout_ms: u32) -> Option<Vec<u8>> {
        let mut resp = [0u8; BY20_REPORT_LEN];
        let len = self.session.read_report(&mut resp, timeout_ms)?;
        Some(resp[..len].to_vec())
    }
}

fn listen_k673_push<I: By20Io>(
    io: &mut I,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<(u8, bool)> {
    for _ in 0..4 {
        if budget.expired(cancel) {
            break;
        }
        let Some(pkt) = io.read_report_20(60) else {
            break;
        };
        if let Some(val) = parse_k673_battery_push(&pkt) {
            return Some(val);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn probe_by20_with_io<F, I>(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
    idle_ms: Option<u32>,
    backoff: &mut HashMap<String, BackoffState>,
    k673_confirmed: &mut HashSet<String>,
    now: Instant,
    mut open_io: F,
) -> Vec<WirelessReading>
where
    F: FnMut(&HidDevice, bool) -> Option<I>,
    I: By20Io,
{
    let user_idle = idle_ms.is_some_and(|ms| ms >= BY20_IDLE_GUARD_MS);
    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_by_20b_keyboard_collection(device) || seen.contains(&device.id("hid")) {
            continue;
        }
        let path_key = device.path.to_ascii_lowercase();

        // Confirmed Redragon UCAL K673 PRO (3554:FA09): listen passively for 13 0A 01 00 04 05
        // notifications without sending active writes (safe even when user is idle).
        if device.pid == BY20_FA09_PID && k673_confirmed.contains(&path_key) {
            if let Some(mut io) = open_io(device, true)
                && let Some((level, charging)) = listen_k673_push(&mut io, budget, cancel)
            {
                seen.insert(device.id("hid"));
                let name = if device.product.trim().is_empty() {
                    "Redragon UCAL K673 PRO".to_owned()
                } else {
                    device.product.trim().to_owned()
                };
                result.push(reading_with_meta(
                    device.id("kbd24g"),
                    name,
                    percent_01(i32::from(level)),
                    true,
                    charging,
                    BatterySource::Keyboard24gHid,
                    WirelessDeviceKind::Keyboard,
                    None,
                ));
            }
            continue;
        }

        // Idle/sleep guard: suppress active BY / identify requests while user is idle >= 30 s.
        if user_idle {
            continue;
        }
        if let Some(state) = backoff.get(&path_key)
            && now < state.next_allowed
        {
            continue;
        }
        let Some(mut io) = open_io(device, false) else {
            continue;
        };
        let mut parsed = None;
        for pkt_idx in [0x01u8, 0x00u8] {
            if budget.expired(cancel) {
                break;
            }
            let req = build_by20_request(pkt_idx);
            if let Some(reply) = io.transact_20(&req, 0x4A, 220, cancel)
                && let Some(val) = parse_by20_reply(&reply)
            {
                parsed = Some(val);
                break;
            }
        }
        if let Some((level, charging)) = parsed {
            backoff.remove(&path_key);
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                "2.4G Wireless Keyboard".to_owned()
            } else {
                device.product.trim().to_owned()
            };
            result.push(reading_with_meta(
                device.id("kbd24g"),
                name,
                percent_01(i32::from(level)),
                true,
                charging,
                BatterySource::Keyboard24gHid,
                WirelessDeviceKind::Keyboard,
                None,
            ));
            continue;
        }

        // On 3554:FA09, check Redragon UCAL K673 PRO identify (13 05 01 ... 19 -> signature
        // [03, 00, 00, 00, 00, BA]); once identified, switch to passive 13 0A/05 listening.
        if device.pid == BY20_FA09_PID && !budget.expired(cancel) {
            let id_req = build_k673_identify_request();
            if let Some(id_reply) = io.transact_20(&id_req, 0x05, 220, cancel)
                && is_k673_identify_reply(&id_reply)
            {
                backoff.remove(&path_key);
                if k673_confirmed.len() >= 64 {
                    k673_confirmed.clear();
                }
                k673_confirmed.insert(path_key);
                if let Some((level, charging)) = listen_k673_push(&mut io, budget, cancel) {
                    seen.insert(device.id("hid"));
                    let name = if device.product.trim().is_empty() {
                        "Redragon UCAL K673 PRO".to_owned()
                    } else {
                        device.product.trim().to_owned()
                    };
                    result.push(reading_with_meta(
                        device.id("kbd24g"),
                        name,
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::Keyboard24gHid,
                        WirelessDeviceKind::Keyboard,
                        None,
                    ));
                }
                continue;
            }
        }

        let failures = backoff
            .get(&path_key)
            .map_or(1, |s| s.failures.saturating_add(1));
        let wait = by20_backoff_duration(failures);
        if backoff.len() >= 64 && !backoff.contains_key(&path_key) {
            backoff.clear();
        }
        backoff.insert(
            path_key,
            BackoffState {
                next_allowed: now + wait,
                failures,
            },
        );
    }
    result
}

pub(crate) fn probe_by20_keyboards(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut backoff_guard = by20_backoff()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut k673_guard = k673_confirmed_paths()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    probe_by20_with_io(
        devices,
        cancel,
        budget,
        seen,
        windows_user_idle_ms(),
        &mut backoff_guard,
        &mut k673_guard,
        Instant::now(),
        |d, read_only| {
            let session = if read_only {
                HidSession::open_read_only(&d.path)?
            } else {
                HidSession::open(&d.path, false)?
            };
            Some(HidBy20Io { session })
        },
    )
}

// ---------------------------------------------------------------------------
// K2: Rongyuan Dual-Slot 3151:4011 + Cable Presence 3151:4015 (FFFF:0002 iface 2)
// ---------------------------------------------------------------------------

pub const RONGYUAN_VID: u16 = 0x3151;
pub const RONGYUAN_4011_PID: u16 = 0x4011;
pub const RONGYUAN_4015_CABLE_PID: u16 = 0x4015;
pub const RONGYUAN_USAGE_PAGE: u16 = 0xFFFF;
pub const RONGYUAN_USAGE: u16 = 0x0002;

static RONGYUAN_KB_LAST_LEVEL: OnceLock<Mutex<HashMap<String, u8>>> = OnceLock::new();

fn rongyuan_kb_cache() -> &'static Mutex<HashMap<String, u8>> {
    RONGYUAN_KB_LAST_LEVEL.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn is_rongyuan_phase1_pid(vid: u16, pid: u16) -> bool {
    vid == RONGYUAN_VID && matches!(pid, RONGYUAN_4011_PID | RONGYUAN_4015_CABLE_PID)
}

pub fn is_rongyuan_4011_collection(device: &HidDevice) -> bool {
    device.vid == RONGYUAN_VID
        && device.pid == RONGYUAN_4011_PID
        && device.usage_page == RONGYUAN_USAGE_PAGE
        && device.usage == RONGYUAN_USAGE
        && device.feature_len >= 9
        && path_matches_interface(&device.path, 2)
}

/// Builds Rongyuan `0xF7` Feature Report 0 (`[0x00, 0xF7, 0, 0, 0, 0, 0, 0, 0x08, 0..]`).
pub fn build_rongyuan_f7_request(feature_len: usize) -> Vec<u8> {
    let len = feature_len.max(65);
    let mut req = vec![0u8; len];
    req[0] = 0x00;
    req[1] = 0xF7;
    req[8] = 0x08; // (0xFF - 0xF7) & 0xFF
    req
}

/// Parses a Rongyuan `0xF7` dual-slot Feature reply with phantom-slot guard:
/// - Keyboard slot (`r[2]`): emitted only when `r[4] == 0 && (r[7] & 0x01) != 0 && r[2] in 1..=100`
/// - Mouse slot (`r[3]`): emitted only when `r[5] == 0 && (r[7] & 0x02) != 0 && r[3] in 1..=100`
pub fn parse_rongyuan_f7_reply(raw: &[u8]) -> (Option<u8>, Option<u8>) {
    if raw.len() < 8 || raw[0] != 0x00 {
        return (None, None);
    }
    let kb_pct = raw[2];
    let mouse_pct = raw[3];
    let kb_link = raw[4];
    let mouse_link = raw[5];
    let type_bitmap = raw[7];

    let kb = (kb_link == 0 && (type_bitmap & 0x01) != 0 && (1..=100).contains(&kb_pct))
        .then_some(kb_pct);
    let mouse = (mouse_link == 0 && (type_bitmap & 0x02) != 0 && (1..=100).contains(&mouse_pct))
        .then_some(mouse_pct);
    (kb, mouse)
}

trait RongyuanIo {
    fn set_feature(&mut self, data: &[u8]) -> bool;
    fn get_feature(&mut self, data: &mut [u8]) -> bool;
    fn sleep_ms(&mut self, ms: u32);
}

struct HidRongyuanIo {
    session: HidSession,
}

impl RongyuanIo for HidRongyuanIo {
    fn set_feature(&mut self, data: &[u8]) -> bool {
        self.session.set_feature(data)
    }

    fn get_feature(&mut self, data: &mut [u8]) -> bool {
        self.session.get_feature(data)
    }

    fn sleep_ms(&mut self, ms: u32) {
        std::thread::sleep(Duration::from_millis(u64::from(ms)));
    }
}

fn probe_rongyuan_with_io<F, I>(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
    kb_cache: &mut HashMap<String, u8>,
    mut open_io: F,
) -> Vec<WirelessReading>
where
    F: FnMut(&HidDevice) -> Option<I>,
    I: RongyuanIo,
{
    let cable_4015_present = devices
        .iter()
        .any(|d| d.vid == RONGYUAN_VID && d.pid == RONGYUAN_4015_CABLE_PID);
    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_rongyuan_4011_collection(device) || seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(mut io) = open_io(device) else {
            continue;
        };
        let feat_len = usize::from(device.feature_len).max(65);
        let req = build_rongyuan_f7_request(feat_len);
        if !io.set_feature(&req) {
            continue;
        }
        let mut reply = vec![0u8; feat_len];
        let mut got_nonzero = false;
        for _ in 0..3 {
            if budget.expired(cancel) {
                break;
            }
            io.sleep_ms(20);
            reply.fill(0);
            reply[0] = 0x00;
            if io.get_feature(&mut reply)
                && reply.len() >= 8
                && reply[2..=6].iter().any(|&b| b != 0)
            {
                got_nonzero = true;
                break;
            }
        }
        if !got_nonzero {
            continue;
        }
        let (kb_opt, mouse_opt) = parse_rongyuan_f7_reply(&reply);
        if kb_opt.is_some() || mouse_opt.is_some() {
            seen.insert(device.id("hid"));
        }
        let base_id = device.id("kbd24g");
        if let Some(kb_pct) = kb_opt {
            let kb_id = format!("{base_id}:KB");
            let name = if device.product.trim().is_empty() {
                "Rongyuan Wireless Keyboard".to_owned()
            } else {
                device.product.trim().to_owned()
            };
            if cable_4015_present {
                // Cable 3151:4015 present: mark charging and withhold inflated cell-voltage %
                // by reusing the last wireless % (or unknown sentinel -1.0 if never seen).
                let mut r = reading_with_meta(
                    kb_id.clone(),
                    name,
                    kb_cache
                        .get(&kb_id)
                        .map_or(0.0, |&pct| percent_01(i32::from(pct))),
                    true,
                    true,
                    BatterySource::Keyboard24gHid,
                    WirelessDeviceKind::Keyboard,
                    None,
                );
                if !kb_cache.contains_key(&kb_id) {
                    r.level_01 = -1.0;
                }
                result.push(r);
            } else {
                kb_cache.insert(kb_id.clone(), kb_pct);
                result.push(reading_with_meta(
                    kb_id,
                    name,
                    percent_01(i32::from(kb_pct)),
                    true,
                    false,
                    BatterySource::Keyboard24gHid,
                    WirelessDeviceKind::Keyboard,
                    None,
                ));
            }
        }
        if let Some(mouse_pct) = mouse_opt {
            result.push(reading_with_meta(
                format!("{base_id}:MS"),
                "Rongyuan Wireless Mouse".to_owned(),
                percent_01(i32::from(mouse_pct)),
                true,
                false,
                BatterySource::Keyboard24gHid,
                WirelessDeviceKind::Mouse,
                None,
            ));
        }
    }
    result
}

pub(crate) fn probe_rongyuan_4011(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut guard = rongyuan_kb_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    probe_rongyuan_with_io(devices, cancel, budget, seen, &mut guard, |d| {
        HidSession::open(&d.path, true).map(|session| HidRongyuanIo { session })
    })
}

// ---------------------------------------------------------------------------
// K3: NuPhy (NuPhyIO A011/324A/2620, Passive Halo96 V2 3247, SONiX 3245/32F5)
// ---------------------------------------------------------------------------

pub const NUPHY_WH80_USB_PID: u16 = 0xA011;
pub const NUPHY_WH80_RX_PID: u16 = 0x324A;
pub const NUPHY_KICK75_IO_RX_PID: u16 = 0x2620;
pub const NUPHY_HALO96_V2_PID: u16 = 0x3247;
pub const NUPHY_AIR75_V2_SONIX_PID: u16 = 0x3245;
pub const NUPHY_HALO75_V2_SONIX_PID: u16 = 0x32F5;

const HALO96_STEP_GAP: Duration = Duration::from_millis(500);
const HALO96_SAMPLE_TTL: Duration = Duration::from_secs(35);

pub fn is_nuphy_io_collection(device: &HidDevice) -> bool {
    if device.vid != NUPHY_VID
        || !matches!(
            device.pid,
            NUPHY_WH80_USB_PID | NUPHY_WH80_RX_PID | NUPHY_KICK75_IO_RX_PID
        )
    {
        return false;
    }
    if device.usage_page != 0x0001
        || device.usage != 0x0000
        || !matches!(device.input_len, 64 | 65)
        || !matches!(device.output_len, 64 | 65)
    {
        return false;
    }
    match device.pid {
        NUPHY_WH80_USB_PID => path_matches_interface(&device.path, 1),
        NUPHY_KICK75_IO_RX_PID => path_matches_interface(&device.path, 3),
        _ => true,
    }
}

pub fn is_nuphy_halo96_collection(device: &HidDevice) -> bool {
    device.vid == NUPHY_VID
        && device.pid == NUPHY_HALO96_V2_PID
        && device.usage_page == 0x000C
        && device.usage == 0x0001
        && device.input_len == 3
        && path_matches_interface(&device.path, 1)
}

pub fn is_nuphy_sonix_collection(device: &HidDevice) -> bool {
    device.vid == NUPHY_VID
        && matches!(
            device.pid,
            NUPHY_AIR75_V2_SONIX_PID | NUPHY_HALO75_V2_SONIX_PID
        )
        && device.usage_page == 0xFF60
        && device.usage == 0x0061
        && device.input_len == 33
        && device.output_len == 33
}

/// Standard SONiX 33-byte battery query: `[0x00, 0x20, 0x01, 0..0, 0x21]`.
pub fn build_sonix_2001_request() -> [u8; 33] {
    let mut req = [0u8; 33];
    req[0] = 0x00;
    req[1] = 0x20;
    req[2] = 0x01;
    req[32] = 0x21;
    req
}

/// Parses a standard SONiX `20 01 00 <pct>` reply (with or without leading `0x00` report ID).
pub fn parse_sonix_2001_reply(raw: &[u8]) -> Option<u8> {
    let r = if raw.len() >= 5 && raw[0] == 0x00 && raw[1] == 0x20 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 4 || r[0] != 0x20 || r[1] != 0x01 || r[2] != 0x00 || r[3] > 100 {
        return None;
    }
    Some(r[3])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Halo96Step {
    Start,
    ChargingPrefix,
    High,
    Low,
    Release,
}

/// Passive Consumer Control (`000C:0001`, iface 1, input_len == 3, report ID `0x03`) nibble
/// state machine for NuPhy Halo96 V2 custom QMK/VIA firmware (`19F5:3247`).
/// Wire §4.7 timing: `now - started_at <= 500 ms` from `0x000F` to `0x0007`, and `<= 500 ms`
/// from `0x0007` through `High`/`Low`/`Release`.
#[derive(Clone, Debug)]
pub struct Halo96NibbleDecoder {
    step: Halo96Step,
    charging: bool,
    level: u8,
    started_at: Option<Instant>,
    last_sample: Option<(u8, bool, Instant)>,
}

impl Default for Halo96NibbleDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Halo96NibbleDecoder {
    pub fn new() -> Self {
        Self {
            step: Halo96Step::Start,
            charging: false,
            level: 0,
            started_at: None,
            last_sample: None,
        }
    }

    pub fn feed(&mut self, report: &[u8], now: Instant) -> Option<(u8, bool)> {
        if report.len() < 3 || report[0] != 0x03 {
            return None;
        }
        let usage = u16::from_le_bytes([report[1], report[2]]);
        let within_gap = self
            .started_at
            .is_some_and(|t| now.saturating_duration_since(t) <= HALO96_STEP_GAP);

        match usage {
            0x000F => {
                self.step = Halo96Step::ChargingPrefix;
                self.charging = false;
                self.level = 0;
                self.started_at = Some(now);
                None
            }
            0x0007 => {
                self.charging = self.step == Halo96Step::ChargingPrefix && within_gap;
                self.level = 0;
                self.step = Halo96Step::High;
                self.started_at = Some(now);
                None
            }
            0x0008..=0x000E if self.step == Halo96Step::High && within_gap => {
                self.level = ((usage - 0x08) as u8) << 4;
                self.step = Halo96Step::Low;
                None
            }
            0x0010..=0x001F if self.step == Halo96Step::Low && within_gap => {
                self.level |= (usage - 0x10) as u8;
                self.step = Halo96Step::Release;
                None
            }
            0x0000 if self.step == Halo96Step::Release && within_gap => {
                let level = self.level;
                let charging = self.charging;
                self.reset();
                if level <= 100 {
                    self.last_sample = Some((level, charging, now));
                    Some((level, charging))
                } else {
                    None
                }
            }
            _ => {
                self.reset();
                None
            }
        }
    }

    pub fn cached_sample(&self, now: Instant) -> Option<(u8, bool)> {
        let (level, charging, sampled_at) = self.last_sample?;
        (now.saturating_duration_since(sampled_at) <= HALO96_SAMPLE_TTL)
            .then_some((level, charging))
    }

    fn reset(&mut self) {
        self.step = Halo96Step::Start;
        self.charging = false;
        self.level = 0;
        self.started_at = None;
    }
}

static HALO96_DECODERS: OnceLock<Mutex<HashMap<String, Halo96NibbleDecoder>>> = OnceLock::new();

fn halo96_decoders() -> &'static Mutex<HashMap<String, Halo96NibbleDecoder>> {
    HALO96_DECODERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Strictly read-only transport for passive Halo96 V2 (`19F5:3247`): no write method exists.
trait Halo96PassiveIo {
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize>;
}

struct HidHalo96PassiveIo {
    session: HidSession,
}

impl Halo96PassiveIo for HidHalo96PassiveIo {
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        self.session.read_report(buf, timeout_ms)
    }
}

fn probe_halo96_passive_with_io<I: Halo96PassiveIo>(
    device: &HidDevice,
    io: &mut I,
    decoder: &mut Halo96NibbleDecoder,
    budget: &Budget,
    cancel: &AtomicBool,
    now: Instant,
) -> Option<WirelessReading> {
    let mut buf = vec![0u8; usize::from(device.input_len).max(3)];
    let slice_deadline = Instant::now() + Duration::from_millis(250);
    let mut emitted = None;
    for _ in 0..8 {
        if budget.expired(cancel) || Instant::now() >= slice_deadline {
            break;
        }
        let Some(len) = io.read_input(&mut buf, 60) else {
            break;
        };
        if let Some(sample) = decoder.feed(&buf[..len], Instant::now()) {
            emitted = Some(sample);
        }
    }
    let (level, charging) = emitted.or_else(|| decoder.cached_sample(now))?;
    let name = if device.product.trim().is_empty() {
        nuphy_model_name(device.pid).to_owned()
    } else {
        device.product.trim().to_owned()
    };
    Some(reading_with_meta(
        device.id("kbd24g"),
        name,
        percent_01(i32::from(level)),
        true,
        charging,
        BatterySource::Keyboard24gHid,
        WirelessDeviceKind::Keyboard,
        None,
    ))
}

pub(crate) fn probe_nuphy_keyboards(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut result = Vec::new();

    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if device.vid != NUPHY_VID || seen.contains(&device.id("hid")) {
            continue;
        }
        let id = device.id("kbd24g");
        let name = if device.product.trim().is_empty() {
            nuphy_model_name(device.pid).to_owned()
        } else {
            device.product.trim().to_owned()
        };

        // 1. NuPhyIO (A011 / 324A / 2620 on 0001:0000 64/65B) with strict checksum + echo check
        if is_nuphy_io_collection(device) {
            let Some(session) = HidSession::open(&device.path, false) else {
                continue;
            };
            let out_len = usize::from(device.output_len).max(64);
            let in_len = usize::from(device.input_len).max(64);
            let req = build_nuphy_request(out_len);
            let mut resp = vec![0u8; in_len];
            if let Some(bytes) =
                session.transact(&req, &mut resp, 240, is_valid_nuphy_reply, cancel)
                && let Some(parsed) = parse_nuphy_reply(&resp[..bytes], device.pid, &id, &name)
            {
                seen.insert(device.id("hid"));
                result.push(reading_with_meta(
                    parsed.id,
                    parsed.name,
                    percent_01(parsed.level),
                    parsed.connected,
                    parsed.charging,
                    BatterySource::Keyboard24gHid,
                    WirelessDeviceKind::Keyboard,
                    None,
                ));
            }
            continue;
        }

        // 2. NuPhy Halo96 V2 (3247 on 000C:0001 — strictly passive listen-only)
        if is_nuphy_halo96_collection(device) {
            let Some(session) = HidSession::open_read_only(&device.path) else {
                continue;
            };
            let mut io = HidHalo96PassiveIo { session };
            let key = device.path.to_ascii_lowercase();
            let mut decoder = halo96_decoders()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&key)
                .cloned()
                .unwrap_or_default();
            let reading = probe_halo96_passive_with_io(
                device,
                &mut io,
                &mut decoder,
                budget,
                cancel,
                Instant::now(),
            );
            halo96_decoders()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(key, decoder);
            if let Some(reading) = reading {
                seen.insert(device.id("hid"));
                result.push(reading);
            }
            continue;
        }

        // 3. NuPhy SONiX receivers (3245 Air75 V2 / 32F5 Halo75 V2 on FF60:0061 33B)
        if is_nuphy_sonix_collection(device) {
            let Some(session) = HidSession::open(&device.path, false) else {
                continue;
            };
            let req = build_sonix_2001_request();
            let mut resp = [0u8; 33];
            if let Some(bytes) = session.transact(
                &req,
                &mut resp,
                250,
                |pkt| parse_sonix_2001_reply(pkt).is_some(),
                cancel,
            ) && let Some(level) = parse_sonix_2001_reply(&resp[..bytes])
            {
                seen.insert(device.id("hid"));
                result.push(reading_with_meta(
                    id,
                    name,
                    percent_01(i32::from(level)),
                    true,
                    false,
                    BatterySource::Keyboard24gHid,
                    WirelessDeviceKind::Keyboard,
                    None,
                ));
            }
        }
    }

    result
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
        product: &str,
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
            product: product.into(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    // --- SS1 tests ---

    struct MockApexIo {
        reply: [u8; 65],
        ok: bool,
    }

    impl SteelSeriesApexIo for MockApexIo {
        fn get_input_report(&mut self, buffer: &mut [u8]) -> bool {
            if !self.ok || buffer.len() < 65 {
                return false;
            }
            buffer[..65].copy_from_slice(&self.reply);
            true
        }
    }

    #[test]
    fn ss1_apex_spec_vectors_boundary_and_cable_cache_clearing() {
        // Spec vector: 00 12 13 -> (19 - 1) * 5 = 90%, discharging
        assert_eq!(
            parse_steelseries_apex_input_report(&[0x00, 0x12, 0x13], false),
            Some((90, false))
        );
        // Spec vector: 00 12 94 -> (20 - 1) * 5 = 95%, charging
        assert_eq!(
            parse_steelseries_apex_input_report(&[0x00, 0x12, 0x94], false),
            Some((95, true))
        );
        // Boundaries: v=1 -> 0%, v=21 -> 100%, v=0 and v=22 -> reject
        assert_eq!(
            parse_steelseries_apex_input_report(&[0x00, 0x12, 0x01], false),
            Some((0, false))
        );
        assert_eq!(
            parse_steelseries_apex_input_report(&[0x00, 0x12, 0x15], false),
            Some((100, false))
        );
        assert_eq!(
            parse_steelseries_apex_input_report(&[0x00, 0x12, 0x00], false),
            None
        );
        assert_eq!(
            parse_steelseries_apex_input_report(&[0x00, 0x12, 0x16], false),
            None
        );
        // Lighting event 00 BC 00 -> not battery
        assert_eq!(
            parse_steelseries_apex_input_report(&[0x00, 0xBC, 0x00], false),
            None
        );
        // Short frame -> reject
        assert_eq!(
            parse_steelseries_apex_input_report(&[0x00, 0x12], false),
            None
        );

        // Live cable + receiver flow: cable wins and marks charging, RGB event retains cache,
        // unplugging cable clears cached charging bit.
        let rx = mock_dev(
            STEELSERIES_VID,
            SS_APEX_TKL_2023_RX_PID,
            0xFFC1,
            0x0001,
            65,
            0,
            0,
            r"\\?\hid#vid_1038&pid_1630&mi_04#7&1",
            "Apex Pro TKL Wireless",
        );
        let cable = mock_dev(
            STEELSERIES_VID,
            SS_APEX_TKL_2023_CABLE_PID,
            0xFFC1,
            0x0001,
            65,
            0,
            0,
            r"\\?\hid#vid_1038&pid_1632&mi_04#7&2",
            "Apex Pro TKL Wireless",
        );
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let mut cache = HashMap::new();
        let now = Instant::now();

        // Poll 1: cable present (80% via v=17=0x11) + receiver (70% via v=15=0x0F) -> cable wins, charging=true
        let mut seen = HashSet::new();
        let r1 = probe_steelseries_apex_with_opener(
            &[rx.clone(), cable.clone()],
            &cancel,
            &budget,
            &mut seen,
            &mut cache,
            now,
            |d| {
                let mut rep = [0u8; 65];
                rep[0] = 0x00;
                rep[1] = 0x12;
                rep[2] = if d.pid == SS_APEX_TKL_2023_CABLE_PID {
                    0x11
                } else {
                    0x0F
                };
                Some(MockApexIo {
                    reply: rep,
                    ok: true,
                })
            },
        );
        assert_eq!(r1.len(), 1);
        assert_eq!(r1[0].level_percent(), 80);
        assert!(r1[0].is_charging);

        // Poll 2: cable unplugged, receiver returns RGB event 00 BC 00 -> cached 80% kept, charging CLEARED!
        let mut seen2 = HashSet::new();
        let r2 = probe_steelseries_apex_with_opener(
            std::slice::from_ref(&rx),
            &cancel,
            &budget,
            &mut seen2,
            &mut cache,
            now + Duration::from_secs(30),
            |_| {
                let mut rep = [0u8; 65];
                rep[1] = 0xBC;
                Some(MockApexIo {
                    reply: rep,
                    ok: true,
                })
            },
        );
        assert_eq!(r2.len(), 1);
        assert_eq!(r2[0].level_percent(), 80);
        assert!(!r2[0].is_charging);
    }

    // --- K1 tests ---

    struct MockBy20Io {
        reply_4a: Option<Vec<u8>>,
        reply_05: Option<Vec<u8>>,
        pushes: VecDeque<Vec<u8>>,
        sent: usize,
    }

    impl By20Io for MockBy20Io {
        fn transact_20(
            &mut self,
            req: &[u8; BY20_REPORT_LEN],
            expected_cmd: u8,
            _timeout_ms: u32,
            _cancel: &AtomicBool,
        ) -> Option<Vec<u8>> {
            self.sent += 1;
            match (req[1], expected_cmd) {
                (0x4A, 0x4A) => self.reply_4a.clone(),
                (0x05, 0x05) => self.reply_05.clone(),
                _ => None,
            }
        }

        fn read_report_20(&mut self, _timeout_ms: u32) -> Option<Vec<u8>> {
            self.pushes.pop_front()
        }
    }

    #[test]
    fn k1_by20_spec_vectors_checksum_idle_guard_and_17b_exclusion() {
        // Spec request vector: 13 4A 01 00 ... 5E
        let req = build_by20_request(0x01);
        assert_eq!(req[0], 0x13);
        assert_eq!(req[1], 0x4A);
        assert_eq!(req[2], 0x01);
        assert_eq!(req[19], 0x5E);

        // Spec reply vector (73%, chg): 13 4A 01 00 02 49 10 00 ... B9
        let mut rep = [0u8; 20];
        rep[..7].copy_from_slice(&[0x13, 0x4A, 0x01, 0x00, 0x02, 0x49, 0x10]);
        rep[19] = 0xB9;
        assert_eq!(parse_by20_reply(&rep), Some((73, true)));

        // MCHOSE single-packet zero checksum allowance (r[2]==1 && r[3]==0)
        let mut mchose = rep;
        mchose[6] = 0x00;
        mchose[19] = 0x00;
        assert_eq!(parse_by20_reply(&mchose), Some((73, false)));

        // Wrong checksum when not single-packet (r[3] != 0) -> reject
        let mut bad_chk = rep;
        bad_chk[19] ^= 0x01;
        assert_eq!(parse_by20_reply(&bad_chk), None);
        // Wrong echo / level 0 / level 101 / short -> reject
        let mut bad_cmd = rep;
        bad_cmd[1] = 0x05;
        assert_eq!(parse_by20_reply(&bad_cmd), None);
        let mut zero = [0u8; 20];
        zero[..6].copy_from_slice(&[0x13, 0x4A, 0x01, 0x00, 0x02, 0x00]);
        zero[19] = sum8(&zero[..19]);
        assert_eq!(parse_by20_reply(&zero), None);
        let mut over = zero;
        over[5] = 101;
        over[19] = sum8(&over[..19]);
        assert_eq!(parse_by20_reply(&over), None);
        assert_eq!(parse_by20_reply(&rep[..19]), None);

        // Strict 20B gating: 17B FA09 is NOT BY (stays CompX mouse), 20B FA09/FB40 IS BY
        let mouse_17 = mock_dev(
            BY20_VID,
            BY20_FA09_PID,
            0xFF02,
            0x0002,
            17,
            17,
            0,
            r"\\?\hid#vid_3554&pid_fa09&mi_01#7&1",
            "Mouse",
        );
        let kb_20 = mock_dev(
            BY20_VID,
            BY20_FA09_PID,
            0xFF02,
            0x0002,
            20,
            20,
            0,
            r"\\?\hid#vid_3554&pid_fa09&mi_01#7&2",
            "AULA F75",
        );
        assert!(!is_by_20b_keyboard_collection(&mouse_17));
        assert!(is_by_20b_keyboard_collection(&kb_20));

        // Idle guard (>= 30 s suppresses active query)
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let mut seen = HashSet::new();
        let mut backoff = HashMap::new();
        let mut k673_paths = HashSet::new();
        let idle_res = probe_by20_with_io(
            std::slice::from_ref(&kb_20),
            &cancel,
            &budget,
            &mut seen,
            Some(30_000),
            &mut backoff,
            &mut k673_paths,
            Instant::now(),
            |_, _| {
                Some(MockBy20Io {
                    reply_4a: Some(rep.to_vec()),
                    reply_05: None,
                    pushes: VecDeque::new(),
                    sent: 0,
                })
            },
        );
        assert_eq!(idle_res.len(), 0);

        // Active user -> succeeds
        let active_res = probe_by20_with_io(
            std::slice::from_ref(&kb_20),
            &cancel,
            &budget,
            &mut seen,
            Some(5_000),
            &mut backoff,
            &mut k673_paths,
            Instant::now(),
            |_, _| {
                Some(MockBy20Io {
                    reply_4a: Some(rep.to_vec()),
                    reply_05: None,
                    pushes: VecDeque::new(),
                    sent: 0,
                })
            },
        );
        assert_eq!(active_res.len(), 1);
        assert_eq!(active_res[0].level_percent(), 73);
        assert!(active_res[0].is_charging);
    }

    #[test]
    fn k1_redragon_k673_pro_identify_and_passive_push_wire_43() {
        // Wire §4.3 identify request: 13 05 01 00 ... 19
        let id_req = build_k673_identify_request();
        assert_eq!(id_req[0..4], [0x13, 0x05, 0x01, 0x00]);
        assert_eq!(id_req[19], 0x19);

        // Identify reply with signature [03, 00, 00, 00, 00, BA]
        let mut id_rep = [0u8; 20];
        id_rep[0..4].copy_from_slice(&[0x13, 0x05, 0x01, 0x00]);
        id_rep[5..11].copy_from_slice(&[0x03, 0x00, 0x00, 0x00, 0x00, 0xBA]);
        id_rep[19] = sum8(&id_rep[..19]);
        assert!(is_k673_identify_reply(&id_rep));

        // Wrong checksum / wrong signature / short frame -> reject
        let mut bad_id = id_rep;
        bad_id[19] ^= 0x01;
        assert!(!is_k673_identify_reply(&bad_id));
        let mut wrong_sig = id_rep;
        wrong_sig[10] = 0xBB;
        wrong_sig[19] = sum8(&wrong_sig[..19]);
        assert!(!is_k673_identify_reply(&wrong_sig));
        assert!(!is_k673_identify_reply(&id_rep[..19]));

        // Wire §4.3 worked test vector: 13 0A 01 00 04 05 62 10 00... 99 -> 98%, charging=true
        let mut push_vec = [0u8; 20];
        push_vec[0..8].copy_from_slice(&[0x13, 0x0A, 0x01, 0x00, 0x04, 0x05, 0x62, 0x10]);
        push_vec[19] = 0x99;
        assert_eq!(parse_k673_battery_push(&push_vec), Some((98, true)));

        // Boundaries: 0% discharging, 100% full, 101% rejected, wrong echo/checksum/length rejected
        let mut push_zero = [0u8; 20];
        push_zero[0..8].copy_from_slice(&[0x13, 0x0A, 0x01, 0x00, 0x04, 0x05, 0x00, 0x00]);
        push_zero[19] = sum8(&push_zero[..19]);
        assert_eq!(parse_k673_battery_push(&push_zero), Some((0, false)));

        let mut push_full = [0u8; 20];
        push_full[0..8].copy_from_slice(&[0x13, 0x0A, 0x01, 0x00, 0x04, 0x05, 0x64, 0x00]);
        push_full[19] = sum8(&push_full[..19]);
        assert_eq!(parse_k673_battery_push(&push_full), Some((100, false)));

        let mut push_over = push_full;
        push_over[6] = 101;
        push_over[19] = sum8(&push_over[..19]);
        assert_eq!(parse_k673_battery_push(&push_over), None);

        let mut bad_push_chk = push_vec;
        bad_push_chk[19] ^= 0x01;
        assert_eq!(parse_k673_battery_push(&bad_push_chk), None);

        let mut bad_push_echo = push_vec;
        bad_push_echo[5] = 0x06;
        bad_push_echo[19] = sum8(&bad_push_echo[..19]);
        assert_eq!(parse_k673_battery_push(&bad_push_echo), None);
        assert_eq!(parse_k673_battery_push(&push_vec[..19]), None);

        // End-to-end identify + passive listening (including read-only passive poll while idle)
        let k673 = mock_dev(
            BY20_VID,
            BY20_FA09_PID,
            0xFF02,
            0x0002,
            20,
            20,
            0,
            r"\\?\hid#vid_3554&pid_fa09&mi_01#7&k673",
            "",
        );
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let mut backoff = HashMap::new();
        let mut k673_paths = HashSet::new();

        // Poll 1: 13 4A unanswered -> 13 05 identifies K673 PRO -> push yields 98% charging
        let mut seen1 = HashSet::new();
        let r1 = probe_by20_with_io(
            std::slice::from_ref(&k673),
            &cancel,
            &budget,
            &mut seen1,
            Some(1_000),
            &mut backoff,
            &mut k673_paths,
            Instant::now(),
            |_, read_only| {
                assert!(!read_only);
                Some(MockBy20Io {
                    reply_4a: None,
                    reply_05: Some(id_rep.to_vec()),
                    pushes: VecDeque::from([push_vec.to_vec()]),
                    sent: 0,
                })
            },
        );
        assert_eq!(r1.len(), 1);
        assert_eq!(r1[0].name, "Redragon UCAL K673 PRO");
        assert_eq!(r1[0].level_percent(), 98);
        assert!(r1[0].is_charging);
        assert!(backoff.is_empty());
        assert!(k673_paths.contains(&k673.path.to_ascii_lowercase()));

        // Poll 2: already confirmed K673 PRO opens read-only and reads push even when idle >= 30 s
        let mut push_75 = [0u8; 20];
        push_75[0..8].copy_from_slice(&[0x13, 0x0A, 0x01, 0x00, 0x04, 0x05, 0x4B, 0x00]);
        push_75[19] = sum8(&push_75[..19]);
        let mut seen2 = HashSet::new();
        let mut opened_ro = false;
        let r2 = probe_by20_with_io(
            std::slice::from_ref(&k673),
            &cancel,
            &budget,
            &mut seen2,
            Some(60_000),
            &mut backoff,
            &mut k673_paths,
            Instant::now(),
            |_, read_only| {
                opened_ro = read_only;
                Some(MockBy20Io {
                    reply_4a: None,
                    reply_05: None,
                    pushes: VecDeque::from([push_75.to_vec()]),
                    sent: 0,
                })
            },
        );
        assert!(opened_ro);
        assert_eq!(r2.len(), 1);
        assert_eq!(r2[0].level_percent(), 75);
        assert!(!r2[0].is_charging);
        assert!(backoff.is_empty());
    }

    // --- K2 tests ---

    struct MockRongyuanIo {
        reply: Vec<u8>,
    }

    impl RongyuanIo for MockRongyuanIo {
        fn set_feature(&mut self, data: &[u8]) -> bool {
            data.len() >= 9 && data[0] == 0x00 && data[1] == 0xF7 && data[8] == 0x08
        }

        fn get_feature(&mut self, data: &mut [u8]) -> bool {
            let n = data.len().min(self.reply.len());
            data[..n].copy_from_slice(&self.reply[..n]);
            true
        }

        fn sleep_ms(&mut self, _ms: u32) {}
    }

    #[test]
    fn k2_rongyuan_spec_vectors_phantom_guard_and_cable_4015_charging() {
        let req = build_rongyuan_f7_request(65);
        assert_eq!(req.len(), 65);
        assert_eq!(&req[..9], &[0x00, 0xF7, 0, 0, 0, 0, 0, 0, 0x08]);

        // Spec vector: dual-slot 00 01 4D 3C 00 00 00 03 -> KB 77%, Mouse 60%
        assert_eq!(
            parse_rongyuan_f7_reply(&[0x00, 0x01, 0x4D, 0x3C, 0x00, 0x00, 0x00, 0x03]),
            (Some(77), Some(60))
        );
        // Spec vector: KB-only phantom guard 00 01 4D 00 00 00 01 01 -> KB 77%, Mouse None
        assert_eq!(
            parse_rongyuan_f7_reply(&[0x00, 0x01, 0x4D, 0x00, 0x00, 0x00, 0x01, 0x01]),
            (Some(77), None)
        );
        // Offline links or short frame -> None
        assert_eq!(
            parse_rongyuan_f7_reply(&[0x00, 0x01, 0x4D, 0x3C, 0x01, 0x01, 0x00, 0x03]),
            (None, None)
        );
        assert_eq!(parse_rongyuan_f7_reply(&[0x00, 0x01, 0x4D]), (None, None));

        // Cable 3151:4015 presence marks paired 4011 keyboard charging and retains cached %
        let rx = mock_dev(
            RONGYUAN_VID,
            RONGYUAN_4011_PID,
            0xFFFF,
            0x0002,
            0,
            0,
            65,
            r"\\?\hid#vid_3151&pid_4011&mi_02#7&1",
            "EPOMAKER TH80",
        );
        let cable = mock_dev(
            RONGYUAN_VID,
            RONGYUAN_4015_CABLE_PID,
            0xFF02,
            0x0002,
            64,
            64,
            0,
            r"\\?\hid#vid_3151&pid_4015&mi_01#7&2",
            "EPOMAKER TH80 Cable",
        );
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let mut kb_cache = HashMap::new();

        // Poll 1: wireless only -> 77% discharging, cached
        let mut seen1 = HashSet::new();
        let wireless = probe_rongyuan_with_io(
            std::slice::from_ref(&rx),
            &cancel,
            &budget,
            &mut seen1,
            &mut kb_cache,
            |_| {
                Some(MockRongyuanIo {
                    reply: vec![0x00, 0x01, 0x4D, 0x00, 0x00, 0x00, 0x01, 0x01],
                })
            },
        );
        assert_eq!(wireless.len(), 1);
        assert_eq!(wireless[0].level_percent(), 77);
        assert!(!wireless[0].is_charging);

        // Poll 2: cable 4015 attached (dongle reports inflated 100%) -> retains 77%, charging=true
        let mut seen2 = HashSet::new();
        let wired = probe_rongyuan_with_io(
            &[rx, cable],
            &cancel,
            &budget,
            &mut seen2,
            &mut kb_cache,
            |_| {
                Some(MockRongyuanIo {
                    reply: vec![0x00, 0x01, 0x64, 0x00, 0x00, 0x00, 0x01, 0x01],
                })
            },
        );
        assert_eq!(wired.len(), 1);
        assert_eq!(wired[0].level_percent(), 77);
        assert!(wired[0].is_charging);
    }

    // --- K3 tests ---

    struct MockHalo96Io {
        frames: VecDeque<[u8; 3]>,
    }

    impl Halo96PassiveIo for MockHalo96Io {
        fn read_input(&mut self, buf: &mut [u8], _timeout_ms: u32) -> Option<usize> {
            let f = self.frames.pop_front()?;
            buf[..3].copy_from_slice(&f);
            Some(3)
        }
    }

    #[test]
    fn k3_nuphy_io_halo96_passive_and_sonix_spec_vectors() {
        // NuPhyIO spec vector (78%, chg): AA 05 00 EF 01 20 00 00 CE 00 ...
        let mut nuphy = vec![0u8; 64];
        nuphy[..9].copy_from_slice(&[0xAA, 0x05, 0x00, 0xEF, 0x01, 0x20, 0x00, 0x00, 0xCE]);
        assert!(is_valid_nuphy_reply(&nuphy));
        let parsed = parse_nuphy_reply(&nuphy, NUPHY_WH80_RX_PID, "np:wh80", "").unwrap();
        assert_eq!(parsed.level, 78);
        assert!(parsed.charging);
        // Wrong checksum -> reject
        let mut bad_chk = nuphy.clone();
        bad_chk[3] = 0xEE;
        assert!(!is_valid_nuphy_reply(&bad_chk));
        // Wrong echo -> reject
        let mut bad_echo = nuphy.clone();
        bad_echo[5] = 0x21;
        bad_echo[3] = bad_echo[4..64].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert!(!is_valid_nuphy_reply(&bad_echo));
        // Short frame -> reject
        assert!(!is_valid_nuphy_reply(&nuphy[..32]));

        // Passive Halo96 V2 spec vector (85%, charging): 0F -> 07 -> 0D (80) -> 15 (|5=85) -> 00
        let halo_dev = mock_dev(
            NUPHY_VID,
            NUPHY_HALO96_V2_PID,
            0x000C,
            0x0001,
            3,
            0,
            0,
            r"\\?\hid#vid_19f5&pid_3247&mi_01#7&1",
            "NuPhy Halo96 V2",
        );
        assert!(is_nuphy_halo96_collection(&halo_dev));
        // Wire §4.7 strict gating: wrong interface (mi_00) or input_len != 3 rejected
        let mut wrong_iface = halo_dev.clone();
        wrong_iface.path = r"\\?\hid#vid_19f5&pid_3247&mi_00#7&1".into();
        assert!(!is_nuphy_halo96_collection(&wrong_iface));
        let mut wrong_len = halo_dev.clone();
        wrong_len.input_len = 4;
        assert!(!is_nuphy_halo96_collection(&wrong_len));

        // Wire §4.7 timing: 500 ms max from 0x000F->0x0007 and 500 ms total from 0x0007->Release
        let t0 = Instant::now();
        let mut timing_dec = Halo96NibbleDecoder::new();
        // 500 ms exactly from 0F->07 and 500 ms total from 07->Release succeeds
        assert_eq!(timing_dec.feed(&[0x03, 0x0F, 0x00], t0), None);
        let t_start = t0 + Duration::from_millis(500);
        assert_eq!(timing_dec.feed(&[0x03, 0x07, 0x00], t_start), None);
        assert_eq!(
            timing_dec.feed(&[0x03, 0x0D, 0x00], t_start + Duration::from_millis(200)),
            None
        );
        assert_eq!(
            timing_dec.feed(&[0x03, 0x15, 0x00], t_start + Duration::from_millis(400)),
            None
        );
        assert_eq!(
            timing_dec.feed(&[0x03, 0x00, 0x00], t_start + Duration::from_millis(500)),
            Some((85, true))
        );

        // 501 ms cumulative from 0x0007 to Release (> 500 ms even with <= 250 ms between steps) -> reject
        let mut slow_dec = Halo96NibbleDecoder::new();
        assert_eq!(slow_dec.feed(&[0x03, 0x07, 0x00], t0), None);
        assert_eq!(
            slow_dec.feed(&[0x03, 0x0D, 0x00], t0 + Duration::from_millis(200)),
            None
        );
        assert_eq!(
            slow_dec.feed(&[0x03, 0x15, 0x00], t0 + Duration::from_millis(400)),
            None
        );
        assert_eq!(
            slow_dec.feed(&[0x03, 0x00, 0x00], t0 + Duration::from_millis(501)),
            None
        );

        // 600 ms gap from 0x000F to 0x0007 clears charging prefix (still decodes discharging)
        let mut slow_prefix = Halo96NibbleDecoder::new();
        assert_eq!(slow_prefix.feed(&[0x03, 0x0F, 0x00], t0), None);
        let t_late = t0 + Duration::from_millis(600);
        assert_eq!(slow_prefix.feed(&[0x03, 0x07, 0x00], t_late), None);
        assert_eq!(slow_prefix.feed(&[0x03, 0x0D, 0x00], t_late), None);
        assert_eq!(slow_prefix.feed(&[0x03, 0x15, 0x00], t_late), None);
        assert_eq!(
            slow_prefix.feed(&[0x03, 0x00, 0x00], t_late),
            Some((85, false))
        );

        let mut io = MockHalo96Io {
            frames: VecDeque::from([
                [0x03, 0x0F, 0x00],
                [0x03, 0x07, 0x00],
                [0x03, 0x0D, 0x00],
                [0x03, 0x15, 0x00],
                [0x03, 0x00, 0x00],
            ]),
        };
        let mut decoder = Halo96NibbleDecoder::new();
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);
        let reading = probe_halo96_passive_with_io(
            &halo_dev,
            &mut io,
            &mut decoder,
            &budget,
            &cancel,
            Instant::now(),
        )
        .expect("Halo96 V2 passive sequence");
        assert_eq!(reading.level_percent(), 85);
        assert!(reading.is_charging);
        assert_eq!(reading.device_kind, WirelessDeviceKind::Keyboard);

        // SONiX NuPhy 3245 / 32F5 spec vectors
        let sreq = build_sonix_2001_request();
        assert_eq!(sreq[0], 0x00);
        assert_eq!(sreq[1], 0x20);
        assert_eq!(sreq[2], 0x01);
        assert_eq!(sreq[32], 0x21);
        let mut srep = [0u8; 33];
        srep[..5].copy_from_slice(&[0x00, 0x20, 0x01, 0x00, 0x58]);
        assert_eq!(parse_sonix_2001_reply(&srep), Some(88));
        // >100% rejected
        srep[4] = 0x65;
        assert_eq!(parse_sonix_2001_reply(&srep), None);
        // Wrong echo / short rejected
        srep[2] = 0x02;
        srep[4] = 0x50;
        assert_eq!(parse_sonix_2001_reply(&srep), None);
        assert_eq!(parse_sonix_2001_reply(&[0x20, 0x01, 0x00]), None);
    }
}
