//! Flydigi wireless controllers — Direct V2 HID (`5A A5`) ONLY.
//!
//! Implements wire specification §5.3 (HID path only; Space Station named pipe `\\.\pipe\fcs.sock`
//! is intentionally excluded):
//! - `37D7:2401` (Vader 5 Pro), `37D7:2501` (Apex 5, report ID `0x03`), `37D7:2502` (Apex 6/Pro),
//!   `37D7:2414` / `37D7:2601` (Direwolf 4), and `045E:028E` ONLY when `0xFFA0:0x0001` is exposed.
//! - Read-only: NEVER sends "acquire controller".

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::wireless_battery::vendors::phase2::remaining_budget_ms;
use crate::wireless_battery::vendors::*;

pub const FLYDIGI_VID: u16 = 0x37D7;
pub const FLYDIGI_XINPUT_VID: u16 = 0x045E;
pub const FLYDIGI_XINPUT_PID: u16 = 0x028E;

pub const FLYDIGI_PIDS: &[u16] = &[0x2401, 0x2501, 0x2502, 0x2414, 0x2601];

pub fn is_flydigi_hid_collection(device: &HidDevice) -> bool {
    let pid_ok = (device.vid == FLYDIGI_VID && FLYDIGI_PIDS.contains(&device.pid))
        || (device.vid == FLYDIGI_XINPUT_VID && device.pid == FLYDIGI_XINPUT_PID);
    pid_ok
        && device.usage_page == 0xFFA0
        && device.usage == 0x0001
        && device.input_len >= 32
        && device.output_len >= 32
}

pub fn flydigi_model_spec(model_id: u8) -> Option<(&'static str, u8, u8)> {
    match model_id {
        84 => Some(("Flydigi Apex 4", 20, 5)),
        130 => Some(("Flydigi Vader 5 Pro", 20, 5)),
        128 | 129 | 133..=135 => Some(("Flydigi Apex 5", 20, 5)),
        132 | 146..=148 | 151 => Some(("Flydigi Direwolf 4", 20, 5)),
        149 => Some(("Flydigi Apex 6", 10, 10)),
        150 | 152 => Some(("Flydigi Apex 6 Pro", 10, 10)),
        _ => None,
    }
}

pub fn build_flydigi_request(report_id: u8, cmd: u8, sub: u8, out_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; out_len.max(32)];
    req[0] = report_id;
    req[1] = 0x5A;
    req[2] = 0xA5;
    req[3] = cmd;
    req[4] = sub;
    req
}

fn strip_flydigi_header(raw: &[u8]) -> &[u8] {
    if raw.len() >= 3 && raw[0] != 0x5A && raw[1] == 0x5A && raw[2] == 0xA5 {
        &raw[1..]
    } else {
        raw
    }
}

/// Parses Flydigi architecture reply (`5A A5 07 ...`): returns `Some(new_arch)`.
pub fn parse_flydigi_arch_reply(raw: &[u8]) -> Option<bool> {
    let r = strip_flydigi_header(raw);
    if r.len() < 5 || r[0..3] != [0x5A, 0xA5, 0x07] {
        return None;
    }
    Some(r[3] == 1 && r[4] == 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlydigiBatteryInfo {
    pub model_name: &'static str,
    pub percent: u8,
    pub charging: bool,
    pub full: bool,
    pub wired: bool,
}

/// Parses Flydigi info reply (`5A A5 01 ...`):
/// model byte at `o = (r[5] == 0 && r[4] != 0) ? 4 : 5`, link at `r[o+1]`, battery at `r[o+6]`.
pub fn parse_flydigi_info_reply(raw: &[u8], new_arch: bool) -> Option<FlydigiBatteryInfo> {
    let r = strip_flydigi_header(raw);
    if r.len() < 12 || r[0..3] != [0x5A, 0xA5, 0x01] {
        return None;
    }
    let o = if r[5] == 0 && r[4] != 0 { 4 } else { 5 };
    if o + 6 >= r.len() {
        return None;
    }
    let (model_name, step_pct, max_step) = flydigi_model_spec(r[o])?;
    let link = r[o + 1];
    let wired = if new_arch {
        match link {
            0 => true,
            1 => false,
            _ => return None,
        }
    } else {
        match link {
            1 => true,
            2 => false,
            _ => return None,
        }
    };
    let b = r[o + 6];
    let state = b >> 4;
    let step = b & 0x0F;
    if state > 2 || step > max_step {
        return None;
    }
    let percent = if state == 2 {
        100
    } else {
        step.saturating_mul(step_pct).min(100)
    };
    Some(FlydigiBatteryInfo {
        model_name,
        percent,
        charging: state == 1,
        full: state == 2,
        wired,
    })
}

trait FlydigiIo {
    fn write_output(&mut self, buf: &[u8], timeout_ms: u32) -> bool;
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize>;
}

struct HidFlydigiIo {
    session: HidSession,
}

impl FlydigiIo for HidFlydigiIo {
    fn write_output(&mut self, buf: &[u8], timeout_ms: u32) -> bool {
        self.session.write_report(buf, timeout_ms) || self.session.set_output_report(buf)
    }

    fn read_input(&mut self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        self.session.read_report(buf, timeout_ms)
    }
}

fn probe_flydigi_device_with_io<I: FlydigiIo>(
    device: &HidDevice,
    io: &mut I,
    cancel: &AtomicBool,
    budget: &Budget,
) -> Option<WirelessReading> {
    let out_len = usize::from(device.output_len).max(32);
    let mut buf = vec![0u8; usize::from(device.input_len).max(64)];
    let candidate_ids: &[u8] = match device.pid {
        0x2501 => &[0x03],
        0x2401 => &[0x00, 0x03],
        _ => &[0x00],
    };

    for &rep_id in candidate_ids {
        if budget.expired(cancel) {
            break;
        }
        let arch_req = build_flydigi_request(rep_id, 0x07, 0x00, out_len);
        if !io.write_output(&arch_req, remaining_budget_ms(budget, 120).max(50)) {
            continue;
        }
        let mut new_arch = None;
        for _ in 0..4 {
            if budget.expired(cancel) {
                return None;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 80).max(50)) else {
                break;
            };
            if let Some(arch) = parse_flydigi_arch_reply(&buf[..n]) {
                new_arch = Some(arch);
                break;
            }
        }
        let Some(new_arch) = new_arch else {
            continue;
        };

        let info_req = build_flydigi_request(rep_id, 0x01, 0x02, out_len);
        if !io.write_output(&info_req, remaining_budget_ms(budget, 120).max(50)) {
            continue;
        }
        for _ in 0..5 {
            if budget.expired(cancel) {
                return None;
            }
            let Some(n) = io.read_input(&mut buf, remaining_budget_ms(budget, 100).max(50)) else {
                break;
            };
            if let Some(info) = parse_flydigi_info_reply(&buf[..n], new_arch) {
                return Some(reading_with_meta(
                    device.id("gamepad"),
                    info.model_name.to_owned(),
                    percent_01(i32::from(info.percent)),
                    true,
                    info.charging || info.full,
                    BatterySource::GamepadHid,
                    WirelessDeviceKind::Gamepad,
                    None,
                ));
            }
        }
    }
    None
}

pub(crate) fn probe_flydigi(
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
        .any(|d| !policy.is_vid_disabled(d.vid, &d.product) && is_flydigi_hid_collection(d));
    if !has_any {
        return Vec::new();
    }

    let mut result = Vec::new();
    for device in devices {
        if budget.expired(cancel) {
            break;
        }
        if !is_flydigi_hid_collection(device)
            || policy.is_vid_disabled(device.vid, &device.product)
            || seen.contains(&device.id("hid"))
        {
            continue;
        }
        let Some(session) = HidSession::open(&device.path, false) else {
            continue;
        };
        let mut io = HidFlydigiIo { session };
        if let Some(reading) = probe_flydigi_device_with_io(device, &mut io, cancel, budget) {
            seen.insert(device.id("hid"));
            result.push(reading);
        }
    }
    result
}

pub fn format_diagnostics(device: &HidDevice, probe: &mut dyn FnMut(&str, Result<&str, &str>)) {
    if device.vid != FLYDIGI_VID
        && !(device.vid == FLYDIGI_XINPUT_VID
            && device.pid == FLYDIGI_XINPUT_PID
            && device.usage_page == 0xFFA0)
    {
        return;
    }
    let res = if is_flydigi_hid_collection(device) {
        Ok("v2_hid_5aa5")
    } else if device.vid == FLYDIGI_VID && !FLYDIGI_PIDS.contains(&device.pid) {
        Err("pid")
    } else {
        Err("usage_page_or_length")
    };
    probe("Flydigi", res);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flydigi_spec_53_hid_vectors_apex5_apex6_shifted_xinput_and_edges() {
        // Arch reply (new_arch=true, leading report ID 0x04 stripped)
        assert_eq!(
            parse_flydigi_arch_reply(&[0x04, 0x5A, 0xA5, 0x07, 0x01, 0x00]),
            Some(true)
        );
        assert_eq!(
            parse_flydigi_arch_reply(&[0x5A, 0xA5, 0x07, 0x00, 0x00]),
            Some(false)
        );

        // Spec vector 1: Apex 5 (model 135=0x87, wireless=1, state=1 chg, step=4 -> 80%)
        let apex5 = [
            0x04, 0x5A, 0xA5, 0x01, 0x00, 0x00, 0x87, 0x01, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00,
            0x00, 0x00, 0x01, 0x02,
        ];
        assert_eq!(
            parse_flydigi_info_reply(&apex5, true),
            Some(FlydigiBatteryInfo {
                model_name: "Flydigi Apex 5",
                percent: 80,
                charging: true,
                full: false,
                wired: false,
            })
        );

        // Spec vector 2: Apex 6 Pro (model 150=0x96, wireless=1, state=0, step=7 -> 70%)
        let apex6 = [
            0x5A, 0xA5, 0x01, 0x00, 0x00, 0x96, 0x01, 0x00, 0x00, 0x00, 0x00, 0x07,
        ];
        assert_eq!(
            parse_flydigi_info_reply(&apex6, true),
            Some(FlydigiBatteryInfo {
                model_name: "Flydigi Apex 6 Pro",
                percent: 70,
                charging: false,
                full: false,
                wired: false,
            })
        );

        // Full state (state=2 -> 100%, full=true)
        let apex6_full = [
            0x5A, 0xA5, 0x01, 0x00, 0x00, 0x96, 0x00, 0x00, 0x00, 0x00, 0x00, 0x20,
        ];
        assert_eq!(
            parse_flydigi_info_reply(&apex6_full, true),
            Some(FlydigiBatteryInfo {
                model_name: "Flydigi Apex 6 Pro",
                percent: 100,
                charging: false,
                full: true,
                wired: true,
            })
        );

        // XInput-mode shifted reply (r[4]=84 Apex 4, r[5]=0 -> o=4; legacy link=2 -> wireless)
        let mut xinput_shift = [0u8; 12];
        xinput_shift[0..3].copy_from_slice(&[0x5A, 0xA5, 0x01]);
        xinput_shift[4] = 84;
        xinput_shift[5] = 2; // wait: o=4 only triggers when r[5]==0! Test link=0 (new_arch wired)
        xinput_shift[5] = 0;
        xinput_shift[10] = 0x03; // 3 * 20 = 60%
        assert_eq!(
            parse_flydigi_info_reply(&xinput_shift, true),
            Some(FlydigiBatteryInfo {
                model_name: "Flydigi Apex 4",
                percent: 60,
                charging: false,
                full: false,
                wired: true,
            })
        );

        // Invalid model / step > max / state > 2 / short / wrong echo -> None
        let bad_step = [0x5A, 0xA5, 0x01, 0x00, 0x00, 0x87, 0x01, 0, 0, 0, 0, 0x06];
        assert_eq!(parse_flydigi_info_reply(&bad_step, true), None);
        let bad_state = [0x5A, 0xA5, 0x01, 0x00, 0x00, 0x87, 0x01, 0, 0, 0, 0, 0x31];
        assert_eq!(parse_flydigi_info_reply(&bad_state, true), None);
        assert_eq!(parse_flydigi_info_reply(&apex6[..11], true), None);
    }
}
