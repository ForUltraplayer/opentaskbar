//! LeadJoy wireless controllers (`4131:3519`, LiteEMF / Zhiwan MessagePack).
//!
//! Implements wire specification §5.6 (1 `implement` entry):
//! - `iface 4, 0xFF80:0x0001`, 64B unnumbered (`65B` with `0x00`).
//! - Frame: `A5 <total_len> CC <MessagePack> <sum8>`.
//! - Request: `[0x00, 0xA5, 0x08, 0xCC, 0x81, 0xA1, 0x63, 0x0E, 0x0C, 0...]` (`{"c":14}`).
//! - Reply: MessagePack map requiring `c == 14 && e == 0`, nested `r.mb` (`1..=100`), `r.cs` (`1` chg).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{
    drain_session_input, path_matches_interface, remaining_budget_ms, sum8,
};
use crate::wireless_battery::vendors::*;

pub const LEADJOY_VID: u16 = 0x4131;
pub const LEADJOY_PID: u16 = 0x3519;

pub fn is_leadjoy_collection(device: &HidDevice) -> bool {
    device.vid == LEADJOY_VID
        && device.pid == LEADJOY_PID
        && device.usage_page == 0xFF80
        && device.usage == 0x0001
        && matches!(device.input_len, 64 | 65)
        && matches!(device.output_len, 64 | 65)
        && path_matches_interface(&device.path, 4)
}

/// Builds LeadJoy `{"c":14}` 65-byte request (`00 A5 08 CC 81 A1 63 0E 0C 0...`).
pub fn build_leadjoy_request(out_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; out_len.max(65)];
    let payload = [0xA5, 0x08, 0xCC, 0x81, 0xA1, 0x63, 0x0E, 0x0C];
    if req.len() >= 65 {
        req[0] = 0x00;
        req[1..9].copy_from_slice(&payload);
    } else {
        req[..8].copy_from_slice(&payload);
    }
    req
}

// ---------------------------------------------------------------------------
// Minimal zero-dependency MessagePack decoder for LeadJoy replies
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum MpVal<'a> {
    Int(i64),
    Uint(u64),
    Str(&'a str),
    Map(Vec<(&'a str, MpVal<'a>)>),
    Other,
}

fn mp_read<'a>(data: &'a [u8], pos: &mut usize, depth: u8) -> Option<MpVal<'a>> {
    if depth > 6 || *pos >= data.len() {
        return None;
    }
    let tag = data[*pos];
    *pos += 1;
    match tag {
        0x00..=0x7F => Some(MpVal::Uint(u64::from(tag))),
        0xE0..=0xFF => Some(MpVal::Int(i64::from(tag as i8))),
        0x80..=0x8F => mp_read_map(data, pos, usize::from(tag & 0x0F), depth + 1),
        0x90..=0x9F => {
            let count = usize::from(tag & 0x0F);
            for _ in 0..count {
                mp_read(data, pos, depth + 1)?;
            }
            Some(MpVal::Other)
        }
        0xA0..=0xBF => mp_read_str(data, pos, usize::from(tag & 0x1F)),
        0xC0 | 0xC2 | 0xC3 => Some(MpVal::Other),
        0xCC => {
            let b = *data.get(*pos)?;
            *pos += 1;
            Some(MpVal::Uint(u64::from(b)))
        }
        0xCD => {
            let s = data.get(*pos..*pos + 2)?;
            *pos += 2;
            Some(MpVal::Uint(u64::from(u16::from_be_bytes([s[0], s[1]]))))
        }
        0xCE => {
            let s = data.get(*pos..*pos + 4)?;
            *pos += 4;
            Some(MpVal::Uint(u64::from(u32::from_be_bytes([
                s[0], s[1], s[2], s[3],
            ]))))
        }
        0xD0 => {
            let b = *data.get(*pos)?;
            *pos += 1;
            Some(MpVal::Int(i64::from(b as i8)))
        }
        0xD1 => {
            let s = data.get(*pos..*pos + 2)?;
            *pos += 2;
            Some(MpVal::Int(i64::from(i16::from_be_bytes([s[0], s[1]]))))
        }
        0xD2 => {
            let s = data.get(*pos..*pos + 4)?;
            *pos += 4;
            Some(MpVal::Int(i64::from(i32::from_be_bytes([
                s[0], s[1], s[2], s[3],
            ]))))
        }
        0xD9 => {
            let len = usize::from(*data.get(*pos)?);
            *pos += 1;
            mp_read_str(data, pos, len)
        }
        0xDE => {
            let s = data.get(*pos..*pos + 2)?;
            *pos += 2;
            let count = usize::from(u16::from_be_bytes([s[0], s[1]]));
            mp_read_map(data, pos, count, depth + 1)
        }
        0xDC => {
            let s = data.get(*pos..*pos + 2)?;
            *pos += 2;
            let count = usize::from(u16::from_be_bytes([s[0], s[1]]));
            for _ in 0..count {
                mp_read(data, pos, depth + 1)?;
            }
            Some(MpVal::Other)
        }
        0xC4 => {
            let len = usize::from(*data.get(*pos)?);
            *pos = pos.checked_add(len)?;
            if *pos > data.len() {
                return None;
            }
            Some(MpVal::Other)
        }
        _ => None,
    }
}

fn mp_read_str<'a>(data: &'a [u8], pos: &mut usize, len: usize) -> Option<MpVal<'a>> {
    let end = pos.checked_add(len)?;
    let slice = data.get(*pos..end)?;
    *pos = end;
    let s = std::str::from_utf8(slice).ok()?;
    Some(MpVal::Str(s))
}

fn mp_read_map<'a>(data: &'a [u8], pos: &mut usize, count: usize, depth: u8) -> Option<MpVal<'a>> {
    if count > 32 {
        return None;
    }
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let key = mp_read(data, pos, depth)?;
        let val = mp_read(data, pos, depth)?;
        if let MpVal::Str(k) = key {
            entries.push((k, val));
        }
    }
    Some(MpVal::Map(entries))
}

fn mp_as_u64(v: &MpVal<'_>) -> Option<u64> {
    match *v {
        MpVal::Uint(u) => Some(u),
        MpVal::Int(i) if i >= 0 => Some(i as u64),
        _ => None,
    }
}

/// Parses a LeadJoy `A5 <len> CC <MessagePack> <sum8>` reply for `{"c":14,"e":0,"r":{"mb":..,"cs":..}}`.
pub fn parse_leadjoy_reply(raw: &[u8]) -> Option<(u8, bool)> {
    let r = if raw.len() >= 2 && raw[0] == 0x00 && raw[1] == 0xA5 {
        &raw[1..]
    } else {
        raw
    };
    if r.len() < 5 || r[0] != 0xA5 || r[2] != 0xCC {
        return None;
    }
    let total_len = usize::from(r[1]);
    if total_len < 5 || total_len > r.len() {
        return None;
    }
    if sum8(&r[..total_len - 1]) != r[total_len - 1] {
        return None;
    }
    let payload = &r[3..total_len - 1];
    let mut pos = 0usize;
    let MpVal::Map(top) = mp_read(payload, &mut pos, 0)? else {
        return None;
    };
    let mut c_val = None;
    let mut e_val = None;
    let mut r_map: Option<&[(&str, MpVal<'_>)]> = None;
    for (k, v) in &top {
        match *k {
            "c" => c_val = mp_as_u64(v),
            "e" => e_val = mp_as_u64(v),
            "r" => {
                if let MpVal::Map(inner) = v {
                    r_map = Some(inner.as_slice());
                }
            }
            _ => {}
        }
    }
    if c_val != Some(14) || e_val != Some(0) {
        return None;
    }
    let inner = r_map?;
    let mut mb = None;
    let mut cs = None;
    for (k, v) in inner {
        match *k {
            "mb" => mb = mp_as_u64(v),
            "cs" => cs = mp_as_u64(v),
            _ => {}
        }
    }
    let level = u8::try_from(mb?).ok()?;
    if !(1..=100).contains(&level) {
        return None;
    }
    let charging = cs == Some(1);
    Some((level, charging))
}

pub(crate) fn probe_leadjoy(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    if policy.listen_only {
        return Vec::new();
    }
    let has_any = devices
        .iter()
        .any(|d| !policy.is_vid_disabled(d.vid, &d.product) && is_leadjoy_collection(d));
    if !has_any {
        return Vec::new();
    }

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_leadjoy_collection(device)
            || policy.is_vid_disabled(device.vid, &device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let in_len = usize::from(device.input_len).max(65);
        drain_session_input(&session, in_len, 16);
        let req = build_leadjoy_request(usize::from(device.output_len));
        let mut buf = vec![0u8; in_len];
        for _ in 0..2 {
            if budget.expired(cancel) {
                break;
            }
            let timeout = remaining_budget_ms(budget, 250).max(50);
            if let Some(n) = session.transact(
                &req,
                &mut buf,
                timeout,
                |pkt| parse_leadjoy_reply(pkt).is_some(),
                cancel,
            ) && let Some((pct, chg)) = parse_leadjoy_reply(&buf[..n])
            {
                seen.insert(device.id("hid"));
                let name = if device.product.trim().is_empty() {
                    "LeadJoy Controller".to_owned()
                } else {
                    device.product.trim().to_owned()
                };
                result.push(reading_with_meta(
                    device.id("gamepad"),
                    name,
                    percent_01(i32::from(pct)),
                    true,
                    chg,
                    BatterySource::GamepadHid,
                    WirelessDeviceKind::Gamepad,
                    None,
                ));
                break;
            }
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if device.vid != LEADJOY_VID {
        return;
    }
    let res = if device.pid != LEADJOY_PID {
        Err("pid")
    } else if is_leadjoy_collection(device) {
        Ok("liteemf_msgpack")
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("LeadJoy", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leadjoy_spec_56_msgpack_vector_and_validation() {
        let req = build_leadjoy_request(65);
        assert_eq!(
            &req[..9],
            &[0x00, 0xA5, 0x08, 0xCC, 0x81, 0xA1, 0x63, 0x0E, 0x0C]
        );
        assert_eq!(sum8(&req[1..8]), 0x0C);

        // Spec vector: {"c":14,"e":0,"r":{"mb":65,"cs":1}} -> 65%, charging=true
        let rep = [
            0xA5, 0x16, 0xCC, 0x83, 0xA1, 0x63, 0x0E, 0xA1, 0x65, 0x00, 0xA1, 0x72, 0x82, 0xA2,
            0x6D, 0x62, 0x41, 0xA2, 0x63, 0x73, 0x01, 0xE2,
        ];
        assert_eq!(parse_leadjoy_reply(&rep), Some((65, true)));

        // Discharging (cs=0, mb=100) with leading 0x00
        let mut rep_full = vec![0x00];
        rep_full.extend_from_slice(&rep);
        rep_full[17] = 100; // mb = 100
        rep_full[21] = 0; // cs = 0
        let len = rep_full.len();
        rep_full[len - 1] = sum8(&rep_full[1..len - 1]);
        assert_eq!(parse_leadjoy_reply(&rep_full), Some((100, false)));

        // Wrong checksum / error e!=0 / wrong cmd c!=14 / mb==0 / mb>100 / short -> None
        let mut bad_chk = rep;
        bad_chk[21] ^= 0x01;
        assert_eq!(parse_leadjoy_reply(&bad_chk), None);

        let mut bad_e = rep;
        bad_e[9] = 1;
        bad_e[21] = sum8(&bad_e[..21]);
        assert_eq!(parse_leadjoy_reply(&bad_e), None);

        let mut bad_c = rep;
        bad_c[6] = 15;
        bad_c[21] = sum8(&bad_c[..21]);
        assert_eq!(parse_leadjoy_reply(&bad_c), None);

        let mut bad_mb = rep;
        bad_mb[16] = 0;
        bad_mb[21] = sum8(&bad_mb[..21]);
        assert_eq!(parse_leadjoy_reply(&bad_mb), None);

        assert_eq!(parse_leadjoy_reply(&rep[..21]), None);
    }
}
