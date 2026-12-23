//! MCHOSE wireless keyboards (`41E4` BY, `3837:3033/300D` GLW, `3837:1015` QHW & Modern).
//!
//! Implements wire specification §4.4 (5 `implement` entries):
//! 1. BY (`41E4:2001/2004`): `iface 1, FF02:0002`, 20B `13 4A 01 ... 5E`, 30 s idle guard
//! 2. GLW (`3837:3033/300D`): `0001:0000` (preferred) or `FF31:0074`, 65B `55 05 00 38 38`,
//!    throttled to `<= 1 query / 10 min` (`300 s` cache) so sleeping boards are not woken repeatedly
//! 3. Shared `3837:1015` (`FF80:0001`, 64B report `0x4D`):
//!    - QHW (`"MCHOSE G87 V3 2.4G"`, `"MCHOSE G98 V3 2.4G"`): `iface 2, Feat==0`, cmd `0x0904`, 3 min throttle
//!    - Modern (other `3837:1015` e.g. `"MCHOSE K87 V3"`): cmd `0x0900`, 30 s idle guard.
//! 4. A7 V3 Pro on its cable (`3837:4031`, `iface 2, FF01:0001`, 64B): the Modern frame.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::phase2::{
    is_user_idle_for_wake_guard, path_matches_interface, remaining_budget_ms, sum8,
};
use crate::wireless_battery::vendors::*;

pub const MCHOSE_BY_VID: u16 = 0x41E4;
pub const MCHOSE_KB_VID: u16 = 0x3837;

pub const MCHOSE_BY_PIDS: &[u16] = &[0x2001, 0x2004];
pub const MCHOSE_GLW_PIDS: &[u16] = &[0x3033, 0x300D];
pub const MCHOSE_SHARED_1015_PID: u16 = 0x1015;

pub const MCHOSE_A7V3_CABLE_PID: u16 = 0x4031;

const GLW_POLL_INTERVAL: Duration = Duration::from_mins(10);
const GLW_CACHE_TTL: Duration = Duration::from_mins(5);
const QHW_POLL_INTERVAL: Duration = Duration::from_mins(3);

#[derive(Clone, Copy)]
struct ThrottledSample {
    percent: u8,
    charging: bool,
    queried_at: Instant,
    sampled_at: Option<Instant>,
}

static MCHOSE_THROTTLE: OnceLock<Mutex<HashMap<String, ThrottledSample>>> = OnceLock::new();
static QHW_SEQ: AtomicU8 = AtomicU8::new(1);

fn mchose_throttle() -> &'static Mutex<HashMap<String, ThrottledSample>> {
    MCHOSE_THROTTLE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MchoseKbProtocol {
    By20,
    Glw { preferred_page: bool },
    Qhw1015,
    Modern1015,
    MouseA7V3Cable,
}

pub fn is_mchose_kb_reserved_device(device: &HidDevice) -> bool {
    (device.vid == MCHOSE_BY_VID && MCHOSE_BY_PIDS.contains(&device.pid))
        || (device.vid == MCHOSE_KB_VID
            && (MCHOSE_GLW_PIDS.contains(&device.pid)
                || matches!(device.pid, MCHOSE_SHARED_1015_PID | MCHOSE_A7V3_CABLE_PID)))
}

fn is_qhw_product(product: &str) -> bool {
    let lower = product.trim().to_ascii_lowercase();
    lower.contains("mchose g87 v3") || lower.contains("mchose g98 v3")
}

pub fn match_mchose_kb_collection(device: &HidDevice) -> Option<MchoseKbProtocol> {
    if device.vid == MCHOSE_BY_VID && MCHOSE_BY_PIDS.contains(&device.pid) {
        if device.usage_page == 0xFF02
            && device.usage == 0x0002
            && device.input_len == 20
            && device.output_len == 20
            && path_matches_interface(&device.path, 1)
        {
            return Some(MchoseKbProtocol::By20);
        }
        return None;
    }

    if device.vid == MCHOSE_KB_VID && MCHOSE_GLW_PIDS.contains(&device.pid) {
        if device.input_len == 65 && device.output_len == 65 {
            if device.usage_page == 0x0001 && device.usage == 0x0000 {
                return Some(MchoseKbProtocol::Glw {
                    preferred_page: true,
                });
            }
            if device.usage_page == 0xFF31 && device.usage == 0x0074 {
                return Some(MchoseKbProtocol::Glw {
                    preferred_page: false,
                });
            }
        }
        return None;
    }

    if device.vid == MCHOSE_KB_VID
        && device.pid == MCHOSE_SHARED_1015_PID
        && device.usage_page == 0xFF80
        && device.usage == 0x0001
        && device.input_len == 64
        && device.output_len == 64
    {
        if is_qhw_product(&device.product) {
            if device.feature_len == 0 && path_matches_interface(&device.path, 2) {
                return Some(MchoseKbProtocol::Qhw1015);
            }
            return None;
        }
        return Some(MchoseKbProtocol::Modern1015);
    }

    if device.vid == MCHOSE_KB_VID
        && device.pid == MCHOSE_A7V3_CABLE_PID
        && device.usage_page == 0xFF01
        && device.usage == 0x0001
        && device.input_len == 64
        && device.output_len == 64
        && path_matches_interface(&device.path, 2)
    {
        return Some(MchoseKbProtocol::MouseA7V3Cable);
    }

    None
}

// ---------------------------------------------------------------------------
// Pure frame builders & parsers
// ---------------------------------------------------------------------------

fn xor8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |acc, &b| acc ^ b)
}

pub fn build_glw_request() -> [u8; 65] {
    let mut req = [0u8; 65];
    req[..6].copy_from_slice(&[0x00, 0x55, 0x05, 0x00, 0x38, 0x38]);
    req
}

/// Parses MCHOSE GLW reply (`3837:3033/300D`):
/// `r.len >= 64 && r[0..2] == [0xAA, 0x05] && r[4] >= 33 && r[5..7] == [0, 0]`,
/// checksum `r[3] == (sum(r[4..8]) + sum(r[8..8+r[4]])) & 0xFF`, `r[40]` = bit7 chg | level.
pub fn parse_glw_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let r = if raw.len() >= 65 && raw[0] == 0x00 && raw[1] == 0xAA {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 64 || r[0] != 0xAA || r[1] != 0x05 || r[5] != 0x00 || r[6] != 0x00 {
        return None;
    }
    let size = usize::from(r[4]);
    if size < 33 || 8 + size > r.len() {
        return None;
    }
    let expected = sum8(&r[4..8]).wrapping_add(sum8(&r[8..8 + size]));
    if r[3] != expected {
        return None;
    }
    let level = r[40] & 0x7F;
    if level > 100 {
        return None;
    }
    let charging = (r[40] & 0x80) != 0;
    Some((level, charging))
}

pub fn build_qhw_request(seq: u8) -> [u8; 64] {
    let mut req = [0u8; 64];
    req[..8].copy_from_slice(&[0x4D, 0x01, 0x03, 0x00, 0x04, 0x09, 0x00, seq]);
    req[8] = xor8(&req[2..8]);
    req
}

pub fn parse_qhw_reply(raw: &[u8], expected_seq: u8) -> Option<(u8, bool)> {
    if raw.len() < 10
        || raw[0..8] != [0x4D, 0x01, 0x03, 0x02, 0x04, 0x09, 0x00, expected_seq]
        || raw[8] > 2
        || raw[9] > 100
    {
        return None;
    }
    Some((raw[9], raw[8] != 0))
}

pub fn build_modern_1015_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[..9].copy_from_slice(&[0x4D, 0x01, 0x01, 0x00, 0x00, 0x09, 0x00, 0x00, 0x08]);
    req
}

/// The cable request as captured on the A7 V3 Pro. Its last byte differs from the keyboards.
pub fn build_a7v3_cable_request() -> [u8; 64] {
    let mut req = build_modern_1015_request();
    req[8] = 0x01;
    req
}

pub fn parse_modern_1015_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 10 || raw[0] != 0x4D || u16::from_le_bytes([raw[4], raw[5]]) != 0x0900 {
        return None;
    }
    let len = usize::from(raw[3]);
    if len == 1 && raw[8] == 0xFF {
        return None;
    }
    if len < 14 || 8 + len >= raw.len() {
        return None;
    }
    let expected = xor8(&raw[2..8 + len]);
    let chk_direct = raw[8 + len] == expected;
    let chk_k87v3 = 8 + len + 2 < raw.len()
        && raw[8 + len] == 0
        && raw[8 + len + 1] == 0
        && raw[8 + len + 2] == expected;
    if !chk_direct && !chk_k87v3 {
        return None;
    }
    if u16::from_le_bytes([raw[8], raw[9]]) != MCHOSE_KB_VID {
        return None;
    }
    // data[10] == r[18] link (0=off, 1=cable, 2=rx), data[11] == r[19] chg, data[12] == r[20] pct
    if raw.len() <= 20 || !matches!(raw[18], 1 | 2) || raw[20] > 100 {
        return None;
    }
    Some((raw[20], raw[19] == 1))
}

// ---------------------------------------------------------------------------
// Live probe
// ---------------------------------------------------------------------------

pub(crate) fn probe_mchose_keyboards(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut candidates: Vec<(u8, MchoseKbProtocol, &HidDevice)> = Vec::new();
    for d in devices {
        if let Some(proto) = match_mchose_kb_collection(d) {
            let rank = match proto {
                MchoseKbProtocol::Glw {
                    preferred_page: true,
                } => 0,
                MchoseKbProtocol::Glw {
                    preferred_page: false,
                } => 1,
                _ => 0,
            };
            candidates.push((rank, proto, d));
        }
    }
    if candidates.is_empty() {
        return Vec::new();
    }
    candidates.sort_by_key(|&(rank, _, _)| rank);

    let now = Instant::now();
    let mut result = Vec::new();

    for (_, proto, device) in candidates {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let path_key = device.path.to_ascii_lowercase();

        let parsed: Option<(u8, bool)> = match proto {
            MchoseKbProtocol::By20 => {
                if is_user_idle_for_wake_guard() {
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_by20_request(0x01);
                let mut buf = [0u8; 20];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 220).max(50),
                        |p| parse_by20_reply(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_by20_reply(&buf[..n]))
            }
            MchoseKbProtocol::Glw { .. } => {
                let cached = {
                    let guard = mchose_throttle()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.get(&path_key).copied()
                };
                if let Some(entry) = cached
                    && now.saturating_duration_since(entry.queried_at) < GLW_POLL_INTERVAL
                {
                    if let Some(sampled_at) = entry.sampled_at
                        && now.saturating_duration_since(sampled_at) <= GLW_CACHE_TTL
                    {
                        seen.insert(device.id("hid"));
                        let name = if device.product.trim().is_empty() {
                            "MCHOSE Wireless Keyboard".to_owned()
                        } else {
                            device.product.trim().to_owned()
                        };
                        result.push(reading_with_meta(
                            device.id("kbd24g"),
                            name,
                            percent_01(i32::from(entry.percent)),
                            true,
                            entry.charging,
                            BatterySource::Keyboard24gHid,
                            WirelessDeviceKind::Keyboard,
                            None,
                        ));
                    }
                    continue;
                }
                if is_user_idle_for_wake_guard() {
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_glw_request();
                let mut buf = [0u8; 65];
                let live = session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| parse_glw_reply(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_glw_reply(&buf[..n]));
                {
                    let mut throttle = mchose_throttle()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if throttle.len() >= 32 {
                        throttle.clear();
                    }
                    throttle.insert(
                        path_key,
                        ThrottledSample {
                            percent: live.map_or(0, |v| v.0),
                            charging: live.is_some_and(|v| v.1),
                            queried_at: now,
                            sampled_at: live.map(|_| now),
                        },
                    );
                }
                live
            }
            MchoseKbProtocol::Qhw1015 => {
                let cached = {
                    let guard = mchose_throttle()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.get(&path_key).copied()
                };
                if let Some(entry) = cached
                    && now.saturating_duration_since(entry.queried_at) < QHW_POLL_INTERVAL
                {
                    if entry.sampled_at.is_some() {
                        seen.insert(device.id("hid"));
                        let name = if device.product.trim().is_empty() {
                            "MCHOSE Wireless Keyboard".to_owned()
                        } else {
                            device.product.trim().to_owned()
                        };
                        result.push(reading_with_meta(
                            device.id("kbd24g"),
                            name,
                            percent_01(i32::from(entry.percent)),
                            true,
                            entry.charging,
                            BatterySource::Keyboard24gHid,
                            WirelessDeviceKind::Keyboard,
                            None,
                        ));
                    }
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let seq = QHW_SEQ.fetch_add(1, Ordering::Relaxed).max(1);
                let req = build_qhw_request(seq);
                let mut buf = [0u8; 64];
                let live = session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| parse_qhw_reply(p, seq).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_qhw_reply(&buf[..n], seq));
                {
                    let mut throttle = mchose_throttle()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if throttle.len() >= 32 {
                        throttle.clear();
                    }
                    throttle.insert(
                        path_key,
                        ThrottledSample {
                            percent: live.map_or(0, |v| v.0),
                            charging: live.is_some_and(|v| v.1),
                            queried_at: now,
                            sampled_at: live.map(|_| now),
                        },
                    );
                }
                live
            }
            MchoseKbProtocol::Modern1015 | MchoseKbProtocol::MouseA7V3Cable => {
                let cable = proto == MchoseKbProtocol::MouseA7V3Cable;
                if !cable && is_user_idle_for_wake_guard() {
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = if cable {
                    build_a7v3_cable_request()
                } else {
                    build_modern_1015_request()
                };
                let mut buf = [0u8; 64];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| parse_modern_1015_reply(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_modern_1015_reply(&buf[..n]))
            }
        };

        if let Some((pct, chg)) = parsed {
            seen.insert(device.id("hid"));
            let mouse = proto == MchoseKbProtocol::MouseA7V3Cable;
            let name = if device.product.trim().is_empty() {
                if mouse {
                    "MCHOSE A7 V3 Pro"
                } else {
                    "MCHOSE Wireless Keyboard"
                }
                .to_owned()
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
                if mouse {
                    WirelessDeviceKind::Mouse
                } else {
                    WirelessDeviceKind::Keyboard
                },
                None,
            ));
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_mchose_kb_reserved_device(device) {
        return;
    }
    let res = match match_mchose_kb_collection(device) {
        Some(MchoseKbProtocol::By20) => Ok("mchose_by20"),
        Some(MchoseKbProtocol::Glw { .. }) => Ok("mchose_glw"),
        Some(MchoseKbProtocol::Qhw1015) => Ok("mchose_qhw"),
        Some(MchoseKbProtocol::Modern1015) => Ok("mchose_modern"),
        Some(MchoseKbProtocol::MouseA7V3Cable) => Ok("mchose_a7v3_cable"),
        None => Err("usage_page_iface_or_length"),
    };
    probe("MCHOSE", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a7v3_cable_capture() {
        assert_eq!(
            build_a7v3_cable_request()[..10],
            [0x4D, 0x01, 0x01, 0x00, 0x00, 0x09, 0x00, 0x00, 0x01, 0x00]
        );
        let mut reply = [0u8; 64];
        reply[..24].copy_from_slice(&[
            0x4D, 0x01, 0x01, 0x10, 0x00, 0x09, 0x00, 0x00, 0x37, 0x38, 0x26, 0x40, 0x04, 0x00,
            0x00, 0x00, 0x00, 0x10, 0x01, 0x01, 0x61, 0x00, 0x08, 0xE8,
        ]);
        // The report quotes the frame up to its data; the checksum byte follows it.
        reply[24] = xor8(&reply[2..24]);
        assert_eq!(parse_modern_1015_reply(&reply), Some((97, true)));
        reply[24] ^= 1;
        assert_eq!(parse_modern_1015_reply(&reply), None);
    }

    #[test]
    fn mchose_spec_44_glw_qhw_and_modern_vectors() {
        // GLW req & reply: size=56=0x38, r[40]=0xB2 (50% chg), chk=0xEA
        let greq = build_glw_request();
        assert_eq!(&greq[..6], &[0x00, 0x55, 0x05, 0x00, 0x38, 0x38]);
        let mut grep = [0u8; 64];
        grep[0] = 0xAA;
        grep[1] = 0x05;
        grep[3] = 0xEA;
        grep[4] = 0x38;
        grep[40] = 0xB2;
        assert_eq!(parse_glw_reply(&grep), Some((50, true)));
        grep[3] ^= 1;
        assert_eq!(parse_glw_reply(&grep), None);

        // QHW req (seq=5 -> XOR=0x0B) & reply (chg=1, pct=84=0x54)
        let qreq = build_qhw_request(5);
        assert_eq!(
            &qreq[..9],
            &[0x4D, 0x01, 0x03, 0x00, 0x04, 0x09, 0x00, 5, 0x0B]
        );
        let mut qrep = [0u8; 64];
        qrep[..10].copy_from_slice(&[0x4D, 0x01, 0x03, 0x02, 0x04, 0x09, 0x00, 5, 0x01, 0x54]);
        assert_eq!(parse_qhw_reply(&qrep, 5), Some((84, true)));
        assert_eq!(parse_qhw_reply(&qrep, 6), None);

        // Modern 3837:1015 req & reply (len=0x14, vid=3837, link=2, chg=1, lvl=72=0x48, XOR=0xA5)
        let mreq = build_modern_1015_request();
        assert_eq!(
            &mreq[..9],
            &[0x4D, 0x01, 0x01, 0x00, 0x00, 0x09, 0x00, 0x00, 0x08]
        );
        let mrep: [u8; 29] = [
            0x4D, 0x01, 0xFF, 0x14, 0x00, 0x09, 0x00, 0x00, 0x37, 0x38, 0x23, 0x20, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x02, 0x01, 0x48, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0xA5,
        ];
        assert_eq!(parse_modern_1015_reply(&mrep), Some((72, true)));
        let mut bad_m = mrep;
        bad_m[28] ^= 1;
        assert_eq!(parse_modern_1015_reply(&bad_m), None);
        // Asleep sentinel (len=1, r[8]=0xFF) -> None
        let mut asleep = [0u8; 16];
        asleep[..9].copy_from_slice(&[0x4D, 0x01, 0xFF, 0x01, 0x00, 0x09, 0x00, 0x00, 0xFF]);
        assert_eq!(parse_modern_1015_reply(&asleep), None);
    }
}
