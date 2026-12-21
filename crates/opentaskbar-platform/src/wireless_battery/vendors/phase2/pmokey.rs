//! PMOKEY / `36B0` / URX Core75 / WOBKEY Rainy75 V2 (`VID 0x36B0`).
//!
//! Implements wire specification §4.8 (7 `implement` entries):
//! 1. URX Core75 (`36B0:3002`, product `"urx core75 wireless"`, `iface 1, FF60:0061`, 33B VIA `08 00 07`)
//! 2. PMO Hub (`36B0:3002` rx, cables `3009/3004/302B/3012`, `iface 1, FF60:0061`, 33B/65B):
//!    `START_COMM (AA 10)` -> `GET_BATTERY (AA 30)` -> ALWAYS `STOP_COMM (AA 11)`; silent backoff 30->300 s
//! 3. WOBKEY Rainy75 V2 (`36B0:3071` rx, `36B0:3075` cable, `FF60:0061`, 257B/257B):
//!    STRICTLY LISTEN-ONLY (`open_read_only`, NEVER writes), `BE BB <len> <pct> <state> .. ED`, 1 h retention.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const PMOKEY_VID: u16 = 0x36B0;
pub const PMO_SHARED_DONGLE_PID: u16 = 0x3002;
pub const PMO_CABLE_PIDS: &[u16] = &[0x3009, 0x3004, 0x302B, 0x3012];
pub const RAINY75_V2_RX_PID: u16 = 0x3071;
pub const RAINY75_V2_CABLE_PID: u16 = 0x3075;

const RAINY75_CACHE_TTL: Duration = Duration::from_hours(1);

#[derive(Clone, Copy)]
struct RainyCached {
    percent: u8,
    charging: bool,
    sampled_at: Instant,
}

#[derive(Clone, Copy)]
struct PmoBackoff {
    next_allowed: Instant,
    failures: u32,
}

static RAINY75_CACHE: OnceLock<Mutex<HashMap<String, RainyCached>>> = OnceLock::new();
static PMO_BACKOFF: OnceLock<Mutex<HashMap<String, PmoBackoff>>> = OnceLock::new();

fn rainy75_cache() -> &'static Mutex<HashMap<String, RainyCached>> {
    RAINY75_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pmo_backoff() -> &'static Mutex<HashMap<String, PmoBackoff>> {
    PMO_BACKOFF.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmokeyProtocol {
    UrxCore75,
    PmoHub { is_cable: bool, report_len: usize },
    Rainy75V2Passive,
}

fn normalized_product(product: &str) -> String {
    product
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub fn is_pmokey_reserved_device(device: &HidDevice) -> bool {
    device.vid == PMOKEY_VID
        && (device.pid == PMO_SHARED_DONGLE_PID
            || PMO_CABLE_PIDS.contains(&device.pid)
            || matches!(device.pid, RAINY75_V2_RX_PID | RAINY75_V2_CABLE_PID))
}

pub fn pmo_board_name(pid: u16) -> &'static str {
    match pid {
        0x3009 => "WOBKEY Wave 75",
        0x3004 => "PMO Aurora 80",
        0x302B => "PMO P75",
        0x3012 => "PMO 80",
        _ => "PMO Wireless Keyboard",
    }
}

pub fn match_pmokey_collection(device: &HidDevice) -> Option<PmokeyProtocol> {
    if device.vid != PMOKEY_VID || device.usage_page != 0xFF60 || device.usage != 0x0061 {
        return None;
    }

    if matches!(device.pid, RAINY75_V2_RX_PID | RAINY75_V2_CABLE_PID) {
        return (device.input_len == 257 && device.output_len == 257)
            .then_some(PmokeyProtocol::Rainy75V2Passive);
    }

    if !path_matches_interface(&device.path, 1) {
        return None;
    }

    if device.pid == PMO_SHARED_DONGLE_PID && device.input_len == 33 && device.output_len == 33 {
        let norm = normalized_product(&device.product);
        if norm == "urx core75 wireless" {
            return Some(PmokeyProtocol::UrxCore75);
        }
        if norm.contains("urx") || norm.contains("core75") {
            return None;
        }
        return Some(PmokeyProtocol::PmoHub {
            is_cable: false,
            report_len: 33,
        });
    }

    if PMO_CABLE_PIDS.contains(&device.pid) && device.input_len == 65 && device.output_len == 65 {
        return Some(PmokeyProtocol::PmoHub {
            is_cable: true,
            report_len: 65,
        });
    }

    None
}

// ---------------------------------------------------------------------------
// Pure builders & parsers
// ---------------------------------------------------------------------------

pub fn build_urx_request() -> [u8; 33] {
    let mut req = [0u8; 33];
    req[..4].copy_from_slice(&[0x00, 0x08, 0x00, 0x07]);
    req
}

pub fn parse_urx_reply(raw: &[u8]) -> Option<u8> {
    let r = if raw.len() == 33 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 4 || r[0..3] != [0x08, 0x00, 0x07] || r[3] > 100 {
        return None;
    }
    Some(r[3])
}

pub fn build_pmo_frame(cmd: u8, report_len: usize, payload_len: u8) -> Vec<u8> {
    let mut req = vec![0u8; report_len.max(33)];
    req[1] = 0xAA;
    req[2] = cmd;
    req[5] = payload_len;
    req
}

fn strip_pmo_zero(raw: &[u8]) -> &[u8] {
    if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0xAA {
        &raw[1..]
    } else {
        raw
    }
}

/// Parses PMO `START_COMM (AA 10)` reply: returns `Some(Option<paired_board_pid>)`.
pub fn parse_pmo_start_reply(raw: &[u8]) -> Option<Option<u16>> {
    let r = strip_pmo_zero(raw);
    if r.len() < 8 || r[0..4] != [0xAA, 0x10, 0x00, 0x00] || r[7] != 0x55 {
        return None;
    }
    let board_pid = if r.len() >= 13 && u16::from_le_bytes([r[9], r[10]]) == PMOKEY_VID {
        let pid = u16::from_le_bytes([r[11], r[12]]);
        (pid != 0).then_some(pid)
    } else {
        None
    };
    Some(board_pid)
}

/// Parses PMO `GET_BATTERY (AA 30)` reply (`r[7] == 0x55`, `r[8] <= 100`, no charging byte).
pub fn parse_pmo_battery_reply(raw: &[u8]) -> Option<u8> {
    let r = strip_pmo_zero(raw);
    if r.len() < 9 || r[0..4] != [0xAA, 0x30, 0x00, 0x00] || r[7] != 0x55 || r[8] > 100 {
        return None;
    }
    Some(r[8])
}

/// Parses strictly passive WOBKEY Rainy75 V2 (`36B0:3071/3075`) push notification:
/// `BE BB <len in {6,10,14}> <pct 1..=100> <state 0..=2> .. ED`.
pub fn parse_rainy75_v2_push(raw: &[u8]) -> Option<(u8, bool, bool)> {
    let r = if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0xBE {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 6 || r[0] != 0xBE || r[1] != 0xBB || !matches!(r[2], 0x06 | 0x0A | 0x0E) {
        return None;
    }
    let frame_len = usize::from(r[2]);
    if frame_len > r.len() || r[frame_len - 1] != 0xED {
        return None;
    }
    let pct = r[3];
    if !(1..=100).contains(&pct) || r[4] > 2 {
        return None;
    }
    let charging = r[4] == 2;
    let full = r[4] == 1;
    Some((pct, charging, full))
}

// ---------------------------------------------------------------------------
// Live probe
// ---------------------------------------------------------------------------

fn probe_pmo_hub_session(
    session: &HidSession,
    report_len: usize,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<(Option<u16>, u8)> {
    let payload_len = (report_len.saturating_sub(9)) as u8;
    let start_req = build_pmo_frame(0x10, report_len, payload_len);
    let bat_req = build_pmo_frame(0x30, report_len, 0x18);
    let stop_req = build_pmo_frame(0x11, report_len, payload_len);
    let mut buf = vec![0u8; report_len];

    let mut started = None;
    for _ in 0..2 {
        if budget.expired(cancel) {
            break;
        }
        if let Some(n) = session.transact(
            &start_req,
            &mut buf,
            remaining_budget_ms(budget, 200).max(50),
            |p| parse_pmo_start_reply(p).is_some(),
            cancel,
        ) && let Some(board_pid) = parse_pmo_start_reply(&buf[..n])
        {
            started = Some(board_pid);
            break;
        }
    }

    let result = if let Some(board_pid) = started
        && !budget.expired(cancel)
    {
        session
            .transact(
                &bat_req,
                &mut buf,
                remaining_budget_ms(budget, 220).max(50),
                |p| parse_pmo_battery_reply(p).is_some(),
                cancel,
            )
            .and_then(|n| parse_pmo_battery_reply(&buf[..n]))
            .map(|pct| (board_pid, pct))
    } else {
        None
    };

    // ALWAYS send STOP_COMM (`AA 11`) to close the session cleanly.
    let _ = session.write_report(&stop_req, 80) || session.set_output_report(&stop_req);
    result
}

pub(crate) fn probe_pmokey(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut matched: Vec<(u8, PmokeyProtocol, &HidDevice)> = Vec::new();
    for d in devices {
        if let Some(proto) = match_pmokey_collection(d) {
            // Cables polled before 3002 dongle so matching cable wins.
            let rank = match proto {
                PmokeyProtocol::PmoHub { is_cable: true, .. } => 0,
                PmokeyProtocol::UrxCore75 | PmokeyProtocol::Rainy75V2Passive => 1,
                PmokeyProtocol::PmoHub {
                    is_cable: false, ..
                } => 2,
            };
            matched.push((rank, proto, d));
        }
    }
    if matched.is_empty() {
        return Vec::new();
    }
    matched.sort_by_key(|&(rank, _, _)| rank);

    let now = Instant::now();
    let mut answered_cable_pids: HashSet<u16> = HashSet::new();
    let mut result = Vec::new();

    for (_, proto, device) in matched {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        match proto {
            PmokeyProtocol::UrxCore75 => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_urx_request();
                let mut buf = [0u8; 33];
                if let Some(n) = session.transact(
                    &req,
                    &mut buf,
                    remaining_budget_ms(budget, 220).max(50),
                    |p| parse_urx_reply(p).is_some(),
                    cancel,
                ) && let Some(pct) = parse_urx_reply(&buf[..n])
                {
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        device.id("kbd24g"),
                        "URX Core75 Wireless".to_owned(),
                        percent_01(i32::from(pct)),
                        true,
                        false,
                        BatterySource::Keyboard24gHid,
                        WirelessDeviceKind::Keyboard,
                        None,
                    ));
                }
            }
            PmokeyProtocol::PmoHub {
                is_cable,
                report_len,
            } => {
                let key = device.path.to_ascii_lowercase();
                if !is_cable {
                    let guard = pmo_backoff()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(st) = guard.get(&key)
                        && now < st.next_allowed
                    {
                        continue;
                    }
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                if let Some((paired_pid, pct)) =
                    probe_pmo_hub_session(&session, report_len, cancel, budget)
                {
                    if !is_cable {
                        pmo_backoff()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .remove(&key);
                        if let Some(pid) = paired_pid
                            && answered_cable_pids.contains(&pid)
                        {
                            seen.insert(device.id("hid"));
                            continue;
                        }
                    } else {
                        answered_cable_pids.insert(device.pid);
                    }
                    seen.insert(device.id("hid"));
                    let name = if let Some(pid) = paired_pid {
                        pmo_board_name(pid).to_owned()
                    } else if is_cable {
                        pmo_board_name(device.pid).to_owned()
                    } else if !device.product.trim().is_empty() {
                        device.product.trim().to_owned()
                    } else {
                        "PMO Wireless Keyboard".to_owned()
                    };
                    result.push(reading_with_meta(
                        device.id("kbd24g"),
                        name,
                        percent_01(i32::from(pct)),
                        true,
                        false,
                        BatterySource::Keyboard24gHid,
                        WirelessDeviceKind::Keyboard,
                        None,
                    ));
                } else if !is_cable {
                    let mut guard = pmo_backoff()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let failures = guard.get(&key).map_or(1, |s| s.failures.saturating_add(1));
                    let secs = (30u64 << failures.saturating_sub(1).min(4)).min(300);
                    if guard.len() >= 32 {
                        guard.clear();
                    }
                    guard.insert(
                        key,
                        PmoBackoff {
                            next_allowed: now + Duration::from_secs(secs),
                            failures,
                        },
                    );
                }
            }
            PmokeyProtocol::Rainy75V2Passive => {
                // STRICTLY LISTEN-ONLY: never write to Rainy75 V2 (can block indefinitely).
                let Some(session) = HidSession::open_read_only(&device.path) else {
                    continue;
                };
                let mut buf = [0u8; 257];
                let mut live = None;
                for _ in 0..4 {
                    if budget.expired(cancel) {
                        break;
                    }
                    let Some(n) =
                        session.read_report(&mut buf, remaining_budget_ms(budget, 80).max(50))
                    else {
                        break;
                    };
                    if let Some((pct, chg, full)) = parse_rainy75_v2_push(&buf[..n]) {
                        live = Some((pct, chg || full));
                        break;
                    }
                }
                let key = device.path.to_ascii_lowercase();
                let mut cache = rainy75_cache()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let resolved = if let Some((pct, chg)) = live {
                    if cache.len() >= 16 {
                        cache.clear();
                    }
                    cache.insert(
                        key,
                        RainyCached {
                            percent: pct,
                            charging: chg,
                            sampled_at: now,
                        },
                    );
                    Some((pct, chg))
                } else if let Some(entry) = cache.get(&key).copied() {
                    if now.saturating_duration_since(entry.sampled_at) <= RAINY75_CACHE_TTL {
                        Some((entry.percent, entry.charging))
                    } else {
                        cache.remove(&key);
                        None
                    }
                } else {
                    None
                };
                drop(cache);
                if let Some((pct, chg)) = resolved {
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        device.id("kbd24g"),
                        "WOBKEY Rainy75 V2".to_owned(),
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
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_pmokey_reserved_device(device) {
        return;
    }
    let res = match match_pmokey_collection(device) {
        Some(PmokeyProtocol::UrxCore75) => Ok("urx_core75"),
        Some(PmokeyProtocol::PmoHub { is_cable: true, .. }) => Ok("pmo_cable"),
        Some(PmokeyProtocol::PmoHub {
            is_cable: false, ..
        }) => Ok("pmo_dongle"),
        Some(PmokeyProtocol::Rainy75V2Passive) => Ok("rainy75v2_passive"),
        None => Err("usage_page_iface_or_length"),
    };
    probe("PMOKEY", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pmokey_spec_48_vectors_pmo_urx_and_rainy75_passive() {
        // PMO START reply -> paired 36B0:3009 Wave 75
        let start = [
            0xAA, 0x10, 0x00, 0x00, 0x18, 0x00, 0x00, 0x55, 0x00, 0xB0, 0x36, 0x09, 0x30,
        ];
        assert_eq!(parse_pmo_start_reply(&start), Some(Some(0x3009)));
        assert_eq!(pmo_board_name(0x3009), "WOBKEY Wave 75");

        // PMO GET_BATTERY reply: AA 30 00 00 18 00 00 55 5C -> 92%
        let bat = [0xAA, 0x30, 0x00, 0x00, 0x18, 0x00, 0x00, 0x55, 0x5C];
        assert_eq!(parse_pmo_battery_reply(&bat), Some(92));
        assert_eq!(
            parse_pmo_battery_reply(&[0xAA, 0x30, 0x00, 0x00, 0x18, 0, 0, 0x00, 0x5C]),
            None
        );

        // URX Core75: 08 00 07 40 -> 64%; 0xFF unsupported -> None
        assert_eq!(parse_urx_reply(&[0x08, 0x00, 0x07, 0x40]), Some(64));
        assert_eq!(parse_urx_reply(&[0x08, 0x00, 0x07, 0xFF]), None);

        // Rainy75 V2 passive push: BE BB 06 31 02 ED -> 49%, charging=true, full=false
        assert_eq!(
            parse_rainy75_v2_push(&[0xBE, 0xBB, 0x06, 0x31, 0x02, 0xED]),
            Some((49, true, false))
        );
        // Full state (r[4]==1)
        assert_eq!(
            parse_rainy75_v2_push(&[0x00, 0xBE, 0xBB, 0x06, 0x64, 0x01, 0xED]),
            Some((100, false, true))
        );
        // Negative vector: BE BB 04 ED -> reject
        assert_eq!(parse_rainy75_v2_push(&[0xBE, 0xBB, 0x04, 0xED]), None);
    }
}
