//! MSI wireless keyboards and mice (`VID 0x0DB0`; NEVER queries `1462:7D97` Mystic Light).
//!
//! Implements wire specification §4.25 (7 `implement` entries; SONiX FORGE `0CA0/8A8F` in `sonix.rs`):
//! 1. STRIKE PRO WIRELESS (`1620`, Keyboard) & VERSA PRO WIRELESS (`1FC6`, Mouse):
//!    `iface 1, 0x00FF:0x0001, 65B`, `00 0D B0 01 00 00 00 05`.
//! 2. VERSA 300 ELITE (`9E22`, `iface 1, FF0D:00B0`) & Clutch GM31 (`0D3C`/`0D3B`, `iface 1, FF00:0001`):
//!    65B `00 0F 20` (NEVER sends `41 80` remote-control mode switch!).
//! 3. Clutch GM41 (`0D4C`/`0D4B`, `iface 1, FF10:0006`): STRICTLY LISTEN-ONLY push `A0 <raw> 07 <flags> 94 00 94`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const MSI_VID: u16 = 0x0DB0;
pub const MSI_STRIKE_PRO_PID: u16 = 0x1620;
pub const MSI_VERSA_PRO_PID: u16 = 0x1FC6;
pub const MSI_VERSA_300_ELITE_PID: u16 = 0x9E22;
pub const MSI_GM31_RX_PID: u16 = 0x0D3C;
pub const MSI_GM31_CABLE_PID: u16 = 0x0D3B;
pub const MSI_GM41_RX_PID: u16 = 0x0D4C;
pub const MSI_GM41_CABLE_PID: u16 = 0x0D4B;

const GM41_CACHE_TTL: Duration = Duration::from_mins(30);

static GM41_CACHE: OnceLock<Mutex<HashMap<String, (u8, Instant)>>> = OnceLock::new();

fn gm41_cache() -> &'static Mutex<HashMap<String, (u8, Instant)>> {
    GM41_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MsiProtocol {
    StrikeVersaPro { kind: WirelessDeviceKind },
    Gm31Versa300,
    Gm41Passive,
}

pub fn is_msi_reserved_device(device: &HidDevice) -> bool {
    device.vid == MSI_VID
        && matches!(
            device.pid,
            MSI_STRIKE_PRO_PID
                | MSI_VERSA_PRO_PID
                | MSI_VERSA_300_ELITE_PID
                | MSI_GM31_RX_PID
                | MSI_GM31_CABLE_PID
                | MSI_GM41_RX_PID
                | MSI_GM41_CABLE_PID
        )
}

pub fn match_msi_collection(device: &HidDevice) -> Option<MsiProtocol> {
    if device.vid != MSI_VID || !path_matches_interface(&device.path, 1) {
        return None;
    }
    match device.pid {
        MSI_STRIKE_PRO_PID | MSI_VERSA_PRO_PID
            if device.usage_page == 0x00FF
                && device.usage == 0x0001
                && device.input_len == 65
                && device.output_len == 65 =>
        {
            Some(MsiProtocol::StrikeVersaPro {
                kind: if device.pid == MSI_STRIKE_PRO_PID {
                    WirelessDeviceKind::Keyboard
                } else {
                    WirelessDeviceKind::Mouse
                },
            })
        }
        MSI_VERSA_300_ELITE_PID
            if device.usage_page == 0xFF0D
                && device.usage == 0x00B0
                && device.input_len == 65
                && device.output_len == 65 =>
        {
            Some(MsiProtocol::Gm31Versa300)
        }
        MSI_GM31_RX_PID | MSI_GM31_CABLE_PID
            if device.usage_page == 0xFF00
                && device.usage == 0x0001
                && device.input_len == 65
                && device.output_len == 65 =>
        {
            Some(MsiProtocol::Gm31Versa300)
        }
        MSI_GM41_RX_PID | MSI_GM41_CABLE_PID
            if device.usage_page == 0xFF10 && device.usage == 0x0006 && device.input_len >= 7 =>
        {
            Some(MsiProtocol::Gm41Passive)
        }
        _ => None,
    }
}

pub fn build_msi_strike_versa_request() -> [u8; 65] {
    let mut req = [0u8; 65];
    req[..8].copy_from_slice(&[0x00, 0x0D, 0xB0, 0x01, 0x00, 0x00, 0x00, 0x05]);
    req
}

pub fn parse_msi_strike_versa_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let (idx_cmd, idx_pct, idx_chg) = if raw.len() == 64 {
        (6, 8, 9)
    } else if raw.len() >= 65 {
        (7, 9, 10)
    } else {
        return None;
    };
    if raw[idx_cmd] != 0x05 || !(1..=100).contains(&raw[idx_pct]) || !matches!(raw[idx_chg], 1 | 2)
    {
        return None;
    }
    Some((raw[idx_pct], raw[idx_chg] == 1))
}

pub fn build_msi_0f20_request() -> [u8; 65] {
    let mut req = [0u8; 65];
    req[1] = 0x0F;
    req[2] = 0x20;
    req
}

pub fn parse_msi_0f20_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let r = if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0x0F {
        &raw[1..]
    } else {
        raw
    };
    if r.len() <= 14 || r[0] != 0x0F || r[1] != 0x20 {
        return None;
    }
    let level = r[14] & 0x7F;
    let charging = (r[14] & 0x80) != 0;
    if level > 100 || (level == 0 && !charging) {
        return None;
    }
    Some((level, charging))
}

/// Parses strictly passive MSI Clutch GM41 (`A0 <raw> 07 <flags> 94 00 94`) push.
pub fn parse_msi_gm41_push(raw: &[u8]) -> Option<u8> {
    let r = if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0xA0 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 7 || r[0] != 0xA0 || r[2] != 0x07 || r[4] != 0x94 || r[5] != 0x00 || r[6] != 0x94 {
        return None;
    }
    let est = ((u32::from(r[1]) * 51 + 1810) / 100).min(100) as u8;
    Some(est)
}

pub(crate) fn probe_msi(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices.iter().any(|d| match_msi_collection(d).is_some()) {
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
        let Some(proto) = match_msi_collection(device) else {
            continue;
        };
        match proto {
            MsiProtocol::StrikeVersaPro { kind } => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_msi_strike_versa_request();
                let mut buf = [0u8; 65];
                if let Some(n) = session.transact(
                    &req,
                    &mut buf,
                    remaining_budget_ms(budget, 260).max(50),
                    |p| parse_msi_strike_versa_reply(p).is_some(),
                    cancel,
                ) && let Some((pct, chg)) = parse_msi_strike_versa_reply(&buf[..n])
                {
                    seen.insert(device.id("hid"));
                    let name = if device.product.trim().is_empty() {
                        if kind == WirelessDeviceKind::Keyboard {
                            "MSI STRIKE PRO WIRELESS".to_owned()
                        } else {
                            "MSI VERSA PRO WIRELESS".to_owned()
                        }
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
                        kind,
                        None,
                    ));
                }
            }
            MsiProtocol::Gm31Versa300 => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_msi_0f20_request();
                let mut buf = [0u8; 65];
                if let Some(n) = session.transact(
                    &req,
                    &mut buf,
                    remaining_budget_ms(budget, 250).max(50),
                    |p| parse_msi_0f20_reply(p).is_some(),
                    cancel,
                ) && let Some((pct, chg)) = parse_msi_0f20_reply(&buf[..n])
                {
                    seen.insert(device.id("hid"));
                    let name = if device.product.trim().is_empty() {
                        if device.pid == MSI_VERSA_300_ELITE_PID {
                            "MSI VERSA 300 ELITE".to_owned()
                        } else {
                            "MSI Clutch GM31".to_owned()
                        }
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
                        WirelessDeviceKind::Mouse,
                        None,
                    ));
                }
            }
            MsiProtocol::Gm41Passive => {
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
                    let Some(n) =
                        session.read_report(&mut buf, remaining_budget_ms(budget, 80).max(50))
                    else {
                        break;
                    };
                    if let Some(pct) = parse_msi_gm41_push(&buf[..n]) {
                        live = Some(pct);
                        break;
                    }
                }
                let key = device.path.to_ascii_lowercase();
                let mut cache = gm41_cache()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let resolved = if let Some(pct) = live {
                    if cache.len() >= 16 {
                        cache.clear();
                    }
                    cache.insert(key, (pct, now));
                    Some(pct)
                } else if let Some(&(pct, at)) = cache.get(&key) {
                    if now.saturating_duration_since(at) <= GM41_CACHE_TTL {
                        Some(pct)
                    } else {
                        cache.remove(&key);
                        None
                    }
                } else {
                    None
                };
                drop(cache);
                if let Some(pct) = resolved {
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        device.id("kbd24g"),
                        "MSI Clutch GM41".to_owned(),
                        percent_01(i32::from(pct)),
                        true,
                        false,
                        BatterySource::Keyboard24gHid,
                        WirelessDeviceKind::Mouse,
                        None,
                    ));
                }
            }
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_msi_reserved_device(device) {
        return;
    }
    let res = match match_msi_collection(device) {
        Some(MsiProtocol::StrikeVersaPro { .. }) => Ok("msi_strike_versa"),
        Some(MsiProtocol::Gm31Versa300) => Ok("msi_0f20"),
        Some(MsiProtocol::Gm41Passive) => Ok("msi_gm41_passive"),
        None => Err("usage_page_iface_or_length"),
    };
    probe("MSI", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msi_spec_425_vectors_strike_gm31_and_gm41() {
        // STRIKE PRO / VERSA PRO 65B & 64B
        let mut sp65 = [0u8; 65];
        sp65[7] = 0x05;
        sp65[9] = 73;
        sp65[10] = 1;
        assert_eq!(parse_msi_strike_versa_reply(&sp65), Some((73, true)));
        let mut sp64 = [0u8; 64];
        sp64[6] = 0x05;
        sp64[8] = 73;
        sp64[9] = 2;
        assert_eq!(parse_msi_strike_versa_reply(&sp64), Some((73, false)));

        // GM31 vector: 0F 20 ... [14]=0x56 -> 86%, discharging; [14]=0 -> asleep None
        let mut gm31 = [0u8; 64];
        gm31[0] = 0x0F;
        gm31[1] = 0x20;
        gm31[14] = 0x56;
        assert_eq!(parse_msi_0f20_reply(&gm31), Some((86, false)));
        gm31[14] = 0x00;
        assert_eq!(parse_msi_0f20_reply(&gm31), None);

        // GM41 vectors: 0x64 -> 69%, 0x90 -> 91%, 0xA1 -> 100%
        assert_eq!(
            parse_msi_gm41_push(&[0xA0, 0x64, 0x07, 0x00, 0x94, 0x00, 0x94]),
            Some(69)
        );
        assert_eq!(
            parse_msi_gm41_push(&[0xA0, 0x90, 0x07, 0x00, 0x94, 0x00, 0x94]),
            Some(91)
        );
        assert_eq!(
            parse_msi_gm41_push(&[0xA0, 0xA1, 0x07, 0x00, 0x94, 0x00, 0x94]),
            Some(100)
        );
    }
}
