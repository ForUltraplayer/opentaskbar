#![allow(clippy::undocumented_unsafe_blocks)]
//! ATK & VGN wireless headset battery readers (`VID 0x373B` & `0x372E`).
//!
//! Covers 9 explicitly listed PIDs across 4 protocols:
//! - ATK N9 Pro (`373B:11CB` rx, `11CA` cable) & N9 Ultra Gen 1 (`373B:1204` rx, `1203` cable):
//!   USB CDC serial (`9600 8N1`, exclusive open, `02 00 04` link + `02 00 03` battery).
//! - ATK N9 V2 Ultimate (`373B:1262`), Pro (`373B:12D4`), Ultra (`373B:12D6`):
//!   interface 0 `0xFF90:0x0001` ONLY (never `0xFF82`), 64 B `55 65 01`.
//! - ATK Mercury I / M1 (`373B:107C`): interface 0 `0xFF22:0x0001`, 64 B Feature `0xAA`
//!   with strict firmware `0007` and pointer `0x0100FE5C` guards.
//! - VGN OMNISOUND (`372E:10BB`): Consumer Control `0x000C:0x0001`, `HidD_SetOutputReport`
//!   `55 65 01` + interrupt input read.
//!
//! All `VID 0x10D6` dongles (`10D6:0016`, `10D6:B011`, `10D6:4801`, etc.) are strictly
//! deferred due to Actions ADFU bootloader activation risk and are never opened.

use crate::wireless_battery::vendors::*;

pub const ATK_AUDIO_VID: u16 = 0x373B;
pub const VGN_AUDIO_VID: u16 = 0x372E;
pub const ACTIONS_DEFERRED_VID: u16 = 0x10D6;

const ATK_N9_PRO_CABLE_PID: u16 = 0x11CA;
const ATK_N9_PRO_RX_PID: u16 = 0x11CB;
const ATK_N9_ULTRA_CABLE_PID: u16 = 0x1203;
const ATK_N9_ULTRA_RX_PID: u16 = 0x1204;
const ATK_N9_V2_ULTIMATE_PID: u16 = 0x1262;
const ATK_N9_V2_PRO_PID: u16 = 0x12D4;
const ATK_N9_V2_ULTRA_PID: u16 = 0x12D6;
const ATK_MERCURY_PID: u16 = 0x107C;
const VGN_OMNISOUND_PID: u16 = 0x10BB;

const ATK_REPORT_LEN: usize = 64;
const MERCURY_FW_EXPECTED: [u8; 6] = [0xAA, 0x01, 0x00, 0x00, 0x00, 0x07];
const MERCURY_PTR_EXPECTED: u32 = 0x0100_FE5C;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtkAudioProtocol {
    N9SerialCable,
    N9SerialDongle,
    N9V2Hid55,
    MercuryFeatureAa,
    VgnOmnisoundSetOutput,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtkAudioProfile {
    pub vid: u16,
    pub pid: u16,
    pub logical_pid: u16,
    pub protocol: AtkAudioProtocol,
    pub default_name: &'static str,
}

const ATK_AUDIO_PROFILES: &[AtkAudioProfile] = &[
    AtkAudioProfile {
        vid: ATK_AUDIO_VID,
        pid: ATK_N9_PRO_CABLE_PID,
        logical_pid: ATK_N9_PRO_RX_PID,
        protocol: AtkAudioProtocol::N9SerialCable,
        default_name: "ATK N9 Pro",
    },
    AtkAudioProfile {
        vid: ATK_AUDIO_VID,
        pid: ATK_N9_PRO_RX_PID,
        logical_pid: ATK_N9_PRO_RX_PID,
        protocol: AtkAudioProtocol::N9SerialDongle,
        default_name: "ATK N9 Pro",
    },
    AtkAudioProfile {
        vid: ATK_AUDIO_VID,
        pid: ATK_N9_ULTRA_CABLE_PID,
        logical_pid: ATK_N9_ULTRA_RX_PID,
        protocol: AtkAudioProtocol::N9SerialCable,
        default_name: "ATK N9 Ultra",
    },
    AtkAudioProfile {
        vid: ATK_AUDIO_VID,
        pid: ATK_N9_ULTRA_RX_PID,
        logical_pid: ATK_N9_ULTRA_RX_PID,
        protocol: AtkAudioProtocol::N9SerialDongle,
        default_name: "ATK N9 Ultra",
    },
    AtkAudioProfile {
        vid: ATK_AUDIO_VID,
        pid: ATK_N9_V2_ULTIMATE_PID,
        logical_pid: ATK_N9_V2_ULTIMATE_PID,
        protocol: AtkAudioProtocol::N9V2Hid55,
        default_name: "ATK N9 V2 Ultimate",
    },
    AtkAudioProfile {
        vid: ATK_AUDIO_VID,
        pid: ATK_N9_V2_PRO_PID,
        logical_pid: ATK_N9_V2_PRO_PID,
        protocol: AtkAudioProtocol::N9V2Hid55,
        default_name: "ATK N9 V2 Pro",
    },
    AtkAudioProfile {
        vid: ATK_AUDIO_VID,
        pid: ATK_N9_V2_ULTRA_PID,
        logical_pid: ATK_N9_V2_ULTRA_PID,
        protocol: AtkAudioProtocol::N9V2Hid55,
        default_name: "ATK N9 V2 Ultra",
    },
    AtkAudioProfile {
        vid: ATK_AUDIO_VID,
        pid: ATK_MERCURY_PID,
        logical_pid: ATK_MERCURY_PID,
        protocol: AtkAudioProtocol::MercuryFeatureAa,
        default_name: "ATK Mercury I",
    },
    AtkAudioProfile {
        vid: VGN_AUDIO_VID,
        pid: VGN_OMNISOUND_PID,
        logical_pid: VGN_OMNISOUND_PID,
        protocol: AtkAudioProtocol::VgnOmnisoundSetOutput,
        default_name: "VGN OMNISOUND",
    },
];

pub fn atk_audio_profile(vid: u16, pid: u16) -> Option<AtkAudioProfile> {
    if vid == ACTIONS_DEFERRED_VID {
        return None;
    }
    ATK_AUDIO_PROFILES
        .iter()
        .copied()
        .find(|p| p.vid == vid && p.pid == pid)
}

/// Exact collection gate shared between runtime probing and `--dump-wireless-hid`.
pub fn atk_audio_collection_match(d: &HidDevice) -> Result<&'static str, &'static str> {
    if d.vid == ACTIONS_DEFERRED_VID && matches!(d.pid, 0x0016 | 0xB011) {
        return Err("deferred_pid");
    }
    let Some(profile) = atk_audio_profile(d.vid, d.pid) else {
        return Err("pid");
    };
    let mi = hid_interface_number(&d.path);
    match profile.protocol {
        AtkAudioProtocol::N9SerialCable | AtkAudioProtocol::N9SerialDongle => {
            Err("cdc_serial_transport")
        }
        AtkAudioProtocol::N9V2Hid55 => {
            if mi.is_some_and(|n| n != 0) {
                return Err("interface");
            }
            if d.usage_page != 0xFF90 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if usize::from(d.input_len) != ATK_REPORT_LEN
                || usize::from(d.output_len) != ATK_REPORT_LEN
            {
                return Err("report_length");
            }
            Ok("atk_n9v2_ff90")
        }
        AtkAudioProtocol::MercuryFeatureAa => {
            if mi.is_some_and(|n| n != 0) {
                return Err("interface");
            }
            if d.usage_page != 0xFF22 || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if usize::from(d.feature_len) != ATK_REPORT_LEN {
                return Err("report_length");
            }
            Ok("atk_mercury_aa")
        }
        AtkAudioProtocol::VgnOmnisoundSetOutput => {
            if d.usage_page != 0x000C || d.usage != 0x0001 {
                return Err("usage_page_or_usage");
            }
            if d.output_len < 63 || d.input_len < 3 {
                return Err("report_length");
            }
            Ok("vgn_omnisound_cc")
        }
    }
}

// ---------------------------------------------------------------------------
// 1. ATK N9 Pro / Ultra Gen 1 (Serial 64-byte chunks)
// ---------------------------------------------------------------------------

pub fn build_atk_serial_request(sub: u8) -> [u8; ATK_REPORT_LEN] {
    let mut frame = [0u8; ATK_REPORT_LEN];
    frame[0] = 0x02;
    frame[1] = 0x00;
    frame[2] = sub;
    frame
}

/// Scans complete 64-byte chunks for Link Status (`[1..3] == [0x00, 0x04]`).
pub fn parse_atk_serial_link_stream(buf: &[u8]) -> Option<bool> {
    for chunk in buf.as_chunks::<ATK_REPORT_LEN>().0 {
        if chunk[1] == 0x00 && chunk[2] == 0x04 {
            return Some(chunk[4] == 0x01);
        }
    }
    None
}

/// Scans complete 64-byte chunks for Battery (`[1..3] == [0x00, 0x03]`).
pub fn parse_atk_serial_battery_stream(buf: &[u8]) -> Option<(u8, bool)> {
    for chunk in buf.as_chunks::<ATK_REPORT_LEN>().0 {
        if chunk[1] == 0x00 && chunk[2] == 0x03 {
            let b = chunk[4];
            let level = b & 0x7F;
            if level <= 100 {
                return Some((level, (b & 0x80) != 0));
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 2. ATK N9 V2 (`55 65 01` on `0xFF90:0x0001`)
// ---------------------------------------------------------------------------

pub fn build_atk_n9v2_request() -> [u8; ATK_REPORT_LEN] {
    let mut frame = [0u8; ATK_REPORT_LEN];
    frame[0] = 0x55;
    frame[1] = 0x65;
    frame[2] = 0x01;
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtkN9V2Reply {
    Battery { level: u8, charging: bool },
    Offline,
    Ignore,
}

pub fn parse_atk_n9v2_reply(raw: &[u8]) -> AtkN9V2Reply {
    if raw.len() < 2 || raw[0] != 0x55 {
        return AtkN9V2Reply::Ignore;
    }
    if raw[1] == 0x0A {
        return AtkN9V2Reply::Offline;
    }
    if raw.len() < 4 || raw[1] != 0x65 {
        return AtkN9V2Reply::Ignore;
    }
    let level = raw[2];
    match raw[3] {
        0x1A => AtkN9V2Reply::Offline,
        0x04 if level <= 100 => AtkN9V2Reply::Battery {
            level: if level == 0 { 100 } else { level },
            charging: true,
        },
        0x02 if (1..=100).contains(&level) => AtkN9V2Reply::Battery {
            level,
            charging: false,
        },
        0x03 if (1..=100).contains(&level) => AtkN9V2Reply::Battery {
            level,
            charging: true,
        },
        _ => AtkN9V2Reply::Ignore,
    }
}

// ---------------------------------------------------------------------------
// 3. ATK Mercury I / M1 (`0xAA` Feature Memory Mailbox)
// ---------------------------------------------------------------------------

pub fn build_atk_mercury_version_request() -> [u8; ATK_REPORT_LEN] {
    let mut frame = [0u8; ATK_REPORT_LEN];
    frame[0] = 0xAA;
    frame[1] = 0x01;
    frame
}

pub fn build_atk_mercury_read_u32_request(addr_be: u32) -> [u8; ATK_REPORT_LEN] {
    let mut frame = [0u8; ATK_REPORT_LEN];
    frame[..5].copy_from_slice(&[0xAA, 0x03, 0x00, 0x01, 0x04]);
    frame[5..9].copy_from_slice(&addr_be.to_be_bytes());
    frame
}

pub fn validate_atk_mercury_version(raw: &[u8]) -> bool {
    raw.len() == ATK_REPORT_LEN && raw[..6] == MERCURY_FW_EXPECTED
}

pub fn parse_atk_mercury_u32_reply(raw: &[u8]) -> Option<u32> {
    if raw.len() != ATK_REPORT_LEN || raw[..3] != [0xAA, 0x03, 0x04] {
        return None;
    }
    Some(u32::from_le_bytes([raw[3], raw[4], raw[5], raw[6]]))
}

pub fn validate_atk_mercury_pointer(raw: &[u8]) -> bool {
    parse_atk_mercury_u32_reply(raw) == Some(MERCURY_PTR_EXPECTED)
}

pub fn parse_atk_mercury_battery(raw: &[u8]) -> Option<u8> {
    let val = parse_atk_mercury_u32_reply(raw)?;
    (val <= 100).then_some(val as u8)
}

// ---------------------------------------------------------------------------
// 4. VGN OMNISOUND (`372E:10BB`, Consumer Control SetOutputReport)
// ---------------------------------------------------------------------------

pub fn build_vgn_omnisound_request(out_len: usize) -> Vec<u8> {
    let mut frame = vec![0u8; out_len.max(63)];
    frame[0] = 0x55;
    frame[1] = 0x65;
    frame[2] = 0x01;
    frame
}

/// Parses a VGN OMNISOUND reply (`[0x55, 0x65, level, ...]` or stripped `[0x65, level, ...]`),
/// rejecting the echoed request `[0x55, 0x65, 0x01]`.
pub fn parse_vgn_omnisound_reply(raw: &[u8]) -> Option<u8> {
    if raw.len() >= 3 && raw[0] == 0x55 && raw[1] == 0x65 {
        if raw[2] == 0x01 || raw[2] > 100 {
            return None;
        }
        return Some(raw[2]);
    }
    if raw.len() >= 2 && raw[0] == 0x65 {
        if raw[1] == 0x01 || raw[1] > 100 {
            return None;
        }
        return Some(raw[1]);
    }
    None
}

// ---------------------------------------------------------------------------
// Live probing
// ---------------------------------------------------------------------------

fn sleep_cancellable(ms: u64, cancel: &AtomicBool, budget: &Budget) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if budget.expired(cancel) {
            return false;
        }
        let step = end
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(20) as u32;
        if step > 0 {
            unsafe { Sleep(step) };
        }
    }
    !budget.expired(cancel)
}

fn drain_input_reports(session: &HidSession, buf_len: usize) {
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..8 {
        if session.read_report(&mut scratch, 1).is_none() {
            break;
        }
    }
}

fn read_serial_until<T>(
    handle: &OwnedHandle,
    timeout_ms: u32,
    budget: &Budget,
    cancel: &AtomicBool,
    mut parse: impl FnMut(&[u8]) -> Option<T>,
) -> Option<T> {
    let deadline =
        Instant::now() + Duration::from_millis(u64::from(budget.remaining_ms().min(timeout_ms)));
    let mut acc = Vec::with_capacity(128);
    let mut chunk = [0u8; 64];
    while Instant::now() < deadline && !budget.expired(cancel) && acc.len() < 512 {
        let slice_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(120) as u32;
        if slice_ms < 20 {
            break;
        }
        if let Some(n) = overlapped_io(handle.raw(), false, slice_ms, &[], Some(&mut chunk))
            && n > 0
        {
            acc.extend_from_slice(&chunk[..n]);
            if let Some(val) = parse(&acc) {
                return Some(val);
            }
        }
    }
    None
}

fn probe_atk_n9_serial(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    emit: &dyn Fn(WirelessReading),
) {
    if budget.expired(cancel) || budget.remaining_ms() < 150 {
        return;
    }
    // Check USB/HID presence first (cables before dongles) — zero serial enumeration if absent.
    let present_serial_profiles: Vec<AtkAudioProfile> = [
        ATK_N9_PRO_CABLE_PID,
        ATK_N9_PRO_RX_PID,
        ATK_N9_ULTRA_CABLE_PID,
        ATK_N9_ULTRA_RX_PID,
    ]
    .into_iter()
    .filter(|&pid| {
        devices
            .iter()
            .any(|d| d.vid == ATK_AUDIO_VID && d.pid == pid)
    })
    .filter_map(|pid| atk_audio_profile(ATK_AUDIO_VID, pid))
    .collect();
    if present_serial_profiles.is_empty() {
        return;
    }

    let mut resolved_logical: HashSet<u16> = HashSet::new();
    for profile in present_serial_profiles {
        if budget.expired(cancel) || budget.remaining_ms() < 150 {
            break;
        }
        if resolved_logical.contains(&profile.logical_pid) {
            continue;
        }
        let ports = find_usb_com_ports(ATK_AUDIO_VID, profile.pid, None);
        for (instance_id, com_path) in ports {
            if budget.expired(cancel) || budget.remaining_ms() < 150 {
                break;
            }
            let Some(handle) = open_usb_com_port(&com_path, 9600) else {
                continue;
            };
            let link_req = build_atk_serial_request(0x04);
            let write_ms = budget.remaining_ms().min(120);
            if write_ms < 25
                || overlapped_io(handle.raw(), true, write_ms, &link_req, None)
                    .is_none_or(|n| n == 0)
            {
                continue;
            }
            let Some(connected) =
                read_serial_until(&handle, 350, budget, cancel, parse_atk_serial_link_stream)
            else {
                continue;
            };
            if !connected {
                resolved_logical.insert(profile.logical_pid);
                break;
            }
            let bat_req = build_atk_serial_request(0x03);
            let write_ms2 = budget.remaining_ms().min(120);
            if write_ms2 < 25
                || overlapped_io(handle.raw(), true, write_ms2, &bat_req, None)
                    .is_none_or(|n| n == 0)
            {
                continue;
            }
            if let Some((level, charging)) = read_serial_until(
                &handle,
                350,
                budget,
                cancel,
                parse_atk_serial_battery_stream,
            ) {
                resolved_logical.insert(profile.logical_pid);
                let id =
                    build_device_id("atk", ATK_AUDIO_VID, profile.logical_pid, "", &instance_id);
                emit(reading_with_meta(
                    id,
                    profile.default_name.to_owned(),
                    percent_01(i32::from(level)),
                    true,
                    charging,
                    BatterySource::StandardHid,
                    WirelessDeviceKind::Headphones,
                    None,
                ));
                break;
            }
        }
    }
}

fn probe_atk_n9v2(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> AtkN9V2Reply {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return AtkN9V2Reply::Ignore;
    }
    let Some(session) = HidSession::open(&d.path, false) else {
        return AtkN9V2Reply::Ignore;
    };
    drain_input_reports(&session, ATK_REPORT_LEN);
    let req = build_atk_n9v2_request();
    let mut resp = [0u8; ATK_REPORT_LEN];
    let wait_ms = budget.remaining_ms().min(450);
    if wait_ms < 40 {
        return AtkN9V2Reply::Ignore;
    }
    let Some(n) = session.transact_bounded(
        &req,
        &mut resp,
        wait_ms,
        32,
        |pkt| !matches!(parse_atk_n9v2_reply(pkt), AtkN9V2Reply::Ignore),
        cancel,
    ) else {
        return AtkN9V2Reply::Ignore;
    };
    parse_atk_n9v2_reply(&resp[..n])
}

fn mercury_exchange(
    session: &HidSession,
    req: &[u8; ATK_REPORT_LEN],
    budget: &Budget,
    cancel: &AtomicBool,
) -> Option<[u8; ATK_REPORT_LEN]> {
    if budget.expired(cancel) || budget.remaining_ms() < 310 {
        return None;
    }
    if !session.set_feature(req) {
        return None;
    }
    if !sleep_cancellable(300, cancel, budget) {
        return None;
    }
    let mut resp = [0u8; ATK_REPORT_LEN];
    resp[0] = 0xAA;
    session.get_feature(&mut resp).then_some(resp)
}

fn probe_atk_mercury(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 930 {
        return None;
    }
    let session = HidSession::open(&d.path, true)?;
    // Step 1: Firmware version check (must be 0007)
    let r1 = mercury_exchange(
        &session,
        &build_atk_mercury_version_request(),
        budget,
        cancel,
    )?;
    if !validate_atk_mercury_version(&r1) {
        return None;
    }
    // Step 2: Power-struct pointer verification (must be 0x0100FE5C)
    let r2 = mercury_exchange(
        &session,
        &build_atk_mercury_read_u32_request(0x0100_FE94),
        budget,
        cancel,
    )?;
    if !validate_atk_mercury_pointer(&r2) {
        return None;
    }
    // Step 3: Battery capacity read at 0x0100FE78
    let r3 = mercury_exchange(
        &session,
        &build_atk_mercury_read_u32_request(0x0100_FE78),
        budget,
        cancel,
    )?;
    parse_atk_mercury_battery(&r3)
}

fn probe_vgn_omnisound(d: &HidDevice, budget: &Budget, cancel: &AtomicBool) -> Option<u8> {
    if budget.expired(cancel) || budget.remaining_ms() < 60 {
        return None;
    }
    let session = HidSession::open(&d.path, false)?;
    let in_len = usize::from(d.input_len).max(64);
    drain_input_reports(&session, in_len);
    let req = build_vgn_omnisound_request(usize::from(d.output_len));
    // No interrupt-OUT pipe on Consumer Control collection: use HidD_SetOutputReport.
    if !session.set_output_report(&req) {
        return None;
    }
    let mut resp = vec![0u8; in_len];
    let wait_ms = budget.remaining_ms().min(450);
    if wait_ms < 40 {
        return None;
    }
    let n = read_until_valid(
        &mut resp,
        wait_ms,
        16,
        |buf, rem| session.read_report(buf, rem),
        |pkt| parse_vgn_omnisound_reply(pkt).is_some(),
        cancel,
    )?;
    parse_vgn_omnisound_reply(&resp[..n])
}

/// Probes connected ATK & VGN wireless headsets. Zero I/O when absent, when
/// `policy.listen_only` is set, or when `"atk"` / `"vgn"` is disabled. Never opens `10D6:*`.
pub fn probe_atk_audio_with_emit(
    devices: &[HidDevice],
    budget: &Budget,
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if policy.listen_only || budget.expired(cancel) {
        return;
    }
    let atk_disabled = policy.is_vid_disabled(ATK_AUDIO_VID, "ATK");
    let vgn_disabled =
        policy.has_disabled_token("vgn") || policy.is_vid_disabled(VGN_AUDIO_VID, "VGN");

    let mut seen: HashSet<String> = HashSet::new();
    for d in devices {
        if budget.expired(cancel) {
            break;
        }
        let Some(profile) = atk_audio_profile(d.vid, d.pid) else {
            continue;
        };
        if (profile.vid == ATK_AUDIO_VID && atk_disabled)
            || (profile.vid == VGN_AUDIO_VID && vgn_disabled)
        {
            continue;
        }
        if atk_audio_collection_match(d).is_err() {
            continue;
        }
        let id = d.id(if profile.vid == VGN_AUDIO_VID {
            "vgn"
        } else {
            "atk"
        });
        if seen.contains(&id) {
            continue;
        }
        let name = if d.product.trim().is_empty() {
            profile.default_name.to_owned()
        } else {
            d.product.trim().to_owned()
        };
        match profile.protocol {
            AtkAudioProtocol::N9V2Hid55 => match probe_atk_n9v2(d, budget, cancel) {
                AtkN9V2Reply::Battery { level, charging } => {
                    seen.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        charging,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
                AtkN9V2Reply::Offline => {
                    seen.insert(id);
                }
                AtkN9V2Reply::Ignore => {}
            },
            AtkAudioProtocol::MercuryFeatureAa => {
                if let Some(level) = probe_atk_mercury(d, budget, cancel) {
                    seen.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        false,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            AtkAudioProtocol::VgnOmnisoundSetOutput => {
                if let Some(level) = probe_vgn_omnisound(d, budget, cancel) {
                    seen.insert(id.clone());
                    emit(reading_with_meta(
                        id,
                        name,
                        percent_01(i32::from(level)),
                        true,
                        false,
                        BatterySource::StandardHid,
                        WirelessDeviceKind::Headphones,
                        None,
                    ));
                }
            }
            AtkAudioProtocol::N9SerialCable | AtkAudioProtocol::N9SerialDongle => {}
        }
    }

    if !atk_disabled {
        probe_atk_n9_serial(devices, budget, cancel, emit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn hid(
        vid: u16,
        pid: u16,
        page: u16,
        usage: u16,
        in_len: u16,
        out_len: u16,
        feat_len: u16,
        path: &str,
    ) -> HidDevice {
        HidDevice {
            path: path.to_owned(),
            vid,
            pid,
            usage_page: page,
            usage,
            input_len: in_len,
            output_len: out_len,
            feature_len: feat_len,
            product: String::new(),
            serial: String::new(),
            container: String::new(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn atk_vgn_collections_and_actions_10d6_exclusion() {
        // Actions 10D6 dongles must NEVER match or return a profile
        for pid in [0x0016u16, 0xB011, 0x4801, 0x4802] {
            assert_eq!(atk_audio_profile(ACTIONS_DEFERRED_VID, pid), None);
        }
        assert_eq!(
            atk_audio_collection_match(&hid(
                ACTIONS_DEFERRED_VID,
                0x0016,
                0xFF90,
                0x0001,
                64,
                64,
                0,
                "p"
            )),
            Err("deferred_pid")
        );
        assert_eq!(
            atk_audio_collection_match(&hid(
                ACTIONS_DEFERRED_VID,
                0xB011,
                0xFF90,
                0x0001,
                64,
                64,
                0,
                "p"
            )),
            Err("deferred_pid")
        );

        // ATK N9 V2: FF90:0001 only (NEVER sibling FF82:0001!)
        assert_eq!(
            atk_audio_collection_match(&hid(
                ATK_AUDIO_VID,
                ATK_N9_V2_ULTIMATE_PID,
                0xFF90,
                0x0001,
                64,
                64,
                0,
                r"\\?\HID#VID_373B&PID_1262&MI_00#1"
            )),
            Ok("atk_n9v2_ff90")
        );
        assert_eq!(
            atk_audio_collection_match(&hid(
                ATK_AUDIO_VID,
                ATK_N9_V2_ULTIMATE_PID,
                0xFF82,
                0x0001,
                64,
                64,
                0,
                r"\\?\HID#VID_373B&PID_1262&MI_00#1"
            )),
            Err("usage_page_or_usage")
        );

        // ATK Mercury I/M1: iface 0, FF22:0001, exact Feature 64
        assert_eq!(
            atk_audio_collection_match(&hid(
                ATK_AUDIO_VID,
                ATK_MERCURY_PID,
                0xFF22,
                0x0001,
                0,
                0,
                64,
                r"\\?\HID#VID_373B&PID_107C&MI_00#1"
            )),
            Ok("atk_mercury_aa")
        );

        // VGN OMNISOUND: Consumer Control 000C:0001, out >= 63, in >= 3
        assert_eq!(
            atk_audio_collection_match(&hid(
                VGN_AUDIO_VID,
                VGN_OMNISOUND_PID,
                0x000C,
                0x0001,
                64,
                64,
                0,
                "p"
            )),
            Ok("vgn_omnisound_cc")
        );
    }

    #[test]
    fn atk_and_vgn_protocol_vectors() {
        // Vector 1: ATK N9 Pro Serial (64% charging)
        let lreq = build_atk_serial_request(0x04);
        assert_eq!(&lreq[..3], &[0x02, 0x00, 0x04]);
        let mut lrep = [0u8; 64];
        lrep[..5].copy_from_slice(&[0x03, 0x00, 0x04, 0x00, 0x01]);
        assert_eq!(parse_atk_serial_link_stream(&lrep), Some(true));
        lrep[4] = 0x00;
        assert_eq!(parse_atk_serial_link_stream(&lrep), Some(false));

        let breq = build_atk_serial_request(0x03);
        assert_eq!(&breq[..3], &[0x02, 0x00, 0x03]);
        let mut brep = [0u8; 64];
        brep[..5].copy_from_slice(&[0x03, 0x00, 0x03, 0x00, 0xC0]);
        assert_eq!(parse_atk_serial_battery_stream(&brep), Some((64, true)));

        // Vector 2: ATK N9 V2 (100% discharging, 40% charging, 0x04 full, 0x1A offline, 0x00 echo)
        let n9_req = build_atk_n9v2_request();
        assert_eq!(&n9_req[..3], &[0x55, 0x65, 0x01]);
        assert_eq!(
            parse_atk_n9v2_reply(&[0x55, 0x65, 0x64, 0x02]),
            AtkN9V2Reply::Battery {
                level: 100,
                charging: false
            }
        );
        assert_eq!(
            parse_atk_n9v2_reply(&[0x55, 0x65, 0x28, 0x03]),
            AtkN9V2Reply::Battery {
                level: 40,
                charging: true
            }
        );
        assert_eq!(
            parse_atk_n9v2_reply(&[0x55, 0x65, 0x00, 0x04]),
            AtkN9V2Reply::Battery {
                level: 100,
                charging: true
            }
        );
        assert_eq!(
            parse_atk_n9v2_reply(&[0x55, 0x65, 0x00, 0x1A]),
            AtkN9V2Reply::Offline
        );
        assert_eq!(
            parse_atk_n9v2_reply(&[0x55, 0x65, 0x01, 0x00]),
            AtkN9V2Reply::Ignore
        );

        // Vector 3: ATK Mercury I / M1 (guarded 3-step sequence -> 72%)
        let m1 = build_atk_mercury_version_request();
        assert_eq!(&m1[..3], &[0xAA, 0x01, 0x00]);
        let mut mr1 = [0u8; 64];
        mr1[..6].copy_from_slice(&[0xAA, 0x01, 0x00, 0x00, 0x00, 0x07]);
        assert!(validate_atk_mercury_version(&mr1));
        mr1[5] = 0x08;
        assert!(!validate_atk_mercury_version(&mr1));

        let m2 = build_atk_mercury_read_u32_request(0x0100_FE94);
        assert_eq!(
            &m2[..9],
            &[0xAA, 0x03, 0x00, 0x01, 0x04, 0x01, 0x00, 0xFE, 0x94]
        );
        let mut mr2 = [0u8; 64];
        mr2[..7].copy_from_slice(&[0xAA, 0x03, 0x04, 0x5C, 0xFE, 0x00, 0x01]);
        assert!(validate_atk_mercury_pointer(&mr2));
        mr2[3] = 0x00;
        assert!(!validate_atk_mercury_pointer(&mr2));

        let m3 = build_atk_mercury_read_u32_request(0x0100_FE78);
        assert_eq!(
            &m3[..9],
            &[0xAA, 0x03, 0x00, 0x01, 0x04, 0x01, 0x00, 0xFE, 0x78]
        );
        let mut mr3 = [0u8; 64];
        mr3[..7].copy_from_slice(&[0xAA, 0x03, 0x04, 0x48, 0x00, 0x00, 0x00]);
        assert_eq!(parse_atk_mercury_battery(&mr3), Some(72));

        // Vector 4: VGN OMNISOUND (76%, reject echoed 55 65 01)
        let vreq = build_vgn_omnisound_request(64);
        assert_eq!(&vreq[..3], &[0x55, 0x65, 0x01]);
        assert_eq!(
            parse_vgn_omnisound_reply(&[0x55, 0x65, 0x4C, 0x00]),
            Some(76)
        );
        assert_eq!(parse_vgn_omnisound_reply(&[0x65, 0x4C, 0x00]), Some(76));
        assert_eq!(parse_vgn_omnisound_reply(&[0x55, 0x65, 0x01, 0x00]), None);
    }
}
