//! AULA keyboards, shared `05AC:024F` discriminator, AULA HERO 8K, and AULA mice.
//!
//! Implements wire specification §4.3 (note `3554:FA09/FB40` BY 20B + Redragon K673 PRO live in
//! `phase1_keyboards.rs`, and Lofree Flow Lite84 `05AC:024F` 17B lives in `lofree.rs`):
//! 1. Shared `05AC:024F`: AULA F108 Pro (SONiX checksummed), MCHOSE BY 20B (`FF02` + sibling `FF04`),
//!    generic SONiX 33B fallback
//! 2. AULA HFD (`0C45:FEFC` rx on `FF80:0001`, `0C45:80A1` MINI60HE MAX cable on `FF68:0061`)
//! 3. AULA HERO (`372E:103E` cable 64B `09 87 ... 6E`, `372E:106C` 8K rx 20B 5-frame ACK protocol)
//! 4. AULA Mice: V9 Max+/X9 (`320F:22A0/22B7/22BA`), SC580 (`088D:062E`/`089D:062F`),
//!    EWEADN S9 (`089D:062F` on `FF01:0010`), SC580SE (`248D:5B5E`/`5B5F`), Kunlun X5 (`38A6:28F9`).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::phase2::{
    is_user_idle_for_wake_guard, path_interface_number, path_matches_interface,
    remaining_budget_ms, sleep_capped, sum8, usb_device_group_key,
};
use crate::wireless_battery::vendors::*;

pub const APPLE_SHARED_VID: u16 = 0x05AC;
pub const APPLE_SHARED_PID: u16 = 0x024F;
pub const AULA_HFD_RX_PID: u16 = 0xFEFC;
pub const AULA_HFD_CABLE_PID: u16 = 0x80A1;
pub const AULA_HERO_VID: u16 = 0x372E;
pub const AULA_HERO_RX_PID: u16 = 0x106C;
pub const AULA_HERO_CABLE_PID: u16 = 0x103E;
pub const AULA_KUNLUN_VID: u16 = 0x38A6;
pub const AULA_KUNLUN_X5_PID: u16 = 0x28F9;

const HERO_SILENT_THROTTLE: Duration = Duration::from_secs(60);

static HERO_SILENT_UNTIL: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn hero_silent_until() -> &'static Mutex<HashMap<String, Instant>> {
    HERO_SILENT_UNTIL.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AulaProtocol {
    F108ProSonix,
    AppleSharedMchoseBy20,
    AppleSharedSonixFallback,
    HfdFefc33,
    Hfd80a165,
    HeroCable103e,
    Hero8kReceiver106c,
    MouseV9Max { require_start_ack: bool },
    MouseSc580,
    MouseEweadnS9,
    MouseSc580Se,
    MouseKunlunX5,
}

pub fn is_aula_reserved_device(device: &HidDevice) -> bool {
    matches!(
        (device.vid, device.pid),
        (APPLE_SHARED_VID, APPLE_SHARED_PID)
            | (0x0C45, AULA_HFD_RX_PID | AULA_HFD_CABLE_PID)
            | (AULA_HERO_VID, AULA_HERO_RX_PID | AULA_HERO_CABLE_PID)
            | (0x320F, 0x22A0 | 0x22B7 | 0x22BA)
            | (0x088D, 0x062E)
            | (0x089D, 0x062F)
            | (0x248D, 0x5B5E | 0x5B5F)
            | (AULA_KUNLUN_VID, AULA_KUNLUN_X5_PID)
    )
}

fn has_ff04_sibling(devices: &[HidDevice], target: &HidDevice) -> bool {
    let key = usb_device_group_key(target);
    devices.iter().any(|d| {
        usb_device_group_key(d) == key
            && path_interface_number(&d.path) == Some(1)
            && d.usage_page == 0xFF04
            && d.usage == 0x0002
    })
}

fn has_lofree_lite84_sibling(devices: &[HidDevice], target: &HidDevice) -> bool {
    let key = usb_device_group_key(target);
    devices.iter().any(|d| {
        usb_device_group_key(d) == key
            && super::lofree::match_lofree_collection(d, None)
                == Some(super::lofree::LofreeProtocol::FlowLite84)
    })
}

pub fn match_aula_collection(
    device: &HidDevice,
    all_devices: Option<&[HidDevice]>,
) -> Option<AulaProtocol> {
    let prod = device.product.trim();
    let lower = prod.to_ascii_lowercase();
    match (device.vid, device.pid) {
        (APPLE_SHARED_VID, APPLE_SHARED_PID) => {
            if device.usage_page == 0xFF60
                && device.usage == 0x0061
                && device.input_len == 33
                && device.output_len == 33
            {
                if lower == "f108pro dongle" && path_matches_interface(&device.path, 3) {
                    return Some(AulaProtocol::F108ProSonix);
                }
                if lower != "f108pro dongle"
                    && !all_devices.is_some_and(|all| has_lofree_lite84_sibling(all, device))
                {
                    return Some(AulaProtocol::AppleSharedSonixFallback);
                }
            }
            if device.usage_page == 0xFF02
                && device.usage == 0x0002
                && device.input_len == 20
                && device.output_len == 20
                && path_matches_interface(&device.path, 1)
                && all_devices.is_none_or(|all| has_ff04_sibling(all, device))
            {
                return Some(AulaProtocol::AppleSharedMchoseBy20);
            }
            None
        }
        (0x0C45, AULA_HFD_RX_PID)
            if device.usage_page == 0xFF80
                && device.usage == 0x0001
                && device.input_len == 33
                && device.output_len == 33 =>
        {
            Some(AulaProtocol::HfdFefc33)
        }
        (0x0C45, AULA_HFD_CABLE_PID)
            if device.usage_page == 0xFF68
                && device.usage == 0x0061
                && device.input_len == 65
                && device.output_len == 65 =>
        {
            Some(AulaProtocol::Hfd80a165)
        }
        (AULA_HERO_VID, AULA_HERO_CABLE_PID)
            if device.usage_page == 0xFF60
                && device.usage == 0x0061
                && matches!(device.input_len, 64 | 65)
                && matches!(device.output_len, 64 | 65)
                && path_matches_interface(&device.path, 2) =>
        {
            Some(AulaProtocol::HeroCable103e)
        }
        (AULA_HERO_VID, AULA_HERO_RX_PID)
            if device.usage_page == 0xFF60
                && device.usage == 0x0061
                && device.input_len == 20
                && device.output_len == 20
                && path_matches_interface(&device.path, 2) =>
        {
            Some(AulaProtocol::Hero8kReceiver106c)
        }
        (0x320F, 0x22A0)
            if lower == "aula-8k dongle"
                && device.usage_page == 0xFF1C
                && device.usage == 0x0092
                && device.input_len == 64
                && device.output_len == 64
                && path_matches_interface(&device.path, 1) =>
        {
            Some(AulaProtocol::MouseV9Max {
                require_start_ack: true,
            })
        }
        (0x320F, 0x22B7)
            if device.usage_page == 0xFF1C
                && device.usage == 0x0092
                && device.input_len == 64
                && device.output_len == 64
                && path_matches_interface(&device.path, 1) =>
        {
            Some(AulaProtocol::MouseV9Max {
                require_start_ack: true,
            })
        }
        (0x320F, 0x22BA)
            if lower.starts_with("aula")
                && device.usage_page == 0xFF1C
                && device.usage == 0x0092
                && device.input_len == 64
                && device.output_len == 64
                && path_matches_interface(&device.path, 1) =>
        {
            Some(AulaProtocol::MouseV9Max {
                require_start_ack: false,
            })
        }
        (0x088D, 0x062E) | (0x089D, 0x062F)
            if device.usage_page == 0xFF02 && device.input_len == 33 && device.output_len == 33 =>
        {
            Some(AulaProtocol::MouseSc580)
        }
        (0x089D, 0x062F)
            if device.usage_page == 0xFF01
                && device.usage == 0x0010
                && device.input_len == 33
                && device.output_len == 33
                && path_matches_interface(&device.path, 2) =>
        {
            Some(AulaProtocol::MouseEweadnS9)
        }
        (0x248D, 0x5B5E | 0x5B5F)
            if device.usage_page == 0xFF00
                && device.usage == 0x0001
                && device.feature_len == 33 =>
        {
            Some(AulaProtocol::MouseSc580Se)
        }
        (AULA_KUNLUN_VID, AULA_KUNLUN_X5_PID)
            if device.usage_page == 0xFFA8
                && device.usage == 0x0002
                && device.input_len == 64
                && device.output_len == 64 =>
        {
            Some(AulaProtocol::MouseKunlunX5)
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Pure frame builders & parsers
// ---------------------------------------------------------------------------

/// AULA F108 Pro checksummed SONiX reply (`sum8(r[0..31]) == r[31]`).
pub fn parse_f108_pro_reply(raw: &[u8]) -> Option<u8> {
    let r = if raw.len() == 33 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 32
        || r[0] != 0x20
        || r[1] != 0x01
        || r[2] != 0x00
        || r[3] > 100
        || sum8(&r[..31]) != r[31]
    {
        return None;
    }
    Some(r[3])
}

/// AULA HERO cable (`372E:103E`) 64B request: `[0x09, 0x87, 0x00, 0x00, 0x01, 0.., 0x6E]`.
pub fn build_hero_cable_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0x09;
    req[1] = 0x87;
    req[4] = 0x01;
    req[63] = 0xFFu8.wrapping_sub(sum8(&req[..63]));
    req
}

pub fn parse_hero_cable_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 64 || raw[0] != 0x09 || raw[63] != 0xFFu8.wrapping_sub(sum8(&raw[..63])) {
        return None;
    }
    if raw[1..5] == [0x87, 0x00, 0x00, 0x01] && (1..=100).contains(&raw[7]) {
        let flags = raw[8];
        let full = (flags & 0x0F) != 0;
        let chg = (flags & 0xF0) != 0 || full;
        return Some((raw[7], chg));
    }
    if raw[1..3] == [0xFE, 0x05] && (1..=100).contains(&raw[3]) {
        let flags = raw[4];
        let full = (flags & 0x0F) != 0;
        let chg = (flags & 0xF0) != 0 || full;
        return Some((raw[3], chg));
    }
    None
}

/// Builds the 5-frame AULA HERO 8K receiver (`372E:106C`) request sequence (wire §4.3).
pub fn build_hero_8k_frames() -> [[u8; 20]; 5] {
    let mut msg = [0u8; 56];
    msg[0] = 0x09;
    msg[1] = 0x87;
    msg[4] = 0x01;
    let mut frames = [[0u8; 20]; 5];
    for n in 1u8..=5 {
        let f = &mut frames[usize::from(n - 1)];
        let kind = if n <= 4 { 0x0E } else { 0x08 };
        f[0] = 0x09;
        f[1] = 0x66;
        f[2] = 0x05 | if (n & 4) != 0 { 0x80 } else { 0 };
        f[3] = n | if (n & 2) != 0 { 0x80 } else { 0 };
        f[4] = kind | if (n & 1) != 0 { 0x80 } else { 0 };
        if n <= 4 {
            let start = usize::from(n - 1) * 14;
            f[5..19].copy_from_slice(&msg[start..start + 14]);
            f[19] = sum8(&f[1..19]);
        } else {
            f[12] = 0xFFu8.wrapping_sub(sum8(&msg));
            f[13] = sum8(&f[1..13]);
        }
    }
    frames
}

pub fn build_hero_8k_ack(frame: &[u8]) -> [u8; 20] {
    let mut ack = [0u8; 20];
    if frame.len() >= 5 {
        ack[0] = 0x09;
        ack[1] = 0x66;
        ack[2] = frame[2];
        ack[3] = frame[3];
        ack[4] = frame[4] & 0x80;
        ack[5] = sum8(&ack[1..5]);
    }
    ack
}

pub fn is_hero_8k_ack_for(reply: &[u8], sent: &[u8; 20]) -> bool {
    reply.len() == 20
        && reply[0] == 0x09
        && reply[1] == 0x66
        && matches!(reply[4], 0x00 | 0x80)
        && reply[2] == sent[2]
        && reply[3] == sent[3]
        && (reply[4] & 0x80) == (sent[4] & 0x80)
        && reply[5] == sum8(&reply[1..5])
}

/// Parses a keyboard data frame 1 from AULA HERO 8K receiver (`372E:106C`, wire §4.3).
pub fn parse_hero_8k_data_frame1(reply: &[u8]) -> Option<(u8, bool)> {
    if reply.len() != 20
        || reply[0] != 0x09
        || reply[1] != 0x66
        || (reply[4] & 0x7F) != 0x0E
        || (reply[3] & 0x7F) != 1
        || reply[19] != sum8(&reply[1..19])
    {
        return None;
    }
    if reply[5] == 0x87 && (1..=100).contains(&reply[11]) {
        return Some((reply[11], (reply[12] & 0x10) != 0));
    }
    if reply[5..7] == [0xFE, 0x05] && (1..=100).contains(&reply[7]) {
        return Some((reply[7], (reply[8] & 0x10) != 0));
    }
    None
}

/// Parses AULA V9 Max+/X9 (`320F:22A0/22B7/22BA`) battery reply.
pub fn parse_v9_max_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 10
        || raw[0..8] != [0x04, 0x00, 0x00, 0x1A, 0x00, 0x00, 0x00, 0x00]
        || !(1..=100).contains(&raw[8])
        || raw[9] > 2
    {
        return None;
    }
    Some((raw[8], raw[9] != 0))
}

/// Parses AULA SC580 (`088D:062E`/`089D:062F`) reply (`sum8(r[4..=30]) == r[31]`).
pub fn parse_sc580_reply(raw: &[u8]) -> Option<(u8, bool)> {
    parse_sc580_model_reply(raw, b"M137")
}

/// Same frame for a caller-selected four-character model tag (`M156` is the EWEADN S9).
pub fn parse_sc580_model_reply(raw: &[u8], model: &[u8; 4]) -> Option<(u8, bool)> {
    let r = if raw.len() == 33 && raw[0] == 0x00 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 32
        || r[0] != 0x30
        || r[1] != 0x00
        || r[3] < 0x0B
        || r[14] == 0
        || &r[4..8] != model
        || r[31] != sum8(&r[4..=30])
        || r[13] > 100
        || r[12] > 2
    {
        return None;
    }
    Some((r[13], r[12] != 0))
}

/// Parses AULA SC580SE (`248D:5B5E`/`5B5F`) Feature `0x0C` reply.
pub fn parse_sc580se_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 22
        || raw[2] != 0x20
        || raw[3] != 0x00
        || raw[6] == 0
        || &raw[8..12] != b"M057"
        || raw[21] == 0
        || raw[18] > 100
        || raw[19] > 2
    {
        return None;
    }
    Some((raw[18], raw[19] != 0))
}

/// Parses AULA Kunlun X5 (`38A6:28F9`, wire §4.3) link (`0A D0`) and battery (`0A 81`) replies.
pub fn parse_kunlun_x5_link(raw: &[u8]) -> Option<bool> {
    if raw.len() <= 4 || raw[0] != 0x0A || raw[1] != 0xD0 || raw[3] != 0x00 || raw[4] > 1 {
        return None;
    }
    Some(raw[4] == 1)
}

pub fn parse_kunlun_x5_battery(raw: &[u8]) -> Option<(u8, bool, bool)> {
    if raw.len() < 20
        || raw[0] != 0x0A
        || raw[1] != 0x81
        || raw[3] != 0x00
        || !(1..=100).contains(&raw[18])
    {
        return None;
    }
    let full = raw[19] == 1;
    let charging = raw[17] == 1 || full;
    Some((raw[18], charging, full))
}

// ---------------------------------------------------------------------------
// Live probe helpers
// ---------------------------------------------------------------------------

fn probe_v9_max(
    session: &HidSession,
    require_start_ack: bool,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<(u8, bool)> {
    let mut start = [0u8; 64];
    start[0] = 0x04;
    start[3] = 0x01;
    let mut bat = [0u8; 64];
    bat[0] = 0x04;
    bat[3] = 0x1A;
    let mut end = [0u8; 64];
    end[0] = 0x04;
    end[3] = 0x02;

    let mut buf = [0u8; 64];
    let start_ok = session
        .transact(
            &start,
            &mut buf,
            remaining_budget_ms(budget, 140).max(50),
            |p| p.len() >= 4 && p[0] == 0x04 && p[3] == 0x01,
            cancel,
        )
        .is_some();
    let result = if !start_ok && require_start_ack {
        None
    } else if !budget.expired(cancel) {
        session
            .transact(
                &bat,
                &mut buf,
                remaining_budget_ms(budget, 200).max(50),
                |p| parse_v9_max_reply(p).is_some(),
                cancel,
            )
            .and_then(|n| parse_v9_max_reply(&buf[..n]))
    } else {
        None
    };
    // ALWAYS send END (`04 00 00 02`) to close the session cleanly.
    let _ = session.write_report(&end, 80) || session.set_output_report(&end);
    result
}

fn probe_hero_8k_receiver(
    device: &HidDevice,
    session: &HidSession,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<(u8, bool)> {
    let key = device.path.to_ascii_lowercase();
    let now = Instant::now();
    {
        let guard = hero_silent_until()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(&until) = guard.get(&key)
            && now < until
        {
            return None;
        }
    }

    let frames = build_hero_8k_frames();
    let mut buf = [0u8; 20];
    for frame in &frames {
        let mut acked = false;
        for _ in 0..2 {
            if budget.expired(cancel) {
                return None;
            }
            if !(session.write_report(frame, 80) || session.set_output_report(frame)) {
                break;
            }
            for _ in 0..3 {
                if budget.expired(cancel) {
                    return None;
                }
                let Some(n) =
                    session.read_report(&mut buf, remaining_budget_ms(budget, 80).max(50))
                else {
                    break;
                };
                if is_hero_8k_ack_for(&buf[..n], frame) {
                    acked = true;
                    break;
                }
            }
            if acked {
                break;
            }
        }
        if !acked {
            {
                let mut guard = hero_silent_until()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard.len() >= 32 {
                    guard.clear();
                }
                guard.insert(key, now + HERO_SILENT_THROTTLE);
            }
            return None;
        }
    }

    let mut battery = None;
    for _ in 0..10 {
        if budget.expired(cancel) {
            break;
        }
        let Some(n) = session.read_report(&mut buf, remaining_budget_ms(budget, 100).max(50))
        else {
            break;
        };
        let pkt = &buf[..n];
        if pkt.len() == 20 && pkt[0] == 0x09 && pkt[1] == 0x66 {
            let kind = pkt[4] & 0x7F;
            if kind == 0x0E && pkt[19] == sum8(&pkt[1..19]) {
                let ack = build_hero_8k_ack(pkt);
                let _ = session.write_report(&ack, 60) || session.set_output_report(&ack);
                if let Some(parsed) = parse_hero_8k_data_frame1(pkt) {
                    battery = Some(parsed);
                }
            } else if kind == 0x07 {
                let ack = build_hero_8k_ack(pkt);
                let _ = session.write_report(&ack, 60) || session.set_output_report(&ack);
                if battery.is_some() {
                    break;
                }
            }
        }
    }

    if battery.is_some() {
        hero_silent_until()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&key);
    } else {
        hero_silent_until()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, now + HERO_SILENT_THROTTLE);
    }
    battery
}

pub(crate) fn probe_aula(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let has_any = devices
        .iter()
        .any(|d| match_aula_collection(d, Some(devices)).is_some());
    if !has_any {
        return Vec::new();
    }

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) {
            continue;
        }
        let Some(proto) = match_aula_collection(device, Some(devices)) else {
            continue;
        };

        let (kind, default_name) = match proto {
            AulaProtocol::MouseV9Max { .. } => (WirelessDeviceKind::Mouse, "AULA Wireless Mouse"),
            AulaProtocol::MouseSc580 => (WirelessDeviceKind::Mouse, "AULA SC580"),
            AulaProtocol::MouseEweadnS9 => (WirelessDeviceKind::Mouse, "EWEADN S9"),
            AulaProtocol::MouseSc580Se => (WirelessDeviceKind::Mouse, "AULA SC580SE"),
            AulaProtocol::MouseKunlunX5 => (WirelessDeviceKind::Mouse, "AULA Kunlun X5"),
            AulaProtocol::F108ProSonix => (WirelessDeviceKind::Keyboard, "AULA F108 Pro"),
            AulaProtocol::AppleSharedMchoseBy20 => {
                (WirelessDeviceKind::Keyboard, "MCHOSE Wireless Keyboard")
            }
            AulaProtocol::HeroCable103e | AulaProtocol::Hero8kReceiver106c => {
                (WirelessDeviceKind::Keyboard, "AULA HERO Keyboard")
            }
            _ => (WirelessDeviceKind::Keyboard, "AULA Wireless Keyboard"),
        };

        let parsed: Option<(u8, bool)> = match proto {
            AulaProtocol::F108ProSonix => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_sonix_2001_request();
                let mut buf = [0u8; 33];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 220).max(50),
                        |p| parse_f108_pro_reply(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_f108_pro_reply(&buf[..n]))
                    .map(|pct| (pct, false))
            }
            AulaProtocol::AppleSharedSonixFallback => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_sonix_2001_request();
                let mut buf = [0u8; 33];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 220).max(50),
                        |p| parse_sonix_2001_reply(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_sonix_2001_reply(&buf[..n]))
                    .map(|pct| (pct, false))
            }
            AulaProtocol::AppleSharedMchoseBy20 => {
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
            AulaProtocol::HfdFefc33 => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let mut req = [0u8; 33];
                req[1] = 0xAA;
                req[2] = 0x10;
                let mut buf = [0u8; 33];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| {
                            super::sonix::parse_sonix_5510(
                                p,
                                super::sonix::Sonix5510ChargeMode::NonZero,
                            )
                            .is_some()
                        },
                        cancel,
                    )
                    .and_then(|n| {
                        super::sonix::parse_sonix_5510(
                            &buf[..n],
                            super::sonix::Sonix5510ChargeMode::NonZero,
                        )
                    })
            }
            AulaProtocol::Hfd80a165 => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = super::sonix::build_sonix_aa10_65();
                let mut buf = [0u8; 65];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| {
                            super::sonix::parse_sonix_5510(
                                p,
                                super::sonix::Sonix5510ChargeMode::NonZero,
                            )
                            .is_some()
                        },
                        cancel,
                    )
                    .and_then(|n| {
                        super::sonix::parse_sonix_5510(
                            &buf[..n],
                            super::sonix::Sonix5510ChargeMode::NonZero,
                        )
                    })
            }
            AulaProtocol::HeroCable103e => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let req = build_hero_cable_request();
                let mut buf = [0u8; 64];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| parse_hero_cable_reply(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_hero_cable_reply(&buf[..n]))
            }
            AulaProtocol::Hero8kReceiver106c => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                probe_hero_8k_receiver(device, &session, cancel, budget)
            }
            AulaProtocol::MouseV9Max { require_start_ack } => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                probe_v9_max(&session, require_start_ack, cancel, budget)
            }
            AulaProtocol::MouseSc580 => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let mut req = [0u8; 33];
                req[..4].copy_from_slice(&[0x00, 0x30, 0x00, 0x01]);
                let mut buf = [0u8; 33];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| parse_sc580_reply(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_sc580_reply(&buf[..n]))
            }
            AulaProtocol::MouseEweadnS9 => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let mut req = [0u8; 33];
                req[1] = 0x30;
                let mut buf = [0u8; 33];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 240).max(50),
                        |p| parse_sc580_model_reply(p, b"M156").is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_sc580_model_reply(&buf[..n], b"M156"))
            }
            AulaProtocol::MouseSc580Se => {
                let Some(session) = HidSession::open(&device.path, true) else {
                    continue;
                };
                let mut req = [0u8; 33];
                req[..5].copy_from_slice(&[0x0C, 0x01, 0x20, 0x00, 0x01]);
                if !session.set_feature(&req) {
                    continue;
                }
                let mut found = None;
                let mut rep = [0u8; 33];
                for _ in 0..3 {
                    if !sleep_capped(20, budget, cancel) {
                        break;
                    }
                    rep.fill(0);
                    rep[0] = 0x0C;
                    if session.get_feature(&mut rep)
                        && let Some(val) = parse_sc580se_reply(&rep)
                    {
                        found = Some(val);
                        break;
                    }
                }
                found
            }
            AulaProtocol::MouseKunlunX5 => {
                let Some(session) = HidSession::open(&device.path, false) else {
                    continue;
                };
                let mut link_req = [0u8; 64];
                link_req[0] = 0x0B;
                link_req[1] = 0xD0;
                let mut buf = [0u8; 64];
                let linked = session
                    .transact(
                        &link_req,
                        &mut buf,
                        remaining_budget_ms(budget, 200).max(50),
                        |p| parse_kunlun_x5_link(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_kunlun_x5_link(&buf[..n]));
                if linked != Some(true) {
                    continue;
                }
                let mut bat_req = [0u8; 64];
                bat_req[0] = 0x0B;
                bat_req[1] = 0x81;
                session
                    .transact(
                        &bat_req,
                        &mut buf,
                        remaining_budget_ms(budget, 200).max(50),
                        |p| parse_kunlun_x5_battery(p).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_kunlun_x5_battery(&buf[..n]))
                    .map(|(pct, chg, _full)| (pct, chg))
            }
        };

        if let Some((pct, chg)) = parsed {
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                default_name.to_owned()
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
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if !is_aula_reserved_device(device) {
        return;
    }
    let res = match match_aula_collection(device, None) {
        Some(AulaProtocol::F108ProSonix) => Ok("aula_f108_pro"),
        Some(AulaProtocol::AppleSharedMchoseBy20) => Ok("apple_shared_by20"),
        Some(AulaProtocol::AppleSharedSonixFallback) => Ok("apple_shared_sonix"),
        Some(AulaProtocol::HfdFefc33 | AulaProtocol::Hfd80a165) => Ok("aula_hfd"),
        Some(AulaProtocol::HeroCable103e) => Ok("aula_hero_cable"),
        Some(AulaProtocol::Hero8kReceiver106c) => Ok("aula_hero_8k"),
        Some(AulaProtocol::MouseV9Max { .. }) => Ok("aula_v9_max"),
        Some(AulaProtocol::MouseSc580) => Ok("aula_sc580"),
        Some(AulaProtocol::MouseEweadnS9) => Ok("eweadn_s9"),
        Some(AulaProtocol::MouseSc580Se) => Ok("aula_sc580se"),
        Some(AulaProtocol::MouseKunlunX5) => Ok("aula_kunlun_x5"),
        None => Err("usage_page_iface_or_length"),
    };
    probe("AULA", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aula_wire_43_hero_8k_5_frames_acks_kunlun_x5_and_sc580_vectors() {
        // Wire §4.3 worked test vector 1: HERO 106C exact 5-frame request + ACKs
        let frames = build_hero_8k_frames();
        assert_eq!(
            frames[0],
            [
                0x09, 0x66, 0x05, 0x01, 0x8E, 0x09, 0x87, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x8B
            ]
        );
        assert_eq!(
            frames[1],
            [
                0x09, 0x66, 0x05, 0x82, 0x0E, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0xFB
            ]
        );
        assert_eq!(
            frames[2],
            [
                0x09, 0x66, 0x05, 0x83, 0x8E, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x7C
            ]
        );
        assert_eq!(
            frames[3],
            [
                0x09, 0x66, 0x85, 0x04, 0x0E, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0xFD
            ]
        );
        assert_eq!(
            frames[4],
            [
                0x09, 0x66, 0x85, 0x05, 0x88, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x6E, 0xE6,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00
            ]
        );

        let expected_acks = [
            [0x09, 0x66, 0x05, 0x01, 0x80, 0xEC],
            [0x09, 0x66, 0x05, 0x82, 0x00, 0xED],
            [0x09, 0x66, 0x05, 0x83, 0x80, 0x6E],
            [0x09, 0x66, 0x85, 0x04, 0x00, 0xEF],
            [0x09, 0x66, 0x85, 0x05, 0x80, 0x70],
        ];
        for (frame, exp_ack) in frames.iter().zip(&expected_acks) {
            let ack = build_hero_8k_ack(frame);
            assert_eq!(&ack[..6], exp_ack);
            assert!(is_hero_8k_ack_for(&ack, frame));
        }

        // HERO 8K data reply frame 1 (87% charging)
        let mut h_rep = [0u8; 20];
        h_rep[..13].copy_from_slice(&[
            0x09, 0x66, 0x05, 0x01, 0x8E, 0x87, 0x00, 0x00, 0x00, 0x00, 0x00, 87, 0x10,
        ]);
        h_rep[19] = sum8(&h_rep[1..19]);
        assert_eq!(parse_hero_8k_data_frame1(&h_rep), Some((87, true)));
        h_rep[19] ^= 1;
        assert_eq!(parse_hero_8k_data_frame1(&h_rep), None);

        // HERO cable req checksum 0x6E + reply
        let c_req = build_hero_cable_request();
        assert_eq!(c_req[63], 0x6E);
        let mut c_rep = [0u8; 64];
        c_rep[..9].copy_from_slice(&[0x09, 0x87, 0x00, 0x00, 0x01, 0x00, 0x02, 0x4E, 0x10]);
        c_rep[63] = 0xFFu8.wrapping_sub(sum8(&c_rep[..63]));
        assert_eq!(parse_hero_cable_reply(&c_rep), Some((78, true)));

        // Wire §4.3 worked vector 3: Kunlun X5 (71%, charging)
        let mut kx_link = [0u8; 64];
        kx_link[..5].copy_from_slice(&[0x0A, 0xD0, 0x02, 0x00, 0x01]);
        assert_eq!(parse_kunlun_x5_link(&kx_link), Some(true));
        let mut kx_bat = [0u8; 64];
        kx_bat[..4].copy_from_slice(&[0x0A, 0x81, 0x2F, 0x00]);
        kx_bat[17] = 0x01;
        kx_bat[18] = 0x47;
        kx_bat[19] = 0x00;
        assert_eq!(parse_kunlun_x5_battery(&kx_bat), Some((71, true, false)));
        kx_bat[19] = 0x01;
        kx_bat[17] = 0x00;
        kx_bat[18] = 100;
        assert_eq!(parse_kunlun_x5_battery(&kx_bat), Some((100, true, true)));

        // SC580 spec vector: 30 00 01 0B 4D 31 33 37 01 16 11 AA 01 3A 01 ... F6 -> 58%, chg
        let mut sc = [0u8; 32];
        sc[..15].copy_from_slice(&[
            0x30, 0x00, 0x01, 0x0B, 0x4D, 0x31, 0x33, 0x37, 0x01, 0x16, 0x11, 0xAA, 0x01, 0x3A,
            0x01,
        ]);
        sc[31] = 0xF6;
        assert_eq!(parse_sc580_reply(&sc), Some((58, true)));
        sc[31] ^= 1;
        assert_eq!(parse_sc580_reply(&sc), None);

        // EWEADN S9 captures: 89% and 83%, not charging, same checksum with model M156.
        for (level, checksum) in [(0x59u8, 0x99u8), (0x53, 0x93)] {
            let mut s9 = [0u8; 33];
            s9[..16].copy_from_slice(&[
                0x00, 0x30, 0x00, 0x01, 0x0B, 0x4D, 0x31, 0x35, 0x36, 0x01, 0x16, 0x95, 0xAA, 0x00,
                level, 0x01,
            ]);
            s9[32] = checksum;
            assert_eq!(parse_sc580_model_reply(&s9, b"M156"), Some((level, false)));
            assert_eq!(parse_sc580_reply(&s9), None);
            s9[32] ^= 1;
            assert_eq!(parse_sc580_model_reply(&s9, b"M156"), None);
        }

        // V9 Max+ reply
        let mut v9 = [0u8; 64];
        v9[..10].copy_from_slice(&[0x04, 0x00, 0x00, 0x1A, 0, 0, 0, 0, 62, 1]);
        assert_eq!(parse_v9_max_reply(&v9), Some((62, true)));
    }
}
