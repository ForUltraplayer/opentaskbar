//! Rapoo V700DIY-75 wireless keyboard (`24AE:1907`, strictly listen-only).
//!
//! Implements wire specification §4.21 (1 `implement` entry):
//! - `iface 2, 0xFF00:0x0002, Input >= 9`.
//! - STRICTLY LISTEN-ONLY: never writes (`open_read_only`).
//! - Report ID `0xBD`: `r.len >= 9 && r[0] == 0xBD && r[7] in {1, 2} && r[8] in 1..=100`
//!   -> `percent = r[8]`, `charging = (r[7] == 2)`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const RAPOO_VID: u16 = 0x24AE;
pub const RAPOO_V700DIY75_PID: u16 = 0x1907;

const RAPOO_CACHE_TTL: Duration = Duration::from_mins(30);

#[derive(Clone, Copy)]
struct RapooCached {
    percent: u8,
    charging: bool,
    sampled_at: Instant,
}

static RAPOO_CACHE: OnceLock<Mutex<HashMap<String, RapooCached>>> = OnceLock::new();

fn rapoo_cache() -> &'static Mutex<HashMap<String, RapooCached>> {
    RAPOO_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn is_rapoo_kb_reserved_device(device: &HidDevice) -> bool {
    device.vid == RAPOO_VID && device.pid == RAPOO_V700DIY75_PID
}

pub fn is_rapoo_v700_collection(device: &HidDevice) -> bool {
    is_rapoo_kb_reserved_device(device)
        && device.usage_page == 0xFF00
        && device.usage == 0x0002
        && device.input_len >= 9
        && path_matches_interface(&device.path, 2)
}

pub fn parse_rapoo_v700_push(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 9 || raw[0] != 0xBD || !matches!(raw[7], 1 | 2) || !(1..=100).contains(&raw[8]) {
        return None;
    }
    Some((raw[8], raw[7] == 2))
}

pub(crate) fn probe_rapoo_keyboards(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices.iter().any(is_rapoo_v700_collection) {
        return Vec::new();
    }
    let now = Instant::now();
    let mut result = Vec::new();

    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_rapoo_v700_collection(device) || seen.contains(&device.id("hid")) {
            continue;
        }
        // STRICTLY LISTEN-ONLY: never write.
        let Some(session) = HidSession::open_read_only(&device.path) else {
            continue;
        };
        let mut buf = vec![0u8; usize::from(device.input_len).max(64)];
        let mut live = None;
        for _ in 0..4 {
            if budget.expired(cancel) {
                break;
            }
            let Some(n) = session.read_report(&mut buf, remaining_budget_ms(budget, 80).max(50))
            else {
                break;
            };
            if let Some(val) = parse_rapoo_v700_push(&buf[..n]) {
                live = Some(val);
                break;
            }
        }
        let key = device.path.to_ascii_lowercase();
        let resolved = {
            let mut cache = rapoo_cache()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((pct, chg)) = live {
                if cache.len() >= 16 {
                    cache.clear();
                }
                cache.insert(
                    key,
                    RapooCached {
                        percent: pct,
                        charging: chg,
                        sampled_at: now,
                    },
                );
                Some((pct, chg))
            } else if let Some(entry) = cache.get(&key).copied() {
                if now.saturating_duration_since(entry.sampled_at) <= RAPOO_CACHE_TTL {
                    Some((entry.percent, entry.charging))
                } else {
                    cache.remove(&key);
                    None
                }
            } else {
                None
            }
        };
        if let Some((pct, chg)) = resolved {
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                "Rapoo V700DIY-75".to_owned()
            } else {
                device.product.trim().to_owned()
            };
            result.push(reading_with_meta(
                device.id("kbd24g"),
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
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_rapoo_kb_reserved_device(device) {
        return;
    }
    let res = if is_rapoo_v700_collection(device) {
        Ok("rapoo_v700_passive")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("Rapoo", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapoo_v700_spec_421_vectors() {
        // Spec vector: BD 01 00 6E 64 64 00 02 4A -> 74%, charging=true
        assert_eq!(
            parse_rapoo_v700_push(&[0xBD, 0x01, 0x00, 0x6E, 0x64, 0x64, 0x00, 0x02, 0x4A]),
            Some((74, true))
        );
        assert_eq!(
            parse_rapoo_v700_push(&[0xBD, 0x01, 0x00, 0x6E, 0x64, 0x64, 0x00, 0x01, 0x64]),
            Some((100, false))
        );
        // Invalid state / 0% / >100% / short -> None
        assert_eq!(
            parse_rapoo_v700_push(&[0xBD, 0x01, 0, 0, 0, 0, 0, 0x00, 0x50]),
            None
        );
        assert_eq!(
            parse_rapoo_v700_push(&[0xBD, 0x01, 0, 0, 0, 0, 0, 0x01, 0x00]),
            None
        );
        assert_eq!(
            parse_rapoo_v700_push(&[0xBD, 0x01, 0, 0, 0, 0, 0, 0x01]),
            None
        );
    }
}
