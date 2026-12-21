//! BEITONG wireless controllers (`VID 0x20BC`).
//!
//! Implements wire specification §5.4 (9 `implement` entries):
//! - `20BC:5128` (KP20): scrambled nibble cipher (`02 AD`), `0x00FF:0x0003` 64B.
//! - `20BC:515C` (KP40D, iface 1, plaintext `02 15` first per wire §5.4 with `02 AD` fallback),
//!   `5130` (KP70), `5127` (KP40), `5159` (KP20D), `5160` (KP70B), `5173`/`5174` (KP70C), `5191`.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::{path_matches_interface, remaining_budget_ms};
use crate::wireless_battery::vendors::*;

pub const BEITONG_VID: u16 = 0x20BC;
pub const BEITONG_KP20_CIPHER_PID: u16 = 0x5128;
pub const BEITONG_KP40D_PID: u16 = 0x515C;
pub const BEITONG_PLAINTEXT_PIDS: &[u16] = &[
    0x515C, 0x5130, 0x5127, 0x5159, 0x5160, 0x5173, 0x5174, 0x5191,
];

const SBOX: [u8; 16] = [
    0x0, 0xA, 0x6, 0xF, 0x1, 0xC, 0x2, 0x9, 0xE, 0x3, 0x7, 0xD, 0x4, 0xB, 0x5, 0x8,
];
const SBOX_INV: [u8; 16] = [
    0x0, 0x4, 0x6, 0x9, 0xC, 0xE, 0x2, 0xA, 0xF, 0x7, 0x1, 0xD, 0x5, 0xB, 0x8, 0x3,
];

pub fn beitong_enc(x: u8) -> u8 {
    (SBOX[usize::from(x >> 4)] << 4) | ((x & 0x0F) ^ 0x08)
}

pub fn beitong_dec(x: u8) -> u8 {
    (SBOX_INV[usize::from(x >> 4)] << 4) | ((x & 0x0F) ^ 0x08)
}

pub fn is_beitong_supported_pid(pid: u16) -> bool {
    pid == BEITONG_KP20_CIPHER_PID || BEITONG_PLAINTEXT_PIDS.contains(&pid)
}

pub fn is_beitong_collection(device: &HidDevice) -> bool {
    if device.vid != BEITONG_VID || !is_beitong_supported_pid(device.pid) {
        return false;
    }
    if device.usage_page != 0x00FF
        || device.usage != 0x0003
        || device.input_len != 64
        || device.output_len != 64
    {
        return false;
    }
    if device.pid == BEITONG_KP40D_PID && !path_matches_interface(&device.path, 1) {
        return false;
    }
    true
}

pub fn beitong_model_name(pid: u16) -> &'static str {
    match pid {
        0x5128 | 0x5191 => "BEITONG KP20",
        0x5159 => "BEITONG KP20D",
        0x5127 => "BEITONG KP40",
        0x515C => "BEITONG KP40D",
        0x5130 => "BEITONG KP70",
        0x5160 => "BEITONG KP70B",
        0x5173 | 0x5174 => "BEITONG KP70C",
        _ => "BEITONG Controller",
    }
}

pub fn build_beitong_cipher_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0x02;
    req[1] = beitong_enc(0x15); // 0xAD
    req
}

pub fn build_beitong_plaintext_request() -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0x02;
    req[1] = 0x15;
    req
}

/// Parses scrambled KP20 reply (`02 AD <enc_pct> <enc_?> <enc_chg> ...`).
pub fn parse_beitong_cipher_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 5 || raw[0] != 0x02 || beitong_dec(raw[1]) != 0x15 || raw[2..5] == [0, 0, 0] {
        return None;
    }
    let pct = beitong_dec(raw[2]);
    if pct > 100 {
        return None;
    }
    let chg = beitong_dec(raw[4]) == 1;
    Some((pct, chg))
}

/// Parses plaintext `02 15` reply (`r[0..2] == [0x02, 0x15]`, rejects all-zero echo).
pub fn parse_beitong_plaintext_reply(raw: &[u8]) -> Option<(u8, bool)> {
    if raw.len() < 5
        || raw[0] != 0x02
        || raw[1] != 0x15
        || raw[2] > 100
        || !raw[2..].iter().any(|&b| b != 0)
    {
        return None;
    }
    let chg = (raw[4] & 0x0F) == 1;
    Some((raw[2], chg))
}

trait BeitongIo {
    fn write_output(&mut self, buf: &[u8], timeout_ms: u32) -> bool;
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize>;
}

struct HidBeitongIo {
    session: HidSession,
}

impl BeitongIo for HidBeitongIo {
    fn write_output(&mut self, buf: &[u8], timeout_ms: u32) -> bool {
        self.session.write_report(buf, timeout_ms) || self.session.set_output_report(buf)
    }

    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        self.session.read_report(buf, timeout_ms)
    }
}

fn query_mode<I: BeitongIo>(
    io: &mut I,
    cipher: bool,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<(u8, bool)> {
    let req = if cipher {
        build_beitong_cipher_request()
    } else {
        build_beitong_plaintext_request()
    };
    if !io.write_output(&req, remaining_budget_ms(budget, 120).max(50)) {
        return None;
    }
    let mut buf = [0u8; 64];
    for _ in 0..5 {
        if budget.expired(cancel) {
            break;
        }
        let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
            break;
        };
        let parsed = if cipher {
            parse_beitong_cipher_reply(&buf[..n])
        } else {
            parse_beitong_plaintext_reply(&buf[..n])
        };
        if parsed.is_some() {
            return parsed;
        }
    }
    None
}

pub(crate) fn probe_beitong(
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
        .any(|d| !policy.is_vid_disabled(d.vid, &d.product) && is_beitong_collection(d));
    if !has_any {
        return Vec::new();
    }

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_beitong_collection(device)
            || policy.is_vid_disabled(device.vid, &device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let mut io = HidBeitongIo { session };
        let parsed = if device.pid == BEITONG_KP20_CIPHER_PID {
            query_mode(&mut io, true, cancel, budget)
        } else if device.pid == BEITONG_KP40D_PID {
            // Wire §5.4: plaintext 02 15 first for KP40D (pcap-confirmed), cipher 02 AD fallback.
            query_mode(&mut io, false, cancel, budget)
                .or_else(|| query_mode(&mut io, true, cancel, budget))
        } else {
            query_mode(&mut io, false, cancel, budget)
        };
        if let Some((pct, chg)) = parsed {
            seen.insert(device.id("hid"));
            let name = if device.product.trim().is_empty() {
                beitong_model_name(device.pid).to_owned()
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
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if device.vid != BEITONG_VID {
        return;
    }
    let res = if !is_beitong_supported_pid(device.pid) {
        Err("pid")
    } else if is_beitong_collection(device) {
        if device.pid == BEITONG_KP20_CIPHER_PID {
            Ok("kp20_cipher")
        } else {
            Ok("plaintext_0215")
        }
    } else {
        Err("usage_page_iface_or_length")
    };
    probe("BEITONG", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beitong_spec_54_cipher_bijection_and_plaintext_vectors() {
        for x in 0..=255u8 {
            assert_eq!(beitong_dec(beitong_enc(x)), x);
            assert_eq!(beitong_enc(beitong_dec(x)), x);
        }
        assert_eq!(beitong_enc(0x15), 0xAD);
        assert_eq!(beitong_enc(64), 0x18);
        assert_eq!(beitong_enc(0), 0x08);
        assert_eq!(beitong_enc(1), 0x09);

        // Spec vector 1: KP20 cipher 02 AD 18 08 09 00... -> 64%, charging=true
        let mut c_rep = [0u8; 64];
        c_rep[..5].copy_from_slice(&[0x02, 0xAD, 0x18, 0x08, 0x09]);
        assert_eq!(parse_beitong_cipher_reply(&c_rep), Some((64, true)));
        // Zero payload / >100 / wrong echo / short rejected
        let mut c_zero = [0u8; 64];
        c_zero[0] = 0x02;
        c_zero[1] = 0xAD;
        assert_eq!(parse_beitong_cipher_reply(&c_zero), None);
        c_rep[2] = beitong_enc(101);
        assert_eq!(parse_beitong_cipher_reply(&c_rep), None);
        assert_eq!(parse_beitong_cipher_reply(&c_rep[..4]), None);

        // Spec vector 2: KP40D/KP70 plaintext 02 15 5A 00 51 ... -> 90%, charging=true
        let mut p_rep = [0u8; 64];
        p_rep[..5].copy_from_slice(&[0x02, 0x15, 0x5A, 0x00, 0x51]);
        assert_eq!(parse_beitong_plaintext_reply(&p_rep), Some((90, true)));
        p_rep[4] = 0x50;
        assert_eq!(parse_beitong_plaintext_reply(&p_rep), Some((90, false)));
        // Request echo (all zeros after 02 15) rejected
        let mut echo = [0u8; 64];
        echo[0] = 0x02;
        echo[1] = 0x15;
        assert_eq!(parse_beitong_plaintext_reply(&echo), None);
        p_rep[2] = 101;
        assert_eq!(parse_beitong_plaintext_reply(&p_rep), None);
    }
}
