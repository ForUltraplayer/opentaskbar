//! EVision wireless keyboards and mice (`320F`, `373B`, `3738:00BB`).
//!
//! Implements wire specification §4.11 (7 `implement` entries; `320F:5088_UNMATCHED` stays deferred):
//! - Shared `320F:5088` (rx) / `320F:5055` (cable): strictly allowlisted product strings ONLY
//!   (ATK/VXE/Feker/Reccazr flag `0x00`; VGN/VXE flag `0x06`, with `0x00` fallback on N75 PRO).
//!   Never claims `"GMMK"` / `"Glorious"` (Phase 1 GL1) or unidentified `320F:5088` strings.
//! - Dedicated PIDs: `320F:50C3` (AJAZZ AK992, iface 1, 64B, `0x00`), `320F:226F` (Redragon M999,
//!   32B, `0x02`, Mouse), `373B:1012` (ATK Z87, `0x00`/`0x06`), `373B:305F` (ATK V100, `0x06`),
//!   `3738:00BB` (ENDORFY Celeris 1800, 64B, `0x00`).
//! - `320F:5048` (IQUNIX receiver, iface 1, 64B, `0x00`): no sequence echo and no charging state.
//! - Wireless receivers throttled (`10 min` after reading, `2 min` when silent) so keyboards are
//!   not kept awake; USB cables polled normally.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const EVISION_VID: u16 = 0x320F;
pub const EVISION_SHARED_RX_PID: u16 = 0x5088;
pub const EVISION_SHARED_CABLE_PID: u16 = 0x5055;
pub const EVISION_IQUNIX_PID: u16 = 0x5048;
pub const EVISION_AK992_PID: u16 = 0x50C3;
pub const EVISION_M999_PID: u16 = 0x226F;
pub const EVISION_ATK_VID: u16 = 0x373B;
pub const EVISION_ATK_Z87_PID: u16 = 0x1012;
pub const EVISION_ATK_V100_PID: u16 = 0x305F;
pub const EVISION_ENDORFY_VID: u16 = 0x3738;
pub const EVISION_CELERIS_1800_PID: u16 = 0x00BB;

const EVISION_RX_ACTIVE_INTERVAL: Duration = Duration::from_mins(10);
const EVISION_RX_SILENT_INTERVAL: Duration = Duration::from_mins(2);

static EVISION_SEQ: AtomicU16 = AtomicU16::new(1);

#[derive(Clone, Copy)]
struct EvisionCache {
    next_allowed: Instant,
    last: Option<(u8, bool)>,
}

static EVISION_STATE: OnceLock<Mutex<HashMap<String, EvisionCache>>> = OnceLock::new();

fn evision_state() -> &'static Mutex<HashMap<String, EvisionCache>> {
    EVISION_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvisionSpec {
    pub flags: &'static [u8],
    pub report_len: usize,
    pub is_cable: bool,
    pub kind: WirelessDeviceKind,
}

const ALLOW_FLAG_00: &[&str] = &[
    "atk v75x 2.4g dongle",
    "atk v75x",
    "vxe v75x 2.4g dongle",
    "vxe v75x",
    "wireless gaming keyboard",
];

const ALLOW_FLAG_06: &[&str] = &[
    "vgn s99",
    "vgn v98 pro",
    "vgn v98pro v2",
    "vgn n75 pro",
    "vgn vxe75",
    "vgn vxe75 v2",
    "vxe v87",
    "vxe v87 rgb",
];

fn match_shared_5088_flags(product: &str) -> Option<&'static [u8]> {
    let lower = product.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.contains("gmmk") || lower.contains("glorious") {
        return None;
    }
    let stripped = lower.strip_suffix(" 2.4g dongle").unwrap_or(&lower);
    if ALLOW_FLAG_06.contains(&stripped) {
        if stripped == "vgn n75 pro" {
            return Some(&[0x06, 0x00]);
        }
        return Some(&[0x06]);
    }
    if ALLOW_FLAG_00.contains(&lower.as_str()) {
        return Some(&[0x00]);
    }
    None
}

pub fn is_evision_reserved_device(device: &HidDevice) -> bool {
    matches!(
        (device.vid, device.pid),
        (
            EVISION_VID,
            EVISION_SHARED_CABLE_PID | EVISION_IQUNIX_PID | EVISION_AK992_PID | EVISION_M999_PID
        ) | (EVISION_ATK_VID, EVISION_ATK_Z87_PID | EVISION_ATK_V100_PID)
            | (EVISION_ENDORFY_VID, EVISION_CELERIS_1800_PID)
    ) || (device.vid == EVISION_VID
        && device.pid == EVISION_SHARED_RX_PID
        && match_shared_5088_flags(&device.product).is_some())
}

pub fn match_evision_collection(device: &HidDevice) -> Option<EvisionSpec> {
    if device.usage_page != 0xFF1C || device.usage != 0x0092 {
        return None;
    }
    let len_32 = device.input_len == 32 && device.output_len == 32;
    let len_64 = device.input_len == 64 && device.output_len == 64;
    if !len_32 && !len_64 {
        return None;
    }
    let report_len = usize::from(device.output_len);
    let lower = device.product.trim().to_ascii_lowercase();

    match (device.vid, device.pid) {
        (EVISION_VID, EVISION_SHARED_RX_PID) => {
            let flags = match_shared_5088_flags(&device.product)?;
            Some(EvisionSpec {
                flags,
                report_len,
                is_cable: false,
                kind: WirelessDeviceKind::Keyboard,
            })
        }
        (EVISION_VID, EVISION_SHARED_CABLE_PID) => {
            let flags = match_shared_5088_flags(&device.product)?;
            Some(EvisionSpec {
                flags,
                report_len,
                is_cable: true,
                kind: WirelessDeviceKind::Keyboard,
            })
        }
        (EVISION_VID, EVISION_AK992_PID | EVISION_IQUNIX_PID)
            if len_64 && path_matches_interface(&device.path, 1) =>
        {
            Some(EvisionSpec {
                flags: &[0x00],
                report_len: 64,
                is_cable: false,
                kind: WirelessDeviceKind::Keyboard,
            })
        }
        (EVISION_VID, EVISION_M999_PID) if len_32 => Some(EvisionSpec {
            flags: &[0x02],
            report_len: 32,
            is_cable: false,
            kind: WirelessDeviceKind::Mouse,
        }),
        (EVISION_ATK_VID, EVISION_ATK_Z87_PID) if lower == "atk z87 dongle" => Some(EvisionSpec {
            flags: &[0x00, 0x06],
            report_len,
            is_cable: false,
            kind: WirelessDeviceKind::Keyboard,
        }),
        (EVISION_ATK_VID, EVISION_ATK_V100_PID) if lower == "atk v100 2.4g dongle" => {
            Some(EvisionSpec {
                flags: &[0x06],
                report_len,
                is_cable: false,
                kind: WirelessDeviceKind::Keyboard,
            })
        }
        (EVISION_ENDORFY_VID, EVISION_CELERIS_1800_PID) if len_64 => Some(EvisionSpec {
            flags: &[0x00],
            report_len: 64,
            is_cable: false,
            kind: WirelessDeviceKind::Keyboard,
        }),
        _ => None,
    }
}

pub fn build_evision_request(seq: u16, flag: u8, report_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; report_len.max(32)];
    let [lo, hi] = seq.to_le_bytes();
    req[..5].copy_from_slice(&[0x04, lo, hi, 0x1A, flag]);
    req
}

/// Parses EVision `04 <seq_lo> <seq_hi> 1A ...` reply. Rejects `r[8]==0 && r[9]==0` request echo.
pub fn parse_evision_reply(raw: &[u8], expected_seq: u16) -> Option<(u8, bool)> {
    let [lo, hi] = expected_seq.to_le_bytes();
    if raw.len() < 10
        || raw[0] != 0x04
        || raw[1] != lo
        || raw[2] != hi
        || raw[3] != 0x1A
        || raw[5] != 0
        || raw[6] != 0
        || (raw[8] == 0 && raw[9] == 0)
        || raw[8] > 100
        || raw[9] > 2
    {
        return None;
    }
    Some((raw[8], matches!(raw[9], 1 | 2)))
}

/// Parses the IQUNIX receiver reply. It always answers with sequence zero, sets `r[7]` to one
/// (a request echo has zero there) and carries no charging state: `r[9]` never changes.
pub fn parse_iqunix_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 10
        || raw[..8] != [0x04, 0x00, 0x00, 0x1A, 0x00, 0x00, 0x00, 0x01]
        || !(1..=100).contains(&raw[8])
    {
        return None;
    }
    Some((raw[8], false))
}

pub(crate) fn probe_evision(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices
        .iter()
        .any(|d| match_evision_collection(d).is_some())
    {
        return Vec::new();
    }
    let now = Instant::now();
    let mut result = Vec::new();

    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(spec) = match_evision_collection(device) else {
            continue;
        };
        let key = device.path.to_ascii_lowercase();
        let cached_opt = if spec.is_cable {
            None
        } else {
            let guard = evision_state()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.get(&key).copied()
        };
        if let Some(cached) = cached_opt
            && now < cached.next_allowed
        {
            if let Some((pct, chg)) = cached.last {
                seen.insert(device.id("hid"));
                let name = if device.product.trim().is_empty() {
                    "EVision Wireless Device".to_owned()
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
                    spec.kind,
                    None,
                ));
            }
            continue;
        }

        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let mut live = None;
        for &flag in spec.flags {
            if budget.expired(cancel) {
                break;
            }
            let seq = EVISION_SEQ.fetch_add(1, Ordering::Relaxed).max(1);
            let req = build_evision_request(seq, flag, spec.report_len);
            let mut buf = vec![0u8; spec.report_len];
            let parse = |p: &[u8]| {
                if device.pid == EVISION_IQUNIX_PID {
                    parse_iqunix_reply(p)
                } else {
                    parse_evision_reply(p, seq)
                }
            };
            if let Some(n) = session.transact(
                &req,
                &mut buf,
                remaining_budget_ms(budget, 280).max(50),
                |p| parse(p).is_some(),
                cancel,
            ) && let Some(val) = parse(&buf[..n])
            {
                live = Some(val);
                break;
            }
        }

        if !spec.is_cable {
            let wait = if live.is_some() {
                EVISION_RX_ACTIVE_INTERVAL
            } else {
                EVISION_RX_SILENT_INTERVAL
            };
            let mut state = evision_state()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.len() >= 32 {
                state.clear();
            }
            state.insert(
                key,
                EvisionCache {
                    next_allowed: now + wait,
                    last: live,
                },
            );
        }

        if let Some((pct, chg)) = live {
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                "EVision Wireless Device".to_owned()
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
                spec.kind,
                None,
            ));
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    let relevant = is_evision_reserved_device(device)
        || (device.vid == EVISION_VID
            && device.pid == EVISION_SHARED_RX_PID
            && device.usage_page == 0xFF1C);
    if !relevant {
        return;
    }
    let res = if let Some(spec) = match_evision_collection(device) {
        if spec.is_cable {
            Ok("evision_cable")
        } else {
            Ok("evision_rx")
        }
    } else if device.vid == EVISION_VID
        && device.pid == EVISION_SHARED_RX_PID
        && match_shared_5088_flags(&device.product).is_none()
    {
        Err("deferred_unmatched_product")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("EVision", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evision_spec_411_vectors_echo_rejection_and_5088_allowlist() {
        // ATK V75X (seq=1, flag=0x00) -> 87%, discharging
        let req1 = build_evision_request(1, 0x00, 32);
        assert_eq!(&req1[..5], &[0x04, 0x01, 0x00, 0x1A, 0x00]);
        let rep1 = [0x04, 0x01, 0x00, 0x1A, 0x00, 0x00, 0x00, 0x00, 0x57, 0x00];
        assert_eq!(parse_evision_reply(&rep1, 1), Some((87, false)));

        // Redragon M999 (seq=2, flag=0x02) -> 97%, charging
        let rep2 = [0x04, 0x02, 0x00, 0x1A, 0x02, 0x00, 0x00, 0x00, 0x61, 0x01];
        assert_eq!(parse_evision_reply(&rep2, 2), Some((97, true)));
        assert_eq!(parse_evision_reply(&rep2, 1), None);

        // Negative: request echo (r[8]==0 && r[9]==0) -> reject
        let echo = [0x04, 0x01, 0x00, 0x1A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
        assert_eq!(parse_evision_reply(&echo, 1), None);

        // IQUNIX receiver capture: 58%, sequence never echoed, no charging state.
        let iq = [0x04, 0x00, 0x00, 0x1A, 0x00, 0x00, 0x00, 0x01, 0x3A, 0x01];
        assert_eq!(parse_iqunix_reply(&iq), Some((58, false)));
        assert_eq!(parse_iqunix_reply(&iq[..9]), None);
        assert_eq!(parse_iqunix_reply(&echo), None);
        for (at, value) in [(3, 0x1B), (7, 0), (8, 0), (8, 101)] {
            let mut bad = iq;
            bad[at] = value;
            assert_eq!(parse_iqunix_reply(&bad), None);
        }

        // 320F:5088 allowlist vs deferred unmatched vs Glorious GMMK
        assert_eq!(
            match_shared_5088_flags("ATK V75X 2.4G Dongle"),
            Some(&[0x00][..])
        );
        assert_eq!(
            match_shared_5088_flags("VGN N75 PRO 2.4G Dongle"),
            Some(&[0x06, 0x00][..])
        );
        assert_eq!(match_shared_5088_flags("Glorious GMMK 3 Wireless"), None);
        assert_eq!(match_shared_5088_flags("Unknown OEM Keyboard"), None);
    }
}
