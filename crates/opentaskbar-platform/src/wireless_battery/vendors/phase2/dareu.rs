//! DAREU wireless keyboards (`260D:0042`/`0046` EK75 Pro Togran, `260D:0022` A84).
//!
//! Implements wire specification §4.20 (3 `implement` entries):
//! 1. EK75 Pro (`260D:0042` rx, `260D:0046` cable): `000C:0001`, 65B Feature `0x0A`, cable polled first;
//!    receiver discovers paired slots via `00 A0` and queries only slots with `pid == 0x0046` via `07 80`.
//! 2. A84 (`260D:0022`): unambiguous single matching collection (`iface 0, 0001:0006, Feature == 65`),
//!    `SetFeature([00, 04, F6, 0..])`, sleep 10 ms, 3 discarded `GetFeature(0, 65)` spaced 10 ms,
//!    then up to 3 live reads spaced 10 ms until `r[15] != 0 && r[5] <= 100`.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{path_matches_interface, sleep_capped};
use crate::wireless_battery::vendors::*;

pub const DAREU_VID: u16 = 0x260D;
pub const DAREU_EK75_RX_PID: u16 = 0x0042;
pub const DAREU_EK75_CABLE_PID: u16 = 0x0046;
pub const DAREU_A84_PID: u16 = 0x0022;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DareuKbProtocol {
    Ek75Pro { is_cable: bool },
    A84,
}

pub fn is_dareu_kb_reserved_device(device: &HidDevice) -> bool {
    device.vid == DAREU_VID
        && matches!(
            device.pid,
            DAREU_EK75_RX_PID | DAREU_EK75_CABLE_PID | DAREU_A84_PID
        )
}

pub fn match_dareu_kb_collection(device: &HidDevice) -> Option<DareuKbProtocol> {
    if device.vid != DAREU_VID {
        return None;
    }
    match device.pid {
        DAREU_EK75_RX_PID | DAREU_EK75_CABLE_PID
            if device.usage_page == 0x000C
                && device.usage == 0x0001
                && device.feature_len == 65 =>
        {
            Some(DareuKbProtocol::Ek75Pro {
                is_cable: device.pid == DAREU_EK75_CABLE_PID,
            })
        }
        DAREU_A84_PID
            if device.usage_page == 0x0001
                && device.usage == 0x0006
                && device.feature_len == 65
                && path_matches_interface(&device.path, 0) =>
        {
            Some(DareuKbProtocol::A84)
        }
        _ => None,
    }
}

pub fn build_togran_feature(slot: u8, len: u8, cls: u8, cmd: u8) -> [u8; 65] {
    let mut req = [0u8; 65];
    req[0] = 0x0A;
    req[1] = slot << 4;
    req[2] = len;
    req[3] = cls;
    req[4] = cmd;
    req
}

pub fn parse_togran_slots_reply(raw: &[u8]) -> Option<Vec<(u8, u16)>> {
    if raw.len() < 11
        || raw[0] != 0x0A
        || (raw[1] & 0x0F) != 0x02
        || raw[3] != 0x00
        || raw[4] != 0xA0
    {
        return None;
    }
    let count = usize::from(raw[7]).min(5);
    let mut out = Vec::new();
    for i in 0..count {
        let off = 8 + i * 3;
        if off + 3 > raw.len() {
            break;
        }
        if raw[off] != 0 {
            let pid = u16::from_be_bytes([raw[off + 1], raw[off + 2]]);
            out.push(((i + 1) as u8, pid));
        }
    }
    Some(out)
}

pub fn parse_togran_battery_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 10
        || raw[0] != 0x0A
        || (raw[1] & 0x0F) != 0x02
        || raw[3] != 0x07
        || raw[4] != 0x80
    {
        return None;
    }
    let max = if raw[9] == 0 {
        100u16
    } else {
        u16::from(raw[9])
    };
    let val = u16::from(raw[8]);
    if val > max {
        return None;
    }
    let pct = ((val * 100) / max).min(100) as u8;
    let charging = raw[7] == 1;
    Some((pct, charging))
}

pub fn parse_a84_feature_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() < 16 || raw[15] == 0 || raw[5] > 100 {
        return None;
    }
    Some(raw[5])
}

fn togran_exchange(
    session: &HidSession,
    slot: u8,
    len: u8,
    cls: u8,
    cmd: u8,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<[u8; 65]> {
    let req = build_togran_feature(slot, len, cls, cmd);
    if !session.set_feature(&req) {
        return None;
    }
    let mut rep = [0u8; 65];
    for _ in 0..15 {
        if !sleep_capped(30, budget, cancel) {
            break;
        }
        rep.fill(0);
        rep[0] = 0x0A;
        if session.get_feature(&mut rep)
            && rep[0] == 0x0A
            && (rep[1] & 0x0F) == 0x02
            && rep[3] == cls
            && rep[4] == cmd
        {
            return Some(rep);
        }
    }
    None
}

pub(crate) fn probe_dareu_keyboards(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut matched: Vec<(u8, DareuKbProtocol, &HidDevice)> = Vec::new();
    let mut a84_count = 0usize;
    for d in devices {
        if let Some(proto) = match_dareu_kb_collection(d) {
            if proto == DareuKbProtocol::A84 {
                a84_count += 1;
            }
            let rank = u8::from(!matches!(
                proto,
                DareuKbProtocol::Ek75Pro { is_cable: true }
            ));
            matched.push((rank, proto, d));
        }
    }
    if matched.is_empty() {
        return Vec::new();
    }
    matched.sort_by_key(|&(rank, _, _)| rank);

    let mut ek75_done = false;
    let mut result = Vec::new();

    for (_, proto, device) in matched {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        match proto {
            DareuKbProtocol::Ek75Pro { is_cable } => {
                if ek75_done {
                    seen.insert(device.id("hid"));
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, true) else {
                    continue;
                };
                let slot = if is_cable {
                    Some(0u8)
                } else {
                    togran_exchange(&session, 0, 6, 0x00, 0xA0, cancel, budget)
                        .and_then(|rep| parse_togran_slots_reply(&rep))
                        .and_then(|slots| {
                            slots
                                .into_iter()
                                .find(|&(_, pid)| pid == DAREU_EK75_CABLE_PID)
                                .map(|(s, _)| s)
                        })
                };
                let Some(slot) = slot else {
                    continue;
                };
                if let Some(rep) = togran_exchange(&session, slot, 4, 0x07, 0x80, cancel, budget)
                    && let Some((pct, chg)) = parse_togran_battery_reply(&rep)
                {
                    ek75_done = true;
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        "dareu:260D:EK75PRO".to_owned(),
                        "DAREU EK75 Pro".to_owned(),
                        percent_01(i32::from(pct)),
                        true,
                        chg || is_cable,
                        BatterySource::Keyboard24gHid,
                        WirelessDeviceKind::Keyboard,
                        None,
                    ));
                }
            }
            DareuKbProtocol::A84 => {
                // Wire §4.20: require unambiguous single matching collection.
                if a84_count != 1 {
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, true) else {
                    continue;
                };
                let mut req = [0u8; 65];
                req[1] = 0x04;
                req[2] = 0xF6;
                if !session.set_feature(&req) || !sleep_capped(10, budget, cancel) {
                    continue;
                }
                let mut rep = [0u8; 65];
                // 3 discarded reads spaced 10 ms apart
                for _ in 0..3 {
                    rep.fill(0);
                    let _ = session.get_feature(&mut rep);
                    if !sleep_capped(10, budget, cancel) {
                        break;
                    }
                }
                for _ in 0..3 {
                    if budget.expired(cancel) {
                        break;
                    }
                    rep.fill(0);
                    if session.get_feature(&mut rep)
                        && let Some(pct) = parse_a84_feature_reply(&rep)
                    {
                        seen.insert(device.id("hid"));
                        result.push(reading_with_meta(
                            device.id("kbd24g"),
                            "DAREU A84".to_owned(),
                            percent_01(i32::from(pct)),
                            true,
                            false,
                            BatterySource::Keyboard24gHid,
                            WirelessDeviceKind::Keyboard,
                            None,
                        ));
                        break;
                    }
                    if !sleep_capped(10, budget, cancel) {
                        break;
                    }
                }
            }
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_dareu_kb_reserved_device(device) {
        return;
    }
    let res = match match_dareu_kb_collection(device) {
        Some(DareuKbProtocol::Ek75Pro { .. }) => Ok("dareu_togran"),
        Some(DareuKbProtocol::A84) => Ok("dareu_a84"),
        None => Err("usage_page_iface_or_length"),
    };
    probe("DAREU", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dareu_spec_420_vectors_togran_and_a84() {
        // Spec vector: 0A 12 04 07 80 00 00 01 4B 64 -> 75%, charging=true
        let rep = [0x0A, 0x12, 0x04, 0x07, 0x80, 0x00, 0x00, 0x01, 0x4B, 0x64];
        assert_eq!(parse_togran_battery_reply(&rep), Some((75, true)));
        let slots = [0x0A, 0x02, 0x06, 0x00, 0xA0, 0, 0, 0x01, 0x01, 0x00, 0x46];
        assert_eq!(parse_togran_slots_reply(&slots), Some(vec![(1, 0x0046)]));

        let mut a84 = [0u8; 65];
        a84[5] = 68;
        a84[15] = 1;
        assert_eq!(parse_a84_feature_reply(&a84), Some(68));
        a84[15] = 0;
        assert_eq!(parse_a84_feature_reply(&a84), None);
    }
}
