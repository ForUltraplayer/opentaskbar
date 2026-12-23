//! SONiX 2.4 GHz wireless keyboard dongles and multi-brand OEMs (`0C45`, `342D`, etc.).
//!
//! Implements wire specification §4.2 (40 `implement` entries, correcting `FACE` -> `342D`):
//! - Standard SONiX `20 01 ... 21` (33B on `FF60:0061`)
//! - Strict `0C45:FEFE` / `0C45:FEF9` product & sibling gating:
//!   - X66 / AK980 (`20 01` only, iface 3 for AK980)
//!   - GANSS GS3075T (`AA 10 18` -> `55 10`, `[25]` level, `[26] in {1, 2}` charging)
//!   - EWEADN X87 (`"2.4G Dongle"` + sibling `iface 4, FF59:0061`, `AA 10 18 00 00 00 01`)
//!   - WEIKAV NUT75 (`AA 10 18` -> `55 10`, `[25]` level, `[26] == 1` charging)
//! - Device-info-only receivers `0C45:FEFA` & `0C45:8012` (65B `AA 10 38 ... 01` or 33B `AA 10 18`)
//! - Optional 2-packet `AA 10` `GET_DEVICE_INFO` fallback (48B reassembly).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{
    drain_session_input, path_interface_number, path_matches_interface, remaining_budget_ms,
    usb_device_group_key,
};
use crate::wireless_battery::vendors::*;

pub const SONIX_VID: u16 = 0x0C45;

pub const SONIX_VID_PIDS: &[(u16, u16)] = &[
    // 0x0C45 SONiX / OEMs
    (0x0C45, 0xFDFD),
    (0x0C45, 0xFEFE),
    (0x0C45, 0xFEF9),
    (0x0C45, 0xFEFA),
    (0x0C45, 0x8012),
    // 0x342D (corrected from FACE typo in devices-v2.csv)
    (0x342D, 0xE407),
    (0x342D, 0xE40B),
    (0x342D, 0xE453),
    (0x342D, 0xE471),
    (0x342D, 0xE479),
    (0x342D, 0xE485),
    (0x342D, 0xE487),
    (0x342D, 0xE489),
    (0x342D, 0xE49F),
    (0x342D, 0xE4BC),
    (0x342D, 0xE4C2),
    (0x342D, 0xE4C5),
    (0x342D, 0xE51A),
    (0x342D, 0xE537),
    (0x342D, 0xE543),
    (0x342D, 0xEA80),
    // Other OEM VIDs
    (0x0DB0, 0x0CA0),
    (0x0DB0, 0x8A8F),
    (0x19F5, 0x3245),
    (0x19F5, 0x32F5),
    (0x362D, 0xD028),
    (0x362D, 0xD101),
    (0x36B0, 0x2003),
    (0x36B0, 0x3005),
    (0x36B0, 0x3035),
    (0x36B0, 0x30BD),
    (0x36B0, 0x3122),
    (0x373B, 0x1053),
    (0x373B, 0x111F),
    (0x373B, 0x1151),
    (0x373B, 0x1193),
    (0x373B, 0x11FF),
    (0x388D, 0x0003),
    (0x55D4, 0x0664),
    (0x6D66, 0x8572),
    (0x6D66, 0x8888),
    (0xFFFE, 0x003D),
    (0xFFFE, 0x0047),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SonixVariant {
    Standard2001Only,
    StandardWithInfoFallback,
    Gs3075t,
    EweadnX87,
    Nut75,
    DeviceInfoOnly { len65: bool },
}

pub fn is_sonix_pid(vid: u16, pid: u16) -> bool {
    SONIX_VID_PIDS.contains(&(vid, pid))
}

pub fn is_sonix_reserved_device(device: &HidDevice) -> bool {
    is_sonix_pid(device.vid, device.pid) && device.usage_page == 0xFF60 && device.usage == 0x0061
}

fn has_eweadn_x87_sibling(devices: &[HidDevice], target: &HidDevice) -> bool {
    let key = usb_device_group_key(target);
    devices.iter().any(|d| {
        usb_device_group_key(d) == key
            && path_interface_number(&d.path) == Some(4)
            && d.usage_page == 0xFF59
            && d.usage == 0x0061
    })
}

pub fn match_sonix_collection(
    device: &HidDevice,
    all_devices: Option<&[HidDevice]>,
) -> Option<SonixVariant> {
    if !is_sonix_pid(device.vid, device.pid)
        || device.usage_page != 0xFF60
        || device.usage != 0x0061
    {
        return None;
    }

    // Device-info-only 0C45:FEFA & 0C45:8012 (wire §4.2: 65B or 33B collections).
    if device.vid == SONIX_VID && matches!(device.pid, 0xFEFA | 0x8012) {
        if device.input_len == 65 && device.output_len == 65 {
            return Some(SonixVariant::DeviceInfoOnly { len65: true });
        }
        if device.input_len == 33 && device.output_len == 33 {
            return Some(SonixVariant::DeviceInfoOnly { len65: false });
        }
        return None;
    }

    if device.input_len != 33 || device.output_len != 33 {
        return None;
    }

    if device.vid == SONIX_VID && device.pid == 0xFDFD && !path_matches_interface(&device.path, 3) {
        return None;
    }
    if device.vid == 0x342D && device.pid == 0xE489 && !path_matches_interface(&device.path, 2) {
        return None;
    }

    let lower = device.product.trim().to_ascii_lowercase();
    if device.vid == SONIX_VID && device.pid == 0xFEFE {
        if lower.contains("ak980") {
            return path_matches_interface(&device.path, 3)
                .then_some(SonixVariant::Standard2001Only);
        }
        if lower.contains("x66") {
            return Some(SonixVariant::Standard2001Only);
        }
        if lower.contains("gs3075t") {
            return Some(SonixVariant::Gs3075t);
        }
        if lower == "2.4g dongle"
            && path_matches_interface(&device.path, 3)
            && all_devices.is_some_and(|all| has_eweadn_x87_sibling(all, device))
        {
            return Some(SonixVariant::EweadnX87);
        }
        return Some(SonixVariant::StandardWithInfoFallback);
    }

    if device.vid == SONIX_VID && device.pid == 0xFEF9 && lower.contains("nut75") {
        return Some(SonixVariant::Nut75);
    }

    Some(SonixVariant::StandardWithInfoFallback)
}

pub fn sonix_model_name(vid: u16, pid: u16) -> &'static str {
    match (vid, pid) {
        (0x0C45, 0xFDFD) => "AJAZZ AK820 Pro",
        (0x342D, 0xE407) => "WEIKAV Lucky65 V2",
        (0x342D, 0xE471) => "EPOMAKER TIDE 75",
        (0x342D, 0xE479) => "EPOMAKER P75",
        (0x342D, 0xE485 | 0xE487) => "Royal Kludge Wireless Keyboard",
        (0x342D, 0xE489) => "EPOMAKER Galaxy100",
        (0x342D, 0xE49F) => "Spade65",
        (0x342D, 0xE4BC) => "Redragon Arlokks K742B",
        (0x342D, 0xE4C2 | 0xE4C5) => "MonsGeek M1 V5 VIA",
        (0x342D, 0xE51A) => "WEIKAV NUT65",
        (0x342D, 0xE537) => "WEIKAV MAX102",
        (0x342D, 0xEA80) => "IO Custom 68",
        (0x0DB0, 0x0CA0) => "MSI FORGE TKL Wireless",
        (0x0DB0, 0x8A8F) => "MSI FORGE GK600 TKL Wireless",
        (0x19F5, 0x3245) => "NuPhy Air75 V2",
        (0x19F5, 0x32F5) => "NuPhy Halo75 V2",
        (0x362D, 0xD028) => "SKN Qinglong",
        (0x362D, 0xD101) | (0x36B0, 0x3005) => "Linky87 Wireless Keyboard",
        (0x36B0, 0x3035) => "CIDOO QK61",
        (0x36B0, 0x30BD) => "Essential75 Wireless Keyboard",
        (0x36B0, 0x3122) => "CIDOO QK104 PRO",
        (0x373B, 0x1053) => "MAD60 Wireless Keyboard",
        (0x373B, 0x111F) => "ATK A87 Pro",
        (0x373B, 0x1151) => "ATK A98 Pro",
        (0x373B, 0x1193) => "REKT Hiro 60",
        (0x373B, 0x11FF) => "ATK YOGO 75 PRO",
        (0x388D, 0x0003) => "Lofree Flow2",
        (0x55D4, 0x0664) => "W-SOFLE Wireless Keyboard",
        (0x6D66, 0x8572) => "Meletrix Zoom64",
        (0x6D66, 0x8888) => "Meletrix Zoom75",
        (0xFFFE, 0x003D) => "CM81 Zeno",
        (0xFFFE, 0x0047) => "Vortex NS75",
        _ => "SONiX Wireless Keyboard",
    }
}

// ---------------------------------------------------------------------------
// Pure frame builders & parsers
// ---------------------------------------------------------------------------

pub fn build_sonix_2001() -> [u8; 33] {
    let mut req = [0u8; 33];
    req[0] = 0x00;
    req[1] = 0x20;
    req[2] = 0x01;
    req[32] = 0x21;
    req
}

pub fn build_sonix_aa10_33(size: u8, addr: u8, last: u8) -> [u8; 33] {
    let mut req = [0u8; 33];
    req[0] = 0x00;
    req[1] = 0xAA;
    req[2] = 0x10;
    req[3] = size;
    req[4] = addr;
    req[7] = last;
    req
}

pub fn build_sonix_aa10_65() -> [u8; 65] {
    let mut req = [0u8; 65];
    req[0] = 0x00;
    req[1] = 0xAA;
    req[2] = 0x10;
    req[3] = 0x38;
    req[7] = 0x01;
    req
}

pub fn strip_sonix_zero(raw: &[u8]) -> &[u8] {
    if raw.len() >= 2 && raw[0] == 0x00 && matches!(raw[1], 0x20 | 0x55) {
        &raw[1..]
    } else {
        raw
    }
}

/// Parses standard SONiX `20 01 00 <pct>` reply (`0..=100`, no charging flag).
pub fn parse_sonix_2001(raw: &[u8]) -> Option<u8> {
    let r = strip_sonix_zero(raw);
    if r.len() < 4 || r[0] != 0x20 || r[1] != 0x01 || r[2] != 0x00 || r[3] > 100 {
        return None;
    }
    Some(r[3])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sonix5510ChargeMode {
    NonZero,
    OneOrTwo,
    OnlyOne,
    X87Strict,
}

/// Parses `55 10` reply (wire §4.2): strip optional `0x00`, require `r[0..2] == [0x55, 0x10]`,
/// `r[25] in 1..=100`, and charge flag at `r[26]`.
pub fn parse_sonix_5510(raw: &[u8], mode: Sonix5510ChargeMode) -> Option<(u8, bool)> {
    let r = strip_sonix_zero(raw);
    if r.len() < 27 || r[0] != 0x55 || r[1] != 0x10 {
        return None;
    }
    if mode == Sonix5510ChargeMode::X87Strict
        && (r[2] != 0x18 || r[3] != 0x00 || r[4] != 0x00 || r[5] != 0x00 || r[6] > 1 || r[7] != 0)
    {
        return None;
    }
    let level = r[25];
    if !(1..=100).contains(&level) {
        return None;
    }
    let chg = match mode {
        Sonix5510ChargeMode::NonZero | Sonix5510ChargeMode::X87Strict => r[26] != 0,
        Sonix5510ChargeMode::OneOrTwo => matches!(r[26], 1 | 2),
        Sonix5510ChargeMode::OnlyOne => r[26] == 1,
    };
    Some((level, chg))
}

/// Parses 48-byte reassembled `GET_DEVICE_INFO` (`AA 10` 2-packet reply):
/// `info[16] <= 3 && info[17] in 1..=100`, `charging = info[18] != 0`.
pub fn parse_sonix_device_info_48(info: &[u8]) -> Option<(u8, bool)> {
    if info.len() < 19 || info[16] > 3 || !(1..=100).contains(&info[17]) {
        return None;
    }
    Some((info[17], info[18] != 0))
}

// ---------------------------------------------------------------------------
// Live probe
// ---------------------------------------------------------------------------

fn query_sonix_5510(
    session: &HidSession,
    req: &[u8],
    in_len: usize,
    mode: Sonix5510ChargeMode,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<(u8, bool)> {
    let mut buf = vec![0u8; in_len.max(33)];
    let timeout = remaining_budget_ms(budget, 250).max(50);
    let n = session.transact(
        req,
        &mut buf,
        timeout,
        |pkt| parse_sonix_5510(pkt, mode).is_some(),
        cancel,
    )?;
    parse_sonix_5510(&buf[..n], mode)
}

fn query_sonix_2pkt_info(
    session: &HidSession,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<(u8, bool)> {
    let mut info = [0u8; 48];
    let mut buf = [0u8; 33];
    for (idx, (addr, last)) in [(0u8, 0u8), (24u8, 1u8)].into_iter().enumerate() {
        if budget.expired(cancel) {
            return None;
        }
        let req = build_sonix_aa10_33(24, addr, last);
        let timeout = remaining_budget_ms(budget, 200).max(50);
        let n = session.transact(
            &req,
            &mut buf,
            timeout,
            |pkt| {
                let r = strip_sonix_zero(pkt);
                r.len() >= 32 && r[0] == 0x55 && r[1] == 0x10
            },
            cancel,
        )?;
        let r = strip_sonix_zero(&buf[..n]);
        if r.len() < 32 {
            return None;
        }
        let dst = idx * 24;
        info[dst..dst + 24].copy_from_slice(&r[8..32]);
    }
    parse_sonix_device_info_48(&info)
}

pub(crate) fn probe_sonix(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let has_any = devices
        .iter()
        .any(|d| match_sonix_collection(d, Some(devices)).is_some());
    if !has_any {
        return Vec::new();
    }

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if seen.contains(&device.id("hid")) || is_nuphy_sonix_collection(device) {
            continue;
        }
        let Some(variant) = match_sonix_collection(device, Some(devices)) else {
            continue;
        };
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let parsed: Option<(u8, bool)> = match variant {
            SonixVariant::Standard2001Only => {
                let req = build_sonix_2001();
                let mut buf = [0u8; 33];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 250).max(50),
                        |pkt| parse_sonix_2001(pkt).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_sonix_2001(&buf[..n]))
                    .map(|pct| (pct, false))
            }
            SonixVariant::StandardWithInfoFallback => {
                let req = build_sonix_2001();
                let mut buf = [0u8; 33];
                session
                    .transact(
                        &req,
                        &mut buf,
                        remaining_budget_ms(budget, 220).max(50),
                        |pkt| parse_sonix_2001(pkt).is_some(),
                        cancel,
                    )
                    .and_then(|n| parse_sonix_2001(&buf[..n]))
                    .map(|pct| (pct, false))
                    .or_else(|| query_sonix_2pkt_info(&session, cancel, budget))
            }
            SonixVariant::Gs3075t => {
                let req = build_sonix_aa10_33(0x18, 0, 0);
                query_sonix_5510(
                    &session,
                    &req,
                    33,
                    Sonix5510ChargeMode::OneOrTwo,
                    cancel,
                    budget,
                )
            }
            SonixVariant::EweadnX87 => {
                drain_session_input(&session, 33, 4);
                let req = build_sonix_aa10_33(0x18, 0, 1);
                query_sonix_5510(
                    &session,
                    &req,
                    33,
                    Sonix5510ChargeMode::X87Strict,
                    cancel,
                    budget,
                )
            }
            SonixVariant::Nut75 => {
                let req = build_sonix_aa10_33(0x18, 0, 0);
                query_sonix_5510(
                    &session,
                    &req,
                    33,
                    Sonix5510ChargeMode::OnlyOne,
                    cancel,
                    budget,
                )
            }
            SonixVariant::DeviceInfoOnly { len65: true } => {
                let req = build_sonix_aa10_65();
                query_sonix_5510(
                    &session,
                    &req,
                    65,
                    Sonix5510ChargeMode::NonZero,
                    cancel,
                    budget,
                )
            }
            SonixVariant::DeviceInfoOnly { len65: false } => {
                let req1 = build_sonix_aa10_33(0x18, 0, 0);
                let req2 = build_sonix_aa10_33(0x18, 0x18, 0);
                let req3 = build_sonix_aa10_33(0x08, 0x30, 1);
                query_sonix_5510(
                    &session,
                    &req1,
                    33,
                    Sonix5510ChargeMode::NonZero,
                    cancel,
                    budget,
                )
                .or_else(|| {
                    query_sonix_5510(
                        &session,
                        &req2,
                        33,
                        Sonix5510ChargeMode::NonZero,
                        cancel,
                        budget,
                    )
                })
                .or_else(|| {
                    query_sonix_5510(
                        &session,
                        &req3,
                        33,
                        Sonix5510ChargeMode::NonZero,
                        cancel,
                        budget,
                    )
                })
            }
        };

        if let Some((pct, chg)) = parsed {
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                sonix_model_name(device.vid, device.pid).to_owned()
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
    if !is_sonix_pid(device.vid, device.pid) || is_nuphy_sonix_collection(device) {
        return;
    }
    let res = match match_sonix_collection(device, None) {
        Some(SonixVariant::Standard2001Only) => Ok("sonix_2001_only"),
        Some(SonixVariant::StandardWithInfoFallback) => Ok("sonix_2001"),
        Some(SonixVariant::Gs3075t) => Ok("sonix_gs3075t"),
        Some(SonixVariant::EweadnX87) => Ok("sonix_x87"),
        Some(SonixVariant::Nut75) => Ok("sonix_nut75"),
        Some(SonixVariant::DeviceInfoOnly { .. }) => Ok("sonix_aa10_info"),
        None => Err("usage_page_iface_or_length"),
    };
    probe("SONiX", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sonix_spec_42_vectors_variants_and_bounds() {
        let req = build_sonix_2001();
        assert_eq!(req[0], 0x00);
        assert_eq!(req[1], 0x20);
        assert_eq!(req[2], 0x01);
        assert_eq!(req[32], 0x21);

        // Standard reply: 20 01 00 58 -> 88%; >100% rejected
        assert_eq!(parse_sonix_2001(&[0x20, 0x01, 0x00, 0x58]), Some(88));
        assert_eq!(parse_sonix_2001(&[0x00, 0x20, 0x01, 0x00, 0x64]), Some(100));
        assert_eq!(parse_sonix_2001(&[0x20, 0x01, 0x00, 0x65]), None);
        assert_eq!(parse_sonix_2001(&[0x20, 0x02, 0x00, 0x50]), None);

        // GS3075T reply: 55 10 18 00 ... [25]=0x4A [26]=0x02 -> 74%, charging=true
        let mut gs = [0u8; 32];
        gs[0] = 0x55;
        gs[1] = 0x10;
        gs[2] = 0x18;
        gs[25] = 0x4A;
        gs[26] = 0x02;
        assert_eq!(
            parse_sonix_5510(&gs, Sonix5510ChargeMode::OneOrTwo),
            Some((74, true))
        );
        // NUT75: [26]==2 is NOT charging, [26]==1 IS charging
        assert_eq!(
            parse_sonix_5510(&gs, Sonix5510ChargeMode::OnlyOne),
            Some((74, false))
        );
        gs[26] = 0x01;
        assert_eq!(
            parse_sonix_5510(&gs, Sonix5510ChargeMode::OnlyOne),
            Some((74, true))
        );
        // Leading 0x00 stripped cleanly per wire §4.2
        let mut gs33 = vec![0x00];
        gs33.extend_from_slice(&gs);
        assert_eq!(
            parse_sonix_5510(&gs33, Sonix5510ChargeMode::OneOrTwo),
            Some((74, true))
        );
        // 0% or 101% or short rejected
        gs[25] = 0;
        assert_eq!(parse_sonix_5510(&gs, Sonix5510ChargeMode::NonZero), None);
        gs[25] = 101;
        assert_eq!(parse_sonix_5510(&gs, Sonix5510ChargeMode::NonZero), None);
        assert_eq!(
            parse_sonix_5510(&gs[..26], Sonix5510ChargeMode::NonZero),
            None
        );

        // 48-byte GET_DEVICE_INFO reassembly
        let mut info = [0u8; 48];
        info[16] = 1;
        info[17] = 63;
        info[18] = 1;
        assert_eq!(parse_sonix_device_info_48(&info), Some((63, true)));
        info[16] = 4;
        assert_eq!(parse_sonix_device_info_48(&info), None);
    }
}
