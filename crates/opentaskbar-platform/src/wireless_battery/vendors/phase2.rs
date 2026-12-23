//! Phase 2 wireless keyboard and controller protocol registry and shared helpers.
//!
//! Each vendor family lives in its own module under `vendors/phase2/` so shared files
//! (`vendors.rs`, `probes.rs`, `diagnostics.rs`) stay minimal and conflict-free.

#![allow(clippy::cast_lossless)]

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use crate::wireless_battery::vendors::*;

pub mod akko_rongyuan;
pub mod alienware;
pub mod aula;
pub mod beitong;
pub mod bigbigwon;
pub mod cherry;
pub mod cooler_master;
pub mod dareu;
pub mod dark_project;
pub mod eightbitdo;
pub mod endorfy;
pub mod evision;
pub mod flydigi;
pub mod gamesir;
pub mod ichip;
pub mod ikbc;
pub mod keychron;
pub mod leadjoy;
pub mod lofree;
pub mod machenike;
pub mod mchose;
pub mod msi;
pub mod nvidia_shield;
pub mod pmokey;
pub mod push_mice;
pub mod rapoo;
pub mod royal_kludge;
pub mod semico;
pub mod sinowealth;
pub mod sonix;
pub mod status_mice;
pub mod steam;
pub mod vgn_atk;
pub mod weikav;

// ---------------------------------------------------------------------------
// Shared Phase 2 utilities
// ---------------------------------------------------------------------------

pub(crate) fn path_interface_number(path: &str) -> Option<u8> {
    let lower = path.to_ascii_lowercase();
    let idx = lower.find("&mi_")?;
    let hex = lower.get(idx + 4..idx + 6)?;
    u8::from_str_radix(hex, 16).ok()
}

#[allow(dead_code)]
pub(crate) fn path_matches_interface(path: &str, expected_mi: u8) -> bool {
    match path_interface_number(path) {
        Some(mi) => mi == expected_mi,
        None => true,
    }
}

#[allow(dead_code)]
pub(crate) fn path_has_xinput_ig(path: &str) -> bool {
    path.to_ascii_lowercase().contains("&ig_")
}

/// Groups sibling HID collections belonging to the same physical USB device by normalizing
/// the Windows HID device path (stripping interface `&mi_xx` / collection `&colxx` suffixes).
#[allow(dead_code)]
pub(crate) fn usb_device_group_key(device: &HidDevice) -> String {
    if !device.container.is_empty() {
        return format!(
            "{:04X}:{:04X}:{}",
            device.vid,
            device.pid,
            device.container.to_ascii_lowercase()
        );
    }
    let lower = device.path.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('#').collect();
    if parts.len() >= 3 {
        let inst = parts[2];
        let trimmed = inst.rfind('&').map_or(inst, |idx| &inst[..idx]);
        return format!("{:04X}:{:04X}:{trimmed}", device.vid, device.pid);
    }
    format!("{:04X}:{:04X}:{lower}", device.vid, device.pid)
}

pub(crate) fn sum8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
}

#[allow(dead_code)]
pub(crate) fn crc16_modbus(bytes: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in bytes {
        crc ^= u16::from(b);
        for _ in 0..8 {
            if (crc & 0x0001) != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

pub(crate) fn remaining_budget_ms(budget: &Budget, cap_ms: u32) -> u32 {
    let rem = budget
        .deadline
        .saturating_duration_since(Instant::now())
        .as_millis()
        .min(u128::from(u32::MAX)) as u32;
    rem.min(cap_ms)
}

#[allow(dead_code)]
pub(crate) fn drain_session_input(session: &HidSession, buf_len: usize, max_frames: usize) {
    if buf_len == 0 {
        return;
    }
    let mut scratch = vec![0u8; buf_len];
    for _ in 0..max_frames {
        if session.read_report(&mut scratch, 50).is_none() {
            break;
        }
    }
}

#[allow(dead_code)]
pub(crate) fn reading_unknown_charging(
    id: String,
    name: String,
    source: BatterySource,
    kind: WirelessDeviceKind,
) -> WirelessReading {
    let mut r = reading_with_meta(id, name, 0.0, true, true, source, kind, None);
    r.level_01 = -1.0;
    r
}

#[allow(dead_code)]
pub(crate) fn user_idle_ms() -> Option<u32> {
    #[repr(C)]
    struct LastInputInfo {
        cb_size: u32,
        dw_time: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        #[allow(clashing_extern_declarations)]
        fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        #[allow(clashing_extern_declarations)]
        fn GetTickCount() -> u32;
    }
    let mut info = LastInputInfo {
        cb_size: std::mem::size_of::<LastInputInfo>() as u32,
        dw_time: 0,
    };
    // SAFETY: `info` is stack-allocated with exact `cb_size` required by Win32 `GetLastInputInfo`.
    if unsafe { GetLastInputInfo(&raw mut info) } == 0 {
        return None;
    }
    // SAFETY: `GetTickCount` has no preconditions.
    let now = unsafe { GetTickCount() };
    Some(now.wrapping_sub(info.dw_time))
}

#[allow(dead_code)]
pub(crate) fn is_user_idle_for_wake_guard() -> bool {
    user_idle_ms().is_some_and(|ms| ms >= 30_000)
}

#[allow(dead_code)]
pub(crate) fn sleep_capped(ms: u32, budget: &Budget, cancel: &AtomicBool) -> bool {
    let wait = remaining_budget_ms(budget, ms);
    if wait == 0 || cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    std::thread::sleep(Duration::from_millis(u64::from(wait)));
    !budget.expired(cancel)
}

// ---------------------------------------------------------------------------
// Dispatch entry points called from probes.rs and diagnostics.rs
// ---------------------------------------------------------------------------

/// Returns `true` when `device` belongs to a Phase 2 family that must not be probed by the
/// generic CompX / Nordic mouse probe loop.
pub fn is_phase2_reserved_collection(device: &HidDevice) -> bool {
    keychron::is_keychron_reserved_device(device)
        || sonix::is_sonix_reserved_device(device)
        || aula::is_aula_reserved_device(device)
        || mchose::is_mchose_kb_reserved_device(device)
        || vgn_atk::is_vgn_atk_reserved_device(device)
        || akko_rongyuan::is_akko_rongyuan_reserved_device(device)
        || pmokey::is_pmokey_reserved_device(device)
        || weikav::is_weikav_reserved_device(device)
        || royal_kludge::is_rk_reserved_device(device)
        || evision::is_evision_reserved_device(device)
        || sinowealth::is_sinowealth_002f_collection(device)
        || semico::is_semico_reserved_device(device)
        || cherry::is_cherry_reserved_device(device)
        || dark_project::is_dark_project_reserved_device(device)
        || ichip::is_ichip_collection(device)
        || ikbc::is_ikbc_collection(device)
        || lofree::is_lofree_reserved_device(device)
        || dareu::is_dareu_kb_reserved_device(device)
        || rapoo::is_rapoo_kb_reserved_device(device)
        || machenike::is_machenike_reserved_device(device)
        || endorfy::is_endorfy_reserved_device(device)
        || alienware::is_alienware_reserved_device(device)
        || msi::is_msi_reserved_device(device)
        || cooler_master::is_cooler_master_reserved_device(device)
        || status_mice::is_status_mouse_collection(device)
        || push_mice::is_push_mouse_collection(device)
}

/// Probes Phase 2 controller families (called from `probe_gamepad_hid`).
/// Respects `policy.listen_only` (only strictly passive controller protocols run when
/// `listen_only` is enabled), `policy.is_vid_disabled`, `seen`, and `budget`.
pub(crate) fn probe_phase2_controllers(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut result = Vec::new();
    result.extend(eightbitdo::probe_eightbitdo(
        devices, cancel, policy, budget, seen,
    ));
    result.extend(gamesir::probe_gamesir(
        devices, cancel, policy, budget, seen,
    ));
    result.extend(flydigi::probe_flydigi(
        devices, cancel, policy, budget, seen,
    ));
    result.extend(beitong::probe_beitong(
        devices, cancel, policy, budget, seen,
    ));
    result.extend(bigbigwon::probe_bigbigwon(
        devices, cancel, policy, budget, seen,
    ));
    result.extend(leadjoy::probe_leadjoy(
        devices, cancel, policy, budget, seen,
    ));
    result.extend(nvidia_shield::probe_nvidia_shield(
        devices, cancel, policy, budget, seen,
    ));
    result.extend(steam::probe_steam_2026(
        devices, cancel, policy, budget, seen,
    ));
    result
}

/// Probes Phase 2 keyboard and multi-device families (called from `probe_keyboard_24g`).
/// Each family checks descriptor presence first so absent families perform zero HID I/O.
pub(crate) fn probe_phase2_keyboards(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    budget: &Budget,
    seen: &mut HashSet<String>,
) -> Vec<WirelessReading> {
    let mut result = Vec::new();
    result.extend(keychron::probe_keychron(devices, cancel, budget, seen));
    result.extend(sonix::probe_sonix(devices, cancel, budget, seen));
    result.extend(aula::probe_aula(devices, cancel, budget, seen));
    result.extend(mchose::probe_mchose_keyboards(
        devices, cancel, budget, seen,
    ));
    result.extend(vgn_atk::probe_vgn_atk(devices, cancel, budget, seen));
    result.extend(akko_rongyuan::probe_akko_rongyuan(
        devices, cancel, budget, seen,
    ));
    result.extend(pmokey::probe_pmokey(devices, cancel, budget, seen));
    result.extend(weikav::probe_weikav(devices, cancel, budget, seen));
    result.extend(royal_kludge::probe_royal_kludge(
        devices, cancel, budget, seen,
    ));
    result.extend(evision::probe_evision(devices, cancel, budget, seen));
    result.extend(sinowealth::probe_sinowealth(devices, cancel, budget, seen));
    result.extend(semico::probe_semico(devices, cancel, budget, seen));
    result.extend(cherry::probe_cherry(devices, cancel, budget, seen));
    result.extend(dark_project::probe_dark_project(
        devices, cancel, budget, seen,
    ));
    result.extend(ichip::probe_ichip(devices, cancel, budget, seen));
    result.extend(ikbc::probe_ikbc(devices, cancel, budget, seen));
    result.extend(lofree::probe_lofree(devices, cancel, budget, seen));
    result.extend(dareu::probe_dareu_keyboards(devices, cancel, budget, seen));
    result.extend(rapoo::probe_rapoo_keyboards(devices, cancel, budget, seen));
    result.extend(machenike::probe_machenike(devices, cancel, budget, seen));
    result.extend(endorfy::probe_endorfy(devices, cancel, budget, seen));
    result.extend(alienware::probe_alienware(devices, cancel, budget, seen));
    result.extend(msi::probe_msi(devices, cancel, budget, seen));
    result.extend(cooler_master::probe_cooler_master(
        devices, cancel, budget, seen,
    ));
    result.extend(status_mice::probe_status_mice(
        devices, cancel, budget, seen,
    ));
    result.extend(push_mice::probe_push_mice(devices, cancel, budget, seen));
    result
}

/// Appends Phase 2 descriptor-filter diagnostic entries for `--dump-wireless-hid`, sharing
/// the exact VID/PID, usage page, usage, interface, and length gates used at runtime.
pub fn append_phase2_diagnostics(
    device: &HidDevice,
    probe: &mut dyn FnMut(&str, Result<&str, &str>),
) {
    keychron::format_diagnostics(device, probe);
    eightbitdo::format_diagnostics(device, probe);
    gamesir::format_diagnostics(device, probe);
    flydigi::format_diagnostics(device, probe);
    beitong::format_diagnostics(device, probe);
    bigbigwon::format_diagnostics(device, probe);
    leadjoy::format_diagnostics(device, probe);
    nvidia_shield::format_diagnostics(device, probe);
    steam::format_diagnostics(device, probe);
    sonix::format_diagnostics(device, probe);
    aula::format_diagnostics(device, probe);
    mchose::format_diagnostics(device, probe);
    vgn_atk::format_diagnostics(device, probe);
    akko_rongyuan::format_diagnostics(device, probe);
    pmokey::format_diagnostics(device, probe);
    weikav::format_diagnostics(device, probe);
    royal_kludge::format_diagnostics(device, probe);
    evision::format_diagnostics(device, probe);
    sinowealth::format_diagnostics(device, probe);
    semico::format_diagnostics(device, probe);
    cherry::format_diagnostics(device, probe);
    dark_project::format_diagnostics(device, probe);
    ichip::format_diagnostics(device, probe);
    ikbc::format_diagnostics(device, probe);
    lofree::format_diagnostics(device, probe);
    dareu::format_diagnostics(device, probe);
    rapoo::format_diagnostics(device, probe);
    machenike::format_diagnostics(device, probe);
    endorfy::format_diagnostics(device, probe);
    alienware::format_diagnostics(device, probe);
    msi::format_diagnostics(device, probe);
    cooler_master::format_diagnostics(device, probe);
    status_mice::format_diagnostics(device, probe);
    push_mice::format_diagnostics(device, probe);
}
