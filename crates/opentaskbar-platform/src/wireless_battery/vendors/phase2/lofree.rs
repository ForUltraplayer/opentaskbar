//! Lofree wireless keyboards (`388D:0002`, `388D:0025`/`0024`, `3554:FA0A`, `05AC:024F`).
//!
//! Implements wire specification §4.19 (4 `implement` entries; Flow2 `388D:0003` in `sonix.rs`):
//! 1. Flow 2 Custom LF2-v1 (`388D:0002`): sibling `iface 0, 0001:0000 64/64/0`, open `iface 2, FF60:0061 33/33`,
//!    SONiX `20 01 ... 21`, caches stock firmware paths (`r[5..9] != "LF2\x01"`) to stop polling.
//! 2. Hyzen (`388D:0025` rx, `388D:0024` cable): NEVER queries cable `0024` and skips `0025` when `0024`
//!    is present; `0xFF1C:0x0092`, 32B report `0x04` START (`01`) -> `0xAA` online / `0x1A` bat -> ALWAYS END (`02`).
//! 3. Flow Lite84 (`3554:FA0A` & `05AC:024F`): product `"2.4G Wireless Receiver"`, `FF02:0002`, 17B `0x08`,
//!    checksum `(0x55 - sum8(0..16)) & 0xFF`, `cmd 0x03` online -> `cmd 0x04` battery + charging.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};

use crate::wireless_battery::vendors::phase2::{
    drain_session_input, path_interface_number, path_matches_interface, remaining_budget_ms, sum8,
    usb_device_group_key,
};
use crate::wireless_battery::vendors::*;

pub const LOFREE_VID: u16 = 0x388D;
pub const LOFREE_FLOW2_LF2_PID: u16 = 0x0002;
pub const LOFREE_HYZEN_RX_PID: u16 = 0x0025;
pub const LOFREE_HYZEN_CABLE_PID: u16 = 0x0024;
pub const LOFREE_LITE84_VID: u16 = 0x3554;
pub const LOFREE_LITE84_PID: u16 = 0xFA0A;
pub const LOFREE_APPLE_VID: u16 = 0x05AC;
pub const LOFREE_APPLE_PID: u16 = 0x024F;

static LF2_STOCK_PATHS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn lf2_stock_paths() -> &'static Mutex<HashSet<String>> {
    LF2_STOCK_PATHS.get_or_init(|| Mutex::new(HashSet::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LofreeProtocol {
    Flow2Lf2v1,
    HyzenReceiver,
    FlowLite84,
}

fn has_lf2_sibling(devices: &[HidDevice], target: &HidDevice) -> bool {
    let key = usb_device_group_key(target);
    devices.iter().any(|d| {
        usb_device_group_key(d) == key
            && path_interface_number(&d.path) == Some(0)
            && d.usage_page == 0x0001
            && d.usage == 0x0000
            && d.input_len == 64
            && d.output_len == 64
            && d.feature_len == 0
    })
}

pub fn is_lofree_reserved_device(device: &HidDevice) -> bool {
    (device.vid == LOFREE_VID
        && matches!(
            device.pid,
            LOFREE_FLOW2_LF2_PID | LOFREE_HYZEN_RX_PID | LOFREE_HYZEN_CABLE_PID
        ))
        || (device.vid == LOFREE_LITE84_VID && device.pid == LOFREE_LITE84_PID)
        || (device.vid == LOFREE_APPLE_VID
            && device.pid == LOFREE_APPLE_PID
            && device.usage_page == 0xFF02
            && device.usage == 0x0002
            && device.output_len == 17
            && device
                .product
                .trim()
                .eq_ignore_ascii_case("2.4G Wireless Receiver"))
}

pub fn match_lofree_collection(
    device: &HidDevice,
    all_devices: Option<&[HidDevice]>,
) -> Option<LofreeProtocol> {
    if device.vid == LOFREE_VID && device.pid == LOFREE_FLOW2_LF2_PID {
        if device.usage_page == 0xFF60
            && device.usage == 0x0061
            && device.input_len == 33
            && device.output_len == 33
            && path_matches_interface(&device.path, 2)
            && all_devices.is_none_or(|all| has_lf2_sibling(all, device))
        {
            return Some(LofreeProtocol::Flow2Lf2v1);
        }
        return None;
    }

    if device.vid == LOFREE_VID && device.pid == LOFREE_HYZEN_RX_PID {
        if device.usage_page == 0xFF1C
            && device.usage == 0x0092
            && device.output_len == 32
            && device.input_len >= 32
        {
            return Some(LofreeProtocol::HyzenReceiver);
        }
        return None;
    }

    if ((device.vid == LOFREE_LITE84_VID && device.pid == LOFREE_LITE84_PID)
        || (device.vid == LOFREE_APPLE_VID && device.pid == LOFREE_APPLE_PID))
        && device.usage_page == 0xFF02
        && device.usage == 0x0002
        && matches!(device.output_len, 0 | 17)
        && device.input_len >= 17
        && device
            .product
            .trim()
            .eq_ignore_ascii_case("2.4G Wireless Receiver")
    {
        return Some(LofreeProtocol::FlowLite84);
    }

    None
}

// ---------------------------------------------------------------------------
// Pure frame builders & parsers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lf2Reply {
    Level(u8),
    StockFirmware,
}

/// Parses Flow 2 LF2-v1 32/33B reply (`20 01 00 <pct> <valid> "LF2\x01" ... <sum8>`).
pub fn parse_lf2_reply(raw: &[u8]) -> Option<Lf2Reply> {
    let r = if raw.len() == 33 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 32 || r[0..3] != [0x20, 0x01, 0x00] {
        return None;
    }
    if &r[5..9] != b"LF2\x01" {
        return Some(Lf2Reply::StockFirmware);
    }
    if r[31] != sum8(&r[..31]) || r[4] != 1 || r[3] > 100 {
        return None;
    }
    Some(Lf2Reply::Level(r[3]))
}

pub fn build_hyzen_frame(cmd: u8) -> [u8; 32] {
    let mut req = [0u8; 32];
    req[0] = 0x04;
    req[3] = cmd;
    req
}

/// Parses Hyzen (`388D:0025`, wire §4.19) reply for `cmd` (`0xAA` online or `0x1A` battery):
/// strip report ID `0x04` (`p = r[1..]`), require `p.len > 7 && (p[2] == cmd || p[2] == 0) && p[4..6] == [0, 0]`,
/// return `p[7]` (`r[8]`).
pub fn parse_hyzen_command_reply(raw: &[u8], cmd: u8) -> Option<u8> {
    if raw.len() < 9 || raw[0] != 0x04 {
        return None;
    }
    let p = &raw[1..];
    if p.len() <= 7 || (p[2] != cmd && p[2] != 0x00) || p[4] != 0x00 || p[5] != 0x00 {
        return None;
    }
    Some(p[7])
}

/// Builds Flow Lite84 17-byte request (`0x08, cmd, 0, 0, 0, 0x80, ..., (0x55 - sum8) & 0xFF`).
pub fn build_flow_lite84_request(cmd: u8) -> [u8; 17] {
    let mut req = [0u8; 17];
    req[0] = 0x08;
    req[1] = cmd;
    req[5] = 0x80;
    req[16] = 0x55u8.wrapping_sub(sum8(&req[..16]));
    req
}

pub fn parse_flow_lite84_online(raw: &[u8]) -> Option<bool> {
    if raw.len() < 17
        || raw[0] != 0x08
        || raw[1] != 0x03
        || raw[2] != 0x00
        || raw[16] != 0x55u8.wrapping_sub(sum8(&raw[..16]))
    {
        return None;
    }
    Some(raw[6] == 0x01)
}

pub fn parse_flow_lite84_battery(raw: &[u8]) -> Option<(u8, bool, u16)> {
    if raw.len() < 17
        || raw[0] != 0x08
        || raw[1] != 0x04
        || raw[2] != 0x00
        || raw[16] != 0x55u8.wrapping_sub(sum8(&raw[..16]))
        || raw[6] > 100
    {
        return None;
    }
    let mv = u16::from_be_bytes([raw[8], raw[9]]);
    Some((raw[6], raw[7] == 0x01, mv))
}

// ---------------------------------------------------------------------------
// Live probe
// ---------------------------------------------------------------------------

fn run_hyzen_command(
    session: &HidSession,
    cmd: u8,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<u8> {
    let start = build_hyzen_frame(0x01);
    let body = build_hyzen_frame(cmd);
    let end = build_hyzen_frame(0x02);
    let mut buf = [0u8; 64];

    let started = session
        .transact(
            &start,
            &mut buf,
            remaining_budget_ms(budget, 150).max(50),
            |r| r.len() >= 4 && r[0] == 0x04 && r[3] == 0x01,
            cancel,
        )
        .is_some();

    let value = if started && !budget.expired(cancel) {
        session
            .transact(
                &body,
                &mut buf,
                remaining_budget_ms(budget, 180).max(50),
                |r| parse_hyzen_command_reply(r, cmd).is_some(),
                cancel,
            )
            .and_then(|n| parse_hyzen_command_reply(&buf[..n], cmd))
    } else {
        None
    };

    // ALWAYS send END (`0x02`) to close Hyzen session.
    let _ = session.transact(
        &end,
        &mut buf,
        remaining_budget_ms(budget, 100).max(50),
        |r| r.len() >= 4 && r[0] == 0x04 && r[3] == 0x02,
        cancel,
    );
    value
}

pub(crate) fn probe_lofree(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if !devices
        .iter()
        .any(|d| match_lofree_collection(d, Some(devices)).is_some())
    {
        return Vec::new();
    }
    let hyzen_cable_present = devices
        .iter()
        .any(|d| d.vid == LOFREE_VID && d.pid == LOFREE_HYZEN_CABLE_PID);

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(proto) = match_lofree_collection(device, Some(devices)) else {
            continue;
        };

        match proto {
            LofreeProtocol::Flow2Lf2v1 => {
                let key = device.path.to_ascii_lowercase();
                if lf2_stock_paths()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .contains(&key)
                {
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_sonix_2001_request();
                let mut buf = [0u8; 33];
                if let Some(n) = session.transact(
                    &req,
                    &mut buf,
                    remaining_budget_ms(budget, 250).max(50),
                    |p| parse_lf2_reply(p).is_some(),
                    cancel,
                ) {
                    match parse_lf2_reply(&buf[..n]) {
                        Some(Lf2Reply::StockFirmware) => {
                            let mut guard = lf2_stock_paths()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if guard.len() >= 32 {
                                guard.clear();
                            }
                            guard.insert(key);
                        }
                        Some(Lf2Reply::Level(pct)) => {
                            seen.insert(device.id("hid"));
                            result.push(reading_with_meta(
                                device.id("kbd24g"),
                                "Lofree Flow 2".to_owned(),
                                percent_01(i32::from(pct)),
                                true,
                                false,
                                BatterySource::Keyboard24gHid,
                                WirelessDeviceKind::Keyboard,
                                None,
                            ));
                        }
                        None => {}
                    }
                }
            }
            LofreeProtocol::HyzenReceiver => {
                if hyzen_cable_present {
                    continue;
                }
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                if run_hyzen_command(&session, 0xAA, cancel, budget).is_none_or(|v| v == 0) {
                    continue;
                }
                if let Some(pct) = run_hyzen_command(&session, 0x1A, cancel, budget)
                    && pct <= 100
                {
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        device.id("kbd24g"),
                        "Lofree Hyzen".to_owned(),
                        percent_01(i32::from(pct)),
                        true,
                        false,
                        BatterySource::Keyboard24gHid,
                        WirelessDeviceKind::Keyboard,
                        None,
                    ));
                }
            }
            LofreeProtocol::FlowLite84 => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                drain_session_input(&session, 17, 4);
                let mut buf = [0u8; 17];
                let online_req = build_flow_lite84_request(0x03);
                let online = session
                    .transact(
                        &online_req,
                        &mut buf,
                        remaining_budget_ms(budget, 220).max(50),
                        |p| parse_flow_lite84_online(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_flow_lite84_online(&buf[..n]));
                if online != Some(true) || budget.expired(cancel) {
                    continue;
                }
                let bat_req = build_flow_lite84_request(0x04);
                if let Some(n) = session.transact(
                    &bat_req,
                    &mut buf,
                    remaining_budget_ms(budget, 220).max(50),
                    |p| parse_flow_lite84_battery(p).is_some(),
                    cancel,
                ) && let Some((pct, chg, _mv)) = parse_flow_lite84_battery(&buf[..n])
                {
                    seen.insert(device.id("hid"));
                    result.push(reading_with_meta(
                        device.id("kbd24g"),
                        "Lofree Flow Lite84".to_owned(),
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
    if !is_lofree_reserved_device(device) {
        return;
    }
    let res = if device.vid == LOFREE_VID && device.pid == LOFREE_HYZEN_CABLE_PID {
        Err("hyzen_cable_suppression_only")
    } else {
        match match_lofree_collection(device, None) {
            Some(LofreeProtocol::Flow2Lf2v1) => Ok("lofree_lf2v1"),
            Some(LofreeProtocol::HyzenReceiver) => Ok("lofree_hyzen"),
            Some(LofreeProtocol::FlowLite84) => Ok("lofree_flow_lite84"),
            None => Err("usage_page_product_or_length"),
        }
    };
    probe("Lofree", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lofree_wire_419_vectors_flow_lite84_hyzen_and_lf2v1() {
        // Wire §4.19 Flow Lite84 online & battery vectors
        let req3 = build_flow_lite84_request(0x03);
        assert_eq!(req3[16], 0xCA);
        let rep3: [u8; 17] = [
            0x08, 0x03, 0, 0, 0, 0, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x49,
        ];
        assert_eq!(parse_flow_lite84_online(&rep3), Some(true));

        let req4 = build_flow_lite84_request(0x04);
        assert_eq!(req4[16], 0xC9);
        let rep4: [u8; 17] = [
            0x08, 0x04, 0, 0, 0, 0, 0x52, 0x01, 0x0F, 0xD2, 0, 0, 0, 0, 0, 0, 0x15,
        ];
        assert_eq!(parse_flow_lite84_battery(&rep4), Some((82, true, 4050)));
        let mut bad_chk = rep4;
        bad_chk[16] ^= 1;
        assert_eq!(parse_flow_lite84_battery(&bad_chk), None);

        // Wire §4.19 Hyzen vectors
        let mut h_on = [0u8; 32];
        h_on[..9].copy_from_slice(&[0x04, 0, 0, 0xAA, 0, 0, 0, 0, 0x01]);
        assert_eq!(parse_hyzen_command_reply(&h_on, 0xAA), Some(1));
        let mut h_bat = [0u8; 32];
        h_bat[..9].copy_from_slice(&[0x04, 0, 0, 0x1A, 0, 0, 0, 0, 0x4C]);
        assert_eq!(parse_hyzen_command_reply(&h_bat, 0x1A), Some(76));

        // LF2-v1 vector: 20 01 00 4D 01 4C 46 32 01 ... [31]=34 -> 77%
        let mut lf2 = [0u8; 32];
        lf2[..9].copy_from_slice(&[0x20, 0x01, 0x00, 0x4D, 0x01, 0x4C, 0x46, 0x32, 0x01]);
        lf2[31] = 0x34;
        assert_eq!(parse_lf2_reply(&lf2), Some(Lf2Reply::Level(77)));
        lf2[5] = 0x00;
        assert_eq!(parse_lf2_reply(&lf2), Some(Lf2Reply::StockFirmware));
    }
}
