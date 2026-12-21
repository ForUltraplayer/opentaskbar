//! Steam Controller 2026 (`28DE:1304` Proteus, `1305` Nereid, `1302` USB cable).
//!
//! Implements wire specification §5.10 (3 `implement` entries; `28DE:1142` legacy 2015 dongle
//! deferred):
//! - STRICTLY LISTEN-ONLY: never writes (safe in `listen_only` mode).
//! - Puck slots on interfaces `2, 3, 4, 5` (iface `6` is the puck itself — excluded).
//! - Battery report `0x43` (`len >= 15`): `r[2]` percent (`0..=100`), `r[1]` state (`1` batt,
//!   `2` chg, `4` done -> `charging=true, full=true`; `0`/`3` reject).
//! - Retains last reading up to 30 min while connected; clears immediately on disconnect report
//!   `0x79` or `0x46` with `r[1] == 1`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::phase2::{path_interface_number, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const VALVE_VID: u16 = 0x28DE;
pub const STEAM_2026_CABLE_PID: u16 = 0x1302;
pub const STEAM_2026_PROTEUS_PID: u16 = 0x1304;
pub const STEAM_2026_NEREID_PID: u16 = 0x1305;
pub const STEAM_2015_DEFERRED_PID: u16 = 0x1142;

const STEAM_CACHE_TTL: Duration = Duration::from_mins(30);

#[derive(Clone, Copy)]
struct SteamCached {
    percent: u8,
    charging: bool,
    sampled_at: Instant,
}

static STEAM_CACHE: OnceLock<Mutex<HashMap<String, SteamCached>>> = OnceLock::new();

fn steam_cache() -> &'static Mutex<HashMap<String, SteamCached>> {
    STEAM_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn is_steam_2026_pid(pid: u16) -> bool {
    matches!(
        pid,
        STEAM_2026_CABLE_PID | STEAM_2026_PROTEUS_PID | STEAM_2026_NEREID_PID
    )
}

/// Collection priority rank per slot interface: `0xFF00:0x0001` (0), any `>= 0xFF00` (1),
/// `0x0001:0x0005` (2). Returns `None` if ineligible (e.g. puck iface `6` or `input_len < 15`).
pub fn steam_collection_rank(device: &HidDevice) -> Option<u8> {
    if device.vid != VALVE_VID || !is_steam_2026_pid(device.pid) || device.input_len < 15 {
        return None;
    }
    if matches!(device.pid, STEAM_2026_PROTEUS_PID | STEAM_2026_NEREID_PID) {
        let iface = path_interface_number(&device.path);
        if let Some(mi) = iface
            && !(2..=5).contains(&mi)
        {
            return None;
        }
    }
    if device.usage_page == 0xFF00 && device.usage == 0x0001 {
        Some(0)
    } else if device.usage_page >= 0xFF00 {
        Some(1)
    } else if device.usage_page == 0x0001 && device.usage == 0x0005 {
        Some(2)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SteamReportEvent {
    Battery {
        percent: u8,
        charging: bool,
        full: bool,
    },
    ConnectedActivity,
    Disconnected,
}

/// Parses Steam Controller 2026 passive input reports (`0x43` battery, `0x79`/`0x46` link,
/// `0x42`/`0x45`/`0x47` state activity).
pub fn parse_steam_2026_report(raw: &[u8]) -> Option<SteamReportEvent> {
    if raw.len() < 2 {
        return None;
    }
    match raw[0] {
        0x43 => {
            if raw.len() < 15 || raw[2] > 100 {
                return None;
            }
            let (charging, full) = match raw[1] {
                1 => (false, false),
                2 => (true, false),
                4 => (true, true),
                _ => return None,
            };
            Some(SteamReportEvent::Battery {
                percent: raw[2],
                charging,
                full,
            })
        }
        0x79 | 0x46 => match raw[1] {
            1 => Some(SteamReportEvent::Disconnected),
            2 => Some(SteamReportEvent::ConnectedActivity),
            _ => None,
        },
        0x42 | 0x45 | 0x47 => Some(SteamReportEvent::ConnectedActivity),
        _ => None,
    }
}

/// Strictly read-only transport for Steam Controller 2026: exposes NO write method.
trait SteamPassiveIo {
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize>;
}

struct HidSteamPassiveIo {
    session: HidSession,
}

impl SteamPassiveIo for HidSteamPassiveIo {
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        self.session.read_report(buf, timeout_ms)
    }
}

fn listen_steam_slot<I: SteamPassiveIo>(
    device: &HidDevice,
    io: &mut I,
    cache: &mut HashMap<String, SteamCached>,
    now: Instant,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<WirelessReading> {
    let key = device.path.to_ascii_lowercase();
    let mut buf = vec![0u8; usize::from(device.input_len).max(64)];
    let mut live: Option<(u8, bool)> = None;
    let mut saw_activity = false;
    let mut disconnected = false;

    let max_reads = 12;
    for i in 0..max_reads {
        if budget.expired(cancel) || (i >= 4 && !saw_activity) {
            break;
        }
        let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 60).max(50)) else {
            break;
        };
        match parse_steam_2026_report(&buf[..n]) {
            Some(SteamReportEvent::Battery {
                percent,
                charging,
                full: _,
            }) => {
                live = Some((percent, charging));
                break;
            }
            Some(SteamReportEvent::ConnectedActivity) => {
                saw_activity = true;
            }
            Some(SteamReportEvent::Disconnected) => {
                disconnected = true;
                break;
            }
            None => {}
        }
    }

    if disconnected {
        cache.remove(&key);
        return None;
    }

    let resolved = if let Some((pct, chg)) = live {
        if cache.len() >= 32 {
            cache.clear();
        }
        cache.insert(
            key,
            SteamCached {
                percent: pct,
                charging: chg,
                sampled_at: now,
            },
        );
        Some((pct, chg))
    } else if let Some(entry) = cache.get(&key).copied() {
        if now.saturating_duration_since(entry.sampled_at) <= STEAM_CACHE_TTL {
            Some((entry.percent, entry.charging))
        } else {
            cache.remove(&key);
            None
        }
    } else {
        None
    };

    let (pct, chg) = resolved?;
    let name = if device.product.trim().is_empty() {
        "Steam Controller".to_owned()
    } else {
        device.product.trim().to_owned()
    };
    let slot_suffix = path_interface_number(&device.path)
        .map(|mi| format!(":MI{mi:02X}"))
        .unwrap_or_default();
    Some(reading_with_meta(
        format!("{}{slot_suffix}", device.id("gamepad")),
        name,
        percent_01(i32::from(pct)),
        true,
        chg,
        BatterySource::GamepadHid,
        WirelessDeviceKind::Gamepad,
        None,
    ))
}

pub(crate) fn probe_steam_2026(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    // Strictly listen-only: allowed even when policy.listen_only == true.
    let mut best_per_slot: HashMap<(u16, Option<u8>, String), (u8, &HidDevice)> = HashMap::new();
    for d in devices {
        if policy.is_vid_disabled(d.vid, &d.product) {
            continue;
        }
        let Some(rank) = steam_collection_rank(d) else {
            continue;
        };
        let slot_key = (d.pid, path_interface_number(&d.path), d.container.clone());
        match best_per_slot.get(&slot_key) {
            Some(&(best_rank, _)) if best_rank <= rank => {}
            _ => {
                best_per_slot.insert(slot_key, (rank, d));
            }
        }
    }
    if best_per_slot.is_empty() {
        return Vec::new();
    }

    let mut cache = steam_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Instant::now();
    let mut result = Vec::new();
    for (_, device) in best_per_slot.into_values() {
        if budget.expired(cancel) {
            break;
        }
        let slot_seen_key = format!(
            "{}:mi{:?}",
            device.id("hid"),
            path_interface_number(&device.path)
        );
        if seen.contains(&slot_seen_key) {
            continue;
        }
        let Some(session) = HidSession::open_read_only(&device.path) else {
            continue;
        };
        let mut io = HidSteamPassiveIo { session };
        if let Some(reading) = listen_steam_slot(device, &mut io, &mut cache, now, cancel, budget) {
            seen.insert(slot_seen_key);
            result.push(reading);
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if device.vid != VALVE_VID {
        return;
    }
    let res = if device.pid == STEAM_2015_DEFERRED_PID {
        Err("deferred_pid")
    } else if !is_steam_2026_pid(device.pid) {
        Err("pid")
    } else if steam_collection_rank(device).is_some() {
        Ok("steam_2026_passive")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("Steam", res);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn steam_2026_spec_510_vectors_slot_filtering_and_disconnect_cache_clear() {
        // Spec vectors: 43 02 4B ... -> 75% chg; 43 04 64 ... -> 100% chg+full; 43 00 50 -> reject
        let mut rep = [0u8; 15];
        rep[0] = 0x43;
        rep[1] = 0x02;
        rep[2] = 0x4B;
        assert_eq!(
            parse_steam_2026_report(&rep),
            Some(SteamReportEvent::Battery {
                percent: 75,
                charging: true,
                full: false
            })
        );
        rep[1] = 0x04;
        rep[2] = 0x64;
        assert_eq!(
            parse_steam_2026_report(&rep),
            Some(SteamReportEvent::Battery {
                percent: 100,
                charging: true,
                full: true
            })
        );
        rep[1] = 0x01;
        rep[2] = 0x32;
        assert_eq!(
            parse_steam_2026_report(&rep),
            Some(SteamReportEvent::Battery {
                percent: 50,
                charging: false,
                full: false
            })
        );
        // Invalid states 0 and 3, >100%, short frame rejected
        rep[1] = 0x00;
        assert_eq!(parse_steam_2026_report(&rep), None);
        rep[1] = 0x03;
        assert_eq!(parse_steam_2026_report(&rep), None);
        rep[1] = 0x01;
        rep[2] = 101;
        assert_eq!(parse_steam_2026_report(&rep), None);
        rep[2] = 50;
        assert_eq!(parse_steam_2026_report(&rep[..14]), None);

        // Slot filtering: puck iface 2..=5 accepted, iface 6 rejected, legacy 1142 deferred
        let mut dev = HidDevice {
            path: r"\\?\hid#vid_28de&pid_1304&mi_02#7&1".into(),
            vid: VALVE_VID,
            pid: STEAM_2026_PROTEUS_PID,
            usage_page: 0xFF00,
            usage: 0x0001,
            input_len: 64,
            output_len: 0,
            feature_len: 0,
            product: "Steam Controller".into(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        };
        assert_eq!(steam_collection_rank(&dev), Some(0));
        dev.path = r"\\?\hid#vid_28de&pid_1304&mi_06#7&1".into();
        assert_eq!(steam_collection_rank(&dev), None);
        dev.path = r"\\?\hid#vid_28de&pid_1142&mi_02#7&1".into();
        dev.pid = STEAM_2015_DEFERRED_PID;
        assert_eq!(steam_collection_rank(&dev), None);

        // Passive listen + disconnect clears cache
        struct MockSteamIo(VecDeque<Vec<u8>>);
        impl SteamPassiveIo for MockSteamIo {
            fn read_input(&mut self, buf: &mut [u8], _timeout_ms: u32) -> Option<usize> {
                let f = self.0.pop_front()?;
                let n = buf.len().min(f.len());
                buf[..n].copy_from_slice(&f[..n]);
                Some(n)
            }
        }
        dev.pid = STEAM_2026_PROTEUS_PID;
        dev.path = r"\\?\hid#vid_28de&pid_1304&mi_02#7&1".into();
        let mut cache = HashMap::new();
        let now = Instant::now();
        let cancel = AtomicBool::new(false);
        let budget = Budget::new(2000);

        let mut bat_frame = vec![0u8; 15];
        bat_frame[..3].copy_from_slice(&[0x43, 0x02, 0x4B]);
        let mut io1 = MockSteamIo(VecDeque::from([bat_frame]));
        let r1 = listen_steam_slot(&dev, &mut io1, &mut cache, now, &cancel, &budget).unwrap();
        assert_eq!(r1.level_percent(), 75);
        assert!(r1.is_charging);

        // Disconnect frame (0x79 [1]==1) evicts cached reading
        let mut io2 = MockSteamIo(VecDeque::from([vec![0x79, 0x01, 0x00]]));
        assert!(
            listen_steam_slot(
                &dev,
                &mut io2,
                &mut cache,
                now + Duration::from_secs(10),
                &cancel,
                &budget
            )
            .is_none()
        );
        assert!(cache.is_empty());
    }
}
