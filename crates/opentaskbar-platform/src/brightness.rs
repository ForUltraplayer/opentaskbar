//! Multi-monitor display brightness control for Windows.
//!
//! 100% Microsoft Store compliant:
//! - External monitors: dynamically loaded `dxva2.dll` Monitor Configuration API
//!   (`GetNumberOfPhysicalMonitorsFromHMONITOR`, `GetPhysicalMonitorsFromHMONITOR`,
//!   `GetMonitorBrightness`, `SetMonitorBrightness`, `DestroyPhysicalMonitors`).
//! - Friendly names & internal-panel detection: CCD `QueryDisplayConfig` /
//!   `DisplayConfigGetDeviceInfo`.
//! - Internal laptop / integrated panels: official COM WMI (`ROOT\WMI`
//!   `WmiMonitorBrightness` and `WmiMonitorBrightnessMethods`) over one cached
//!   per-thread `ComApartment::mta()` connection.
//! - Zero kernel drivers, zero `powershell.exe` / `wmic.exe` child processes, and
//!   zero `Win32_System_Ole` dependency bloat.
//!
//! [`BrightnessController`] moves all slow I2C/WMI I/O onto a lazily spawned
//! background worker thread (`"otb-brightness"`) with per-monitor write coalescing,
//! echo suppression, and display-change debouncing so UI/render threads stay lock-free.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, c_void};
use std::fmt;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use opentaskbar_core::log;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WbemLocator,
};
use windows::core::{BSTR, HRESULT, Interface, PCWSTR, w};
use windows_sys::Win32::Foundation::{FreeLibrary, GetLastError, HANDLE, HMODULE, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

use crate::com::ComApartment;
use crate::win32_helpers::wide;

/// Default per-monitor slider write coalesce/debounce window.
pub const DEFAULT_WRITE_DEBOUNCE: Duration = Duration::from_millis(35);

/// Extra spacing added to `write_debounce` to cap continuous-drag flush latency
/// (`35 ms + 15 ms = 50 ms` in production), ensuring live visual tracking during
/// slow drags while preserving burst coalescing.
const LIVE_TRACK_EXTRA: Duration = Duration::from_millis(15);

/// Automatic background refreshes preserve optimistic values for monitors written
/// within this window so slow DDC/CI firmware cannot snap a slider back mid-drag.
const ECHO_SUPPRESSION_WINDOW: Duration = Duration::from_millis(1500);

/// Coalescing window for `WM_DISPLAYCHANGE` bursts before re-enumerating displays.
const DISPLAY_CHANGE_DEBOUNCE: Duration = Duration::from_millis(400);

/// Minimum cooldown between non-forced automatic refreshes once initialized.
const REFRESH_COOLDOWN: Duration = Duration::from_secs(30);

/// Pause before retrying a transient DDC/CI `SetMonitorBrightness` I2C NACK.
const DDC_RETRY_DELAY: Duration = Duration::from_millis(20);

/// Upper bound for confirming the brightness worker exited during teardown.
/// The generation bump makes it leave at its next checkpoint; the deadline
/// only covers an in-flight DDC/CI call, after which it is detached.
const BRIGHTNESS_JOIN_TIMEOUT: Duration = Duration::from_millis(250);

/// Upper bound on physical monitors per `HMONITOR` (matches `hud_monitor.rs`).
const MAX_PHYSICAL_MONITORS: usize = 8;

/// `PHYSICAL_MONITOR_DESCRIPTION_SIZE` from `physicalmonitorenumerationapi.h`.
const PHYSICAL_MONITOR_DESCRIPTION_SIZE: usize = 128;

/// Standard Windows COM authentication/authorization constants (from `rpcdce.h`)
/// used with `CoSetProxyBlanket` so we do not pull in `Win32_System_Rpc`.
const RPC_C_AUTHN_WINNT: u32 = 10;
const RPC_C_AUTHZ_NONE: u32 = 0;

/// How a monitor's luminance is controlled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrightnessSource {
    /// Internal laptop / integrated panel via COM WMI (`root\wmi` `WmiMonitorBrightness`).
    InternalWmi,
    /// External display via Win32 Monitor Configuration API (`dxva2.dll` DDC/CI).
    ExternalDdcCi,
    /// Detected active monitor whose brightness cannot be controlled (e.g., DDC/CI disabled in OSD).
    Unsupported,
}

/// Snapshot of one active display's brightness state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorBrightness {
    /// Stable identifier used across refresh cycles and `set_brightness`:
    /// - Single-physical display: lowercased GDI name (`\\.\display1`)
    /// - Multiple physical monitors per HMONITOR: `\\.\display1#0`, `\\.\display1#1`
    /// - Unmatched WMI-only fallback: `wmi:<instance_name_lowercase>`
    pub id: String,
    /// Human-readable friendly name from CCD `QueryDisplayConfig` EDID, falling back to
    /// `PHYSICAL_MONITOR::szPhysicalMonitorDescription`, then `"Display N"`. Never empty.
    pub name: String,
    /// Raw GDI device name (`\\.\DISPLAY1`) for correlating with dock/island monitor targets.
    pub device_name: String,
    /// True if `MONITORINFOF_PRIMARY` is set.
    pub is_primary: bool,
    /// True for embedded laptop panels (eDP / LVDS / internal CCD output technology or WMI match).
    pub is_internal: bool,
    /// Normalized brightness percentage `0..=100` (`0` when `source == BrightnessSource::Unsupported`).
    pub level: u8,
    /// Raw hardware minimum (`0` for WMI; `dwMinimumBrightness` for DDC/CI).
    pub min_raw: u32,
    /// Raw hardware maximum (`100` for WMI; `dwMaximumBrightness` for DDC/CI).
    pub max_raw: u32,
    /// Backend protocol owning this monitor.
    pub source: BrightnessSource,
}

impl MonitorBrightness {
    /// Whether this monitor accepts brightness writes.
    #[must_use]
    pub const fn is_supported(&self) -> bool {
        !matches!(self.source, BrightnessSource::Unsupported)
    }
}

/// Typed failure returned by [`BrightnessBackend::set_brightness`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrightnessError {
    /// `dxva2.dll` or physical monitor enumeration is unavailable.
    DdcUnavailable,
    /// COM WMI (`ROOT\WMI`) brightness interface is unavailable.
    WmiUnavailable,
    /// Target monitor identifier was not found among active displays.
    MonitorNotFound,
    /// Hardware I/O write failed after bounded retry.
    IoFailed(String),
}

impl fmt::Display for BrightnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DdcUnavailable => f.write_str("DDC/CI monitor configuration API is unavailable"),
            Self::WmiUnavailable => f.write_str("WMI monitor brightness interface is unavailable"),
            Self::MonitorNotFound => f.write_str("target display was not found"),
            Self::IoFailed(msg) => write!(f, "display brightness write failed: {msg}"),
        }
    }
}

impl std::error::Error for BrightnessError {}

/// Testable hardware abstraction boundary (real Win32 implementation + mock for unit tests).
pub trait BrightnessBackend: Send + Sync {
    /// Enumerates all active displays with their current brightness and capabilities.
    fn enumerate_monitors(&self) -> Vec<MonitorBrightness>;

    /// Sets a monitor's brightness to `level` (clamped `0..=100`).
    fn set_brightness(&self, id: &str, level: u8) -> Result<(), BrightnessError>;
}

/// One-shot synchronous monitor enumeration (blocking I2C/WMI, call off the UI thread only).
pub fn enumerate_monitors() -> Vec<MonitorBrightness> {
    global_backend().enumerate_monitors()
}

/// One-shot synchronous brightness write (blocking I2C/WMI, call off the UI thread only).
pub fn set_brightness(id: &str, level: u8) -> Result<(), BrightnessError> {
    global_backend().set_brightness(id, level)
}

fn global_backend() -> &'static Win32BrightnessBackend {
    static BACKEND: OnceLock<Win32BrightnessBackend> = OnceLock::new();
    BACKEND.get_or_init(Win32BrightnessBackend::default)
}

// ---------------------------------------------------------------------------
// Pure helpers (hardware-free, unit-tested)
// ---------------------------------------------------------------------------

/// Converts raw DDC/CI `[min..=max]` to normalized `0..=100` percentage (rounded, clamped).
/// Returns `0` if `max <= min`.
#[must_use]
pub fn raw_to_percent(current: u32, min: u32, max: u32) -> u8 {
    if max <= min {
        return 0;
    }
    let clamped = current.clamp(min, max);
    let num = u64::from(clamped - min) * 100;
    let den = u64::from(max - min);
    ((num + den / 2) / den).min(100) as u8
}

/// Converts normalized `0..=100` percentage back to raw DDC/CI `[min..=max]` (rounded, clamped).
/// Returns `min` if `max <= min`.
#[must_use]
pub fn percent_to_raw(percent: u8, min: u32, max: u32) -> u32 {
    if max <= min {
        return min;
    }
    let clamped_pct = u64::from(percent.min(100));
    let span = u64::from(max - min);
    let offset = ((clamped_pct * span + 50) / 100).min(span) as u32;
    min + offset
}

/// Stable display sort: Primary monitor first, then internal panels, then natural GDI name order.
pub fn order_monitors(monitors: &mut [MonitorBrightness]) {
    monitors.sort_by(|a, b| {
        (!a.is_primary)
            .cmp(&(!b.is_primary))
            .then_with(|| (!a.is_internal).cmp(&(!b.is_internal)))
            .then_with(|| cmp_natural_ascii(&a.device_name, &b.device_name))
            .then_with(|| cmp_natural_ascii(&a.id, &b.id))
    });
}

/// Appends compact numeric suffixes (`(1)`, `(2)`, ...) when two or more monitors
/// share the same trimmed display name (case-insensitive), keeping identical panels
/// distinguishable in the brightness flyout.
pub fn disambiguate_monitor_names(monitors: &mut [MonitorBrightness]) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for mon in monitors.iter() {
        let key = mon.name.trim().to_ascii_lowercase();
        if !key.is_empty() {
            *counts.entry(key).or_insert(0) += 1;
        }
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    for mon in monitors.iter_mut() {
        let trimmed = mon.name.trim();
        let key = trimmed.to_ascii_lowercase();
        if counts.get(&key).copied().unwrap_or(0) >= 2 {
            let idx = seen.entry(key).or_insert(0);
            *idx += 1;
            mon.name = format!("{trimmed} ({idx})");
        }
    }
}

/// Natural ASCII-case-insensitive comparator (`DISPLAY2` < `DISPLAY10`, `#2` < `#10`).
fn cmp_natural_ascii(a: &str, b: &str) -> std::cmp::Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut ia, mut ib) = (0usize, 0usize);

    while ia < ab.len() && ib < bb.len() {
        if ab[ia].is_ascii_digit() && bb[ib].is_ascii_digit() {
            let start_a = ia;
            while ia < ab.len() && ab[ia].is_ascii_digit() {
                ia += 1;
            }
            let start_b = ib;
            while ib < bb.len() && bb[ib].is_ascii_digit() {
                ib += 1;
            }
            // Strip leading zeros for numeric magnitude comparison; break ties by raw digit length.
            let trim_a = ab[start_a..ia]
                .iter()
                .position(|&c| c != b'0')
                .map_or(&ab[ia..ia], |p| &ab[start_a + p..ia]);
            let trim_b = bb[start_b..ib]
                .iter()
                .position(|&c| c != b'0')
                .map_or(&bb[ib..ib], |p| &bb[start_b + p..ib]);
            let ord = trim_a
                .len()
                .cmp(&trim_b.len())
                .then_with(|| trim_a.cmp(trim_b))
                .then_with(|| (ia - start_a).cmp(&(ib - start_b)));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else {
            let ord = ab[ia]
                .to_ascii_lowercase()
                .cmp(&bb[ib].to_ascii_lowercase());
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            ia += 1;
            ib += 1;
        }
    }

    ab.len().cmp(&bb.len())
}

/// Monitorian-style relative unison update:
/// Computes `delta = new_level as i16 - old_anchor_level as i16` and applies `delta` (clamped
/// `0..=100`) to every supported monitor, preserving relative offsets between monitors (e.g.,
/// laptop at 60% + external at 80%, dragging external +10 moves laptop -> 70%, external -> 90%).
/// Returns the list of `(monitor_id, updated_level)` pairs that changed (for worker dispatch).
/// If `anchor_id` is not found or unsupported, returns an empty `Vec`.
pub fn apply_unison_delta(
    monitors: &mut [MonitorBrightness],
    anchor_id: &str,
    new_level: u8,
) -> Vec<(String, u8)> {
    let target = new_level.min(100);
    let Some(old_anchor_level) = monitors
        .iter()
        .find(|m| m.id.eq_ignore_ascii_case(anchor_id) && m.is_supported())
        .map(|m| m.level)
    else {
        return Vec::new();
    };

    let delta = i16::from(target) - i16::from(old_anchor_level);
    if delta == 0 {
        return Vec::new();
    }

    let mut changed = Vec::new();
    for mon in monitors.iter_mut().filter(|m| m.is_supported()) {
        let updated = (i16::from(mon.level) + delta).clamp(0, 100) as u8;
        if updated != mon.level {
            mon.level = updated;
            changed.push((mon.id.clone(), updated));
        }
    }
    changed
}

/// Applies a uniform signed step `delta_pct` (e.g. from mouse wheel) either to all supported
/// monitors (`unison == true`) or to the single target monitor matching `preferred_device`
/// (falling back to primary, then first supported). Returns `(changed_pairs, display_percent)`.
pub fn apply_step(
    monitors: &mut [MonitorBrightness],
    preferred_device: Option<&str>,
    delta_pct: i16,
    unison: bool,
) -> (Vec<(String, u8)>, Option<u8>) {
    let target_idx = preferred_device
        .filter(|d| !d.is_empty())
        .and_then(|dev| {
            monitors.iter().position(|m| {
                m.is_supported()
                    && (m.device_name.eq_ignore_ascii_case(dev) || m.id.eq_ignore_ascii_case(dev))
            })
        })
        .or_else(|| {
            monitors
                .iter()
                .position(|m| m.is_supported() && m.is_primary)
        })
        .or_else(|| monitors.iter().position(MonitorBrightness::is_supported));

    let Some(rep_idx) = target_idx else {
        return (Vec::new(), None);
    };

    let mut changed = Vec::new();
    if unison {
        for mon in monitors.iter_mut().filter(|m| m.is_supported()) {
            let updated = (i16::from(mon.level) + delta_pct).clamp(0, 100) as u8;
            if updated != mon.level {
                mon.level = updated;
                changed.push((mon.id.clone(), updated));
            }
        }
    } else {
        let mon = &mut monitors[rep_idx];
        let updated = (i16::from(mon.level) + delta_pct).clamp(0, 100) as u8;
        if updated != mon.level {
            mon.level = updated;
            changed.push((mon.id.clone(), updated));
        }
    }

    (changed, Some(monitors[rep_idx].level))
}

/// Extracts the PNP hardware/instance token from CCD `monitorDevicePath`
/// (e.g. `\\?\DISPLAY#BOE08F3#4&1a2b3c&0&UID8388688#{...}` -> `"display\\boe08f3\\4&1a2b3c&0&uid8388688"`)
/// and checks case-insensitive prefix match against WMI `InstanceName`
/// (e.g. `"DISPLAY\\BOE08F3\\4&1a2b3c&0&UID8388688_0"`).
#[must_use]
pub fn wmi_matches_ccd_path(wmi_instance: &str, ccd_device_path: &str) -> bool {
    let Some(ccd_token) = normalize_ccd_device_path(ccd_device_path) else {
        return false;
    };
    let wmi_norm = wmi_instance.trim().to_ascii_lowercase();
    if wmi_norm.is_empty() {
        return false;
    }
    match wmi_norm.strip_prefix(&ccd_token) {
        Some("") => true,
        Some(rest) => rest.starts_with('_') || rest.starts_with('\\'),
        None => false,
    }
}

fn normalize_ccd_device_path(ccd_device_path: &str) -> Option<String> {
    let trimmed = ccd_device_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_prefix = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix(r"\\.\"))
        .unwrap_or(trimmed);
    let without_guid = without_prefix
        .split_once("#{")
        .map_or(without_prefix, |(head, _)| head);
    let normalized = without_guid.replace('#', r"\").to_ascii_lowercase();
    let mut parts = normalized.split('\\').filter(|s| !s.is_empty());
    // Require at least two non-empty PNP path segments (e.g. DISPLAY\MODEL).
    let _first = parts.next()?;
    let _second = parts.next()?;
    Some(normalized)
}

/// Resolves display label priority: non-empty CCD EDID friendly name > non-generic physical
/// description (skipping `"Generic PnP Monitor"`) > cleaned GDI label (`"Display 1"`).
///
/// `fallback_index` is 1-based (`0` is treated as `1` so the fallback is always at least `"Display 1"`).
#[must_use]
pub fn resolve_monitor_name(
    ccd_friendly: Option<&str>,
    physical_desc: Option<&str>,
    gdi_device_name: &str,
    fallback_index: usize,
) -> String {
    if let Some(friendly) = ccd_friendly.map(str::trim).filter(|s| !s.is_empty()) {
        return friendly.to_owned();
    }
    if let Some(desc) = physical_desc
        .map(str::trim)
        .filter(|s| !s.is_empty() && !is_generic_monitor_description(s))
    {
        return desc.to_owned();
    }
    if let Some(num) = extract_gdi_display_number(gdi_device_name) {
        return format!("Display {num}");
    }
    format!("Display {}", fallback_index.max(1))
}

fn is_generic_monitor_description(desc: &str) -> bool {
    desc.eq_ignore_ascii_case("Generic PnP Monitor")
        || desc.eq_ignore_ascii_case("Generic Non-PnP Monitor")
        || desc.eq_ignore_ascii_case("Generic Monitor")
}

fn extract_gdi_display_number(gdi_device_name: &str) -> Option<u32> {
    let trimmed = gdi_device_name.trim();
    let suffix = trimmed
        .rsplit('\\')
        .next()
        .unwrap_or(trimmed)
        .trim_start_matches(|c: char| !c.is_ascii_digit());
    let digits_end = suffix
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(suffix.len());
    let num: u32 = suffix[..digits_end].parse().ok()?;
    (num > 0).then_some(num)
}

fn escape_wql_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '\'' => out.push_str(r"\'"),
            other => out.push(other),
        }
    }
    out
}

fn utf16_nul_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

// ---------------------------------------------------------------------------
// Production Windows backend: DDC/CI (dxva2.dll) + CCD + COM WMI (ROOT\WMI)
// ---------------------------------------------------------------------------

/// Production Windows backend (DDC/CI via `dxva2.dll` + WMI via COM `IWbemServices` + CCD names).
#[derive(Debug, Default)]
pub struct Win32BrightnessBackend {
    /// Cached mapping from normalized `MonitorBrightness::id` -> WMI `InstanceName`.
    wmi_instances: Mutex<HashMap<String, String>>,
    /// Cached DDC/CI `(min_raw, max_raw)` per normalized `MonitorBrightness::id` to avoid
    /// an extra I2C `GetMonitorBrightness` round-trip during rapid slider drags.
    raw_ranges: Mutex<HashMap<String, (u32, u32)>>,
    /// Whether `enumerate_monitors` has populated the WMI/DDC maps at least once.
    enumerated: AtomicBool,
}

impl BrightnessBackend for Win32BrightnessBackend {
    fn enumerate_monitors(&self) -> Vec<MonitorBrightness> {
        let wmi_entries = query_wmi_brightness().unwrap_or_default();
        let mut wmi_used = vec![false; wmi_entries.len()];
        let ccd_map = query_ccd_displays();
        let gdi_monitors = enumerate_gdi_monitors();

        let internal_gdi_count = gdi_monitors
            .iter()
            .filter(|g| {
                let key = g.device_name.to_ascii_lowercase();
                ccd_map
                    .get(&key)
                    .is_some_and(|list| list.iter().any(|c| c.is_internal))
            })
            .count();

        let mut new_wmi_map = HashMap::new();
        let mut new_raw_ranges = HashMap::new();
        let mut out = Vec::with_capacity(gdi_monitors.len().max(wmi_entries.len()));
        let dxva = dxva2();

        for (gdi_idx, gdi) in gdi_monitors.iter().enumerate() {
            let gdi_key = gdi.device_name.to_ascii_lowercase();
            let ccd_list = ccd_map.get(&gdi_key).map_or(&[][..], Vec::as_slice);
            let primary_ccd = ccd_list.first();
            let ccd_friendly = primary_ccd.and_then(|c| c.friendly_name.as_deref());
            let ccd_is_internal = ccd_list.iter().any(|c| c.is_internal);

            // 1. Prefer COM WMI for matching internal panels and skip DDC/CI for them.
            let matched_wmi = find_matching_wmi_index(
                &wmi_entries,
                &wmi_used,
                ccd_list,
                ccd_is_internal && internal_gdi_count == 1,
            );
            if let Some(wi) = matched_wmi {
                wmi_used[wi] = true;
                let entry = &wmi_entries[wi];
                let name = resolve_monitor_name(ccd_friendly, None, &gdi.device_name, gdi_idx + 1);
                new_wmi_map.insert(gdi_key.clone(), entry.instance_name.clone());
                out.push(MonitorBrightness {
                    id: gdi_key,
                    name,
                    device_name: gdi.device_name.clone(),
                    is_primary: gdi.is_primary,
                    is_internal: true,
                    level: entry.brightness.min(100),
                    min_raw: 0,
                    max_raw: 100,
                    source: BrightnessSource::InternalWmi,
                });
                continue;
            }

            // 2. External displays: probe dynamic dxva2.dll DDC/CI.
            if let Some(api) = dxva
                && let Some(guard) = open_physical_monitors(api, gdi.hmonitor)
            {
                let multi = guard.monitors.len() > 1;
                for (phys_idx, phys) in guard.monitors.iter().enumerate() {
                    let id = if multi {
                        format!("{gdi_key}#{phys_idx}")
                    } else {
                        gdi_key.clone()
                    };
                    let phys_desc = utf16_nul_to_string(&phys.description);
                    let phys_ccd = ccd_list.get(phys_idx).or(primary_ccd);
                    let friendly = phys_ccd.and_then(|c| c.friendly_name.as_deref());
                    let is_internal = phys_ccd.is_some_and(|c| c.is_internal);
                    let name = resolve_monitor_name(
                        friendly,
                        Some(&phys_desc),
                        &gdi.device_name,
                        gdi_idx + 1,
                    );

                    let (mut min, mut current, mut max) = (0u32, 0u32, 0u32);
                    // SAFETY: `phys.handle` is owned by `guard` and all out-pointers are valid.
                    let ok = unsafe {
                        (api.get_brightness)(
                            phys.handle,
                            &raw mut min,
                            &raw mut current,
                            &raw mut max,
                        ) != 0
                    };
                    if ok && max > min {
                        let level = raw_to_percent(current, min, max);
                        new_raw_ranges.insert(id.clone(), (min, max));
                        out.push(MonitorBrightness {
                            id,
                            name,
                            device_name: gdi.device_name.clone(),
                            is_primary: gdi.is_primary,
                            is_internal,
                            level,
                            min_raw: min,
                            max_raw: max,
                            source: BrightnessSource::ExternalDdcCi,
                        });
                    } else {
                        out.push(MonitorBrightness {
                            id,
                            name,
                            device_name: gdi.device_name.clone(),
                            is_primary: gdi.is_primary,
                            is_internal,
                            level: 0,
                            min_raw: 0,
                            max_raw: 0,
                            source: BrightnessSource::Unsupported,
                        });
                    }
                }
                drop(guard);
                continue;
            }

            // 3. Active display without WMI or DDC/CI support: surface as Unsupported.
            let name = resolve_monitor_name(ccd_friendly, None, &gdi.device_name, gdi_idx + 1);
            out.push(MonitorBrightness {
                id: gdi_key,
                name,
                device_name: gdi.device_name.clone(),
                is_primary: gdi.is_primary,
                is_internal: ccd_is_internal,
                level: 0,
                min_raw: 0,
                max_raw: 0,
                source: BrightnessSource::Unsupported,
            });
        }

        // Append any remaining unmatched WMI entries (rare headless/virtual topology).
        for (wi, entry) in wmi_entries.iter().enumerate() {
            if wmi_used[wi] {
                continue;
            }
            let id = format!("wmi:{}", entry.instance_name.to_ascii_lowercase());
            let name = resolve_monitor_name(None, None, "", out.len() + 1);
            new_wmi_map.insert(id.clone(), entry.instance_name.clone());
            out.push(MonitorBrightness {
                id,
                name,
                device_name: String::new(),
                is_primary: out.is_empty(),
                is_internal: true,
                level: entry.brightness.min(100),
                min_raw: 0,
                max_raw: 100,
                source: BrightnessSource::InternalWmi,
            });
        }

        {
            let mut guard = self
                .wmi_instances
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *guard = new_wmi_map;
        }
        {
            let mut guard = self
                .raw_ranges
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *guard = new_raw_ranges;
        }
        self.enumerated.store(true, Ordering::Release);

        order_monitors(&mut out);
        disambiguate_monitor_names(&mut out);
        out
    }

    fn set_brightness(&self, id: &str, level: u8) -> Result<(), BrightnessError> {
        let clamped_level = level.min(100);
        let id_key = id.to_ascii_lowercase();

        if !self.enumerated.load(Ordering::Acquire) {
            let _ = self.enumerate_monitors();
        }

        let wmi_instance = {
            let guard = self
                .wmi_instances
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            guard.get(&id_key).cloned()
        };
        if let Some(instance_name) = wmi_instance {
            return set_wmi_brightness_with_retry(
                &instance_name,
                clamped_level,
                set_wmi_brightness,
                || {
                    // A display topology change can invalidate the cached WMI
                    // instance name, so `WmiSetBrightness` fails with
                    // WBEM_E_NOT_FOUND ("the instance name passed was not
                    // recognized as valid"). Refresh the map and retry once while
                    // this display still maps to an instance; a gone monitor or an
                    // unavailable WMI service yields no fresh name and keeps the
                    // original error.
                    let _ = self.enumerate_monitors();
                    let guard = self
                        .wmi_instances
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    guard.get(&id_key).cloned()
                },
            );
        }
        if id_key.starts_with("wmi:") {
            return Err(BrightnessError::MonitorNotFound);
        }

        // Parse `<gdi_key>` or `<gdi_key>#<phys_index>`.
        let (gdi_key, phys_idx) = match id_key.rsplit_once('#') {
            Some((base, idx_str)) => match idx_str.parse::<usize>() {
                Ok(idx) => (base, idx),
                Err(_) => (id_key.as_str(), 0),
            },
            None => (id_key.as_str(), 0),
        };

        let api = dxva2().ok_or(BrightnessError::DdcUnavailable)?;
        let gdi_monitors = enumerate_gdi_monitors();
        let hmonitor = gdi_monitors
            .into_iter()
            .find(|m| m.device_name.eq_ignore_ascii_case(gdi_key))
            .map(|m| m.hmonitor)
            .ok_or(BrightnessError::MonitorNotFound)?;

        let guard = open_physical_monitors(api, hmonitor).ok_or(BrightnessError::DdcUnavailable)?;
        let phys = guard
            .monitors
            .get(phys_idx)
            .ok_or(BrightnessError::MonitorNotFound)?;

        let cached_range = {
            let ranges = self
                .raw_ranges
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            ranges.get(&id_key).copied()
        };
        let (min_raw, max_raw) = match cached_range {
            Some((min, max)) if max > min => (min, max),
            _ => {
                let (mut min, mut current, mut max) = (0u32, 0u32, 0u32);
                // SAFETY: `phys.handle` is owned by `guard` and out-pointers are valid.
                let ok = unsafe {
                    (api.get_brightness)(phys.handle, &raw mut min, &raw mut current, &raw mut max)
                        != 0
                };
                if ok && max > min {
                    self.raw_ranges
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(id_key.clone(), (min, max));
                    (min, max)
                } else {
                    (0, 100)
                }
            }
        };

        let raw_target = percent_to_raw(clamped_level, min_raw, max_raw);
        // SAFETY: `phys.handle` is a valid physical monitor handle owned by `guard`.
        let mut ok = unsafe { (api.set_brightness)(phys.handle, raw_target) != 0 };
        if !ok {
            // DDC/CI displays occasionally drop a frame (I2C NACK); retry once after 20 ms.
            thread::sleep(DDC_RETRY_DELAY);
            // SAFETY: `phys.handle` remains valid until `guard` drops.
            ok = unsafe { (api.set_brightness)(phys.handle, raw_target) != 0 };
        }

        if ok {
            drop(guard);
            Ok(())
        } else {
            // SAFETY: reads the calling thread's last Win32 error code.
            let win32_err = unsafe { GetLastError() };
            drop(guard);
            let msg = format!(
                "SetMonitorBrightness failed for {id_key} (raw={raw_target}, win32_error={win32_err})"
            );
            log_ddc_write_warning(&msg);
            Err(BrightnessError::IoFailed(msg))
        }
    }
}

/// Logs DDC/CI write warnings with a simple cap so repeated hardware failures never flood logs.
fn log_ddc_write_warning(message: &str) {
    static WARN_COUNT: AtomicUsize = AtomicUsize::new(0);
    const MAX_DDC_WARNINGS: usize = 16;
    let count = WARN_COUNT.fetch_add(1, Ordering::Relaxed);
    if count < MAX_DDC_WARNINGS {
        log::warn(message);
    }
}

fn find_matching_wmi_index(
    wmi_entries: &[WmiMonitorEntry],
    wmi_used: &[bool],
    ccd_list: &[CcdDisplayInfo],
    is_sole_internal: bool,
) -> Option<usize> {
    for (idx, entry) in wmi_entries.iter().enumerate() {
        if wmi_used[idx] {
            continue;
        }
        if ccd_list
            .iter()
            .any(|ccd| wmi_matches_ccd_path(&entry.instance_name, &ccd.device_path))
        {
            return Some(idx);
        }
    }
    if is_sole_internal {
        let mut unused = wmi_entries
            .iter()
            .enumerate()
            .filter(|(idx, _)| !wmi_used[*idx]);
        if let (Some((only_idx, _)), None) = (unused.next(), unused.next()) {
            return Some(only_idx);
        }
    }
    None
}

// --- Dynamic dxva2.dll loader & RAII physical monitor guard ---

#[repr(C)]
#[derive(Clone, Copy)]
struct PhysicalMonitor {
    handle: HANDLE,
    description: [u16; PHYSICAL_MONITOR_DESCRIPTION_SIZE],
}

type RawProc = unsafe extern "system" fn() -> isize;
type GetCountFn = unsafe extern "system" fn(HMONITOR, *mut u32) -> i32;
type GetMonitorsFn = unsafe extern "system" fn(HMONITOR, u32, *mut PhysicalMonitor) -> i32;
type GetBrightnessFn = unsafe extern "system" fn(HANDLE, *mut u32, *mut u32, *mut u32) -> i32;
type SetBrightnessFn = unsafe extern "system" fn(HANDLE, u32) -> i32;
type DestroyFn = unsafe extern "system" fn(u32, *const PhysicalMonitor) -> i32;

struct Dxva2 {
    get_count: GetCountFn,
    get_monitors: GetMonitorsFn,
    get_brightness: GetBrightnessFn,
    set_brightness: SetBrightnessFn,
    destroy: DestroyFn,
}

fn dxva2() -> Option<&'static Dxva2> {
    static API: OnceLock<Option<Dxva2>> = OnceLock::new();
    API.get_or_init(load_dxva2).as_ref()
}

fn proc_address(module: HMODULE, name: &CStr) -> Option<RawProc> {
    // SAFETY: `module` is a loaded DLL handle and `name` is a NUL-terminated export name.
    unsafe { GetProcAddress(module, name.as_ptr().cast()) }
}

fn load_dxva2() -> Option<Dxva2> {
    let path = wide("dxva2.dll");
    // SAFETY: `path` is a NUL-terminated UTF-16 system DLL name loaded strictly from System32.
    let module = unsafe {
        LoadLibraryExW(
            path.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if module.is_null() {
        return None;
    }

    let resolve = || -> Option<Dxva2> {
        let get_count = proc_address(module, c"GetNumberOfPhysicalMonitorsFromHMONITOR")?;
        let get_monitors = proc_address(module, c"GetPhysicalMonitorsFromHMONITOR")?;
        let get_brightness = proc_address(module, c"GetMonitorBrightness")?;
        let set_brightness = proc_address(module, c"SetMonitorBrightness")?;
        let destroy = proc_address(module, c"DestroyPhysicalMonitors")?;
        // SAFETY: each export signature matches the documented Win32 `dxva2.dll` ABI.
        unsafe {
            Some(Dxva2 {
                get_count: std::mem::transmute::<RawProc, GetCountFn>(get_count),
                get_monitors: std::mem::transmute::<RawProc, GetMonitorsFn>(get_monitors),
                get_brightness: std::mem::transmute::<RawProc, GetBrightnessFn>(get_brightness),
                set_brightness: std::mem::transmute::<RawProc, SetBrightnessFn>(set_brightness),
                destroy: std::mem::transmute::<RawProc, DestroyFn>(destroy),
            })
        }
    };

    let api = resolve();
    if api.is_none() {
        // SAFETY: balances the successful `LoadLibraryW` call above; no function pointers escaped.
        unsafe {
            let _ = FreeLibrary(module);
        }
    }
    // On success `dxva2.dll` remains loaded for the process lifetime because `api` is cached in `OnceLock`.
    api
}

struct PhysicalMonitorsGuard {
    api: &'static Dxva2,
    monitors: Vec<PhysicalMonitor>,
}

impl Drop for PhysicalMonitorsGuard {
    fn drop(&mut self) {
        if !self.monitors.is_empty() {
            // SAFETY: handles were returned by `GetPhysicalMonitorsFromHMONITOR` on the same API.
            unsafe {
                let _ = (self.api.destroy)(self.monitors.len() as u32, self.monitors.as_ptr());
            }
        }
    }
}

fn open_physical_monitors(
    api: &'static Dxva2,
    hmonitor: HMONITOR,
) -> Option<PhysicalMonitorsGuard> {
    if hmonitor.is_null() {
        return None;
    }
    let mut count = 0u32;
    // SAFETY: `hmonitor` is an active display handle and `count` is a valid out-pointer.
    if unsafe { (api.get_count)(hmonitor, &raw mut count) } == 0
        || count == 0
        || count as usize > MAX_PHYSICAL_MONITORS
    {
        return None;
    }
    let mut monitors = vec![
        PhysicalMonitor {
            handle: std::ptr::null_mut(),
            description: [0; PHYSICAL_MONITOR_DESCRIPTION_SIZE],
        };
        count as usize
    ];
    // SAFETY: `monitors` has capacity for `count` `PhysicalMonitor` entries.
    if unsafe { (api.get_monitors)(hmonitor, count, monitors.as_mut_ptr()) } == 0 {
        return None;
    }
    Some(PhysicalMonitorsGuard { api, monitors })
}

// --- GDI Monitor Enumeration ---

struct GdiMonitorInfo {
    hmonitor: HMONITOR,
    device_name: String,
    is_primary: bool,
}

fn enumerate_gdi_monitors() -> Vec<GdiMonitorInfo> {
    unsafe extern "system" fn visit(
        monitor: HMONITOR,
        _hdc: HDC,
        _clip: *mut RECT,
        lparam: LPARAM,
    ) -> i32 {
        // SAFETY: `lparam` points to the live `Vec<GdiMonitorInfo>` owned by `enumerate_gdi_monitors`.
        unsafe {
            let output = &mut *(lparam as *mut Vec<GdiMonitorInfo>);
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(monitor, (&raw mut info).cast()) != 0 {
                let device_name = utf16_nul_to_string(&info.szDevice);
                let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
                output.push(GdiMonitorInfo {
                    hmonitor: monitor,
                    device_name,
                    is_primary,
                });
            }
            1
        }
    }

    let mut monitors: Vec<GdiMonitorInfo> = Vec::new();
    // SAFETY: synchronous Win32 enumeration; `monitors` outlives the callback invocation.
    unsafe {
        let _ = EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(visit),
            (&raw mut monitors) as LPARAM,
        );
    }
    monitors
}

// --- CCD (QueryDisplayConfig) friendly names & internal panel detection ---

struct CcdDisplayInfo {
    friendly_name: Option<String>,
    device_path: String,
    is_internal: bool,
}

fn is_internal_output_technology(tech: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> bool {
    matches!(
        tech,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
    )
}

fn query_ccd_displays() -> HashMap<String, Vec<CcdDisplayInfo>> {
    let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
    let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = Vec::new();

    for _ in 0..3 {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        // SAFETY: out-pointers are valid stack variables.
        let size_err = unsafe {
            GetDisplayConfigBufferSizes(
                QDC_ONLY_ACTIVE_PATHS,
                &raw mut path_count,
                &raw mut mode_count,
            )
        };
        if size_err.0 != 0 || path_count == 0 {
            return HashMap::new();
        }

        paths.clear();
        paths.resize(path_count as usize, DISPLAYCONFIG_PATH_INFO::default());
        modes.clear();
        modes.resize(mode_count as usize, DISPLAYCONFIG_MODE_INFO::default());

        // SAFETY: `paths` and `modes` are sized to `path_count` and `mode_count` respectively.
        let query_err = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &raw mut path_count,
                paths.as_mut_ptr(),
                &raw mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if query_err.0 == 0 {
            paths.truncate(path_count as usize);
            break;
        }
        if query_err != ERROR_INSUFFICIENT_BUFFER {
            return HashMap::new();
        }
    }

    let mut result: HashMap<String, Vec<CcdDisplayInfo>> = HashMap::new();
    for path in &paths {
        let mut source_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            },
            ..Default::default()
        };
        // SAFETY: `source_name.header` describes the exact `DISPLAYCONFIG_SOURCE_DEVICE_NAME` struct.
        if unsafe { DisplayConfigGetDeviceInfo(&raw mut source_name.header) } != 0 {
            continue;
        }
        let gdi_key = utf16_nul_to_string(&source_name.viewGdiDeviceName).to_ascii_lowercase();
        if gdi_key.is_empty() {
            continue;
        }

        let mut target_name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            ..Default::default()
        };
        // SAFETY: `target_name.header` describes the exact `DISPLAYCONFIG_TARGET_DEVICE_NAME` struct.
        if unsafe { DisplayConfigGetDeviceInfo(&raw mut target_name.header) } != 0 {
            continue;
        }

        let friendly_raw = utf16_nul_to_string(&target_name.monitorFriendlyDeviceName);
        let friendly_name = {
            let trimmed = friendly_raw.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let device_path = utf16_nul_to_string(&target_name.monitorDevicePath);
        let is_internal = is_internal_output_technology(target_name.outputTechnology)
            || is_internal_output_technology(path.targetInfo.outputTechnology);

        result.entry(gdi_key).or_default().push(CcdDisplayInfo {
            friendly_name,
            device_path,
            is_internal,
        });
    }

    result
}

// --- Official COM WMI (ROOT\WMI) without Win32_System_Ole ---

struct WmiMonitorEntry {
    instance_name: String,
    brightness: u8,
}

/// `VARIANT` `VARENUM` tags used by WMI brightness properties and method parameters.
const VT_EMPTY: u16 = 0;
const VT_I2: u16 = 2;
const VT_I4: u16 = 3;
const VT_BSTR: u16 = 8;
const VT_UI1: u16 = 17;
const VT_UI2: u16 = 18;
const VT_UI4: u16 = 19;
const VT_INT: u16 = 22;
const VT_UINT: u16 = 23;

/// `IWbemClassObject::Get` vtable slot (IUnknown 3 + GetQualifierSet 1 = 4).
const WBEM_CLASS_OBJECT_GET_SLOT: usize = 4;
/// `IWbemClassObject::Put` vtable slot (IUnknown 3 + GetQualifierSet 1 + Get 1 = 5).
const WBEM_CLASS_OBJECT_PUT_SLOT: usize = 5;

/// Minimal COM `VARIANT` layout (`oaidl.h`: 16 bytes on x86, 24 bytes on x64, 8-byte aligned).
///
/// `windows`'s typed `IWbemClassObject::Get`/`Put` bindings are gated on `Win32_System_Ole`,
/// which the workspace deliberately omits (see `docs/development/windows-features.md` and
/// `logon_task.rs`). Calling slots 4 and 5 with this exact ABI layout keeps WMI 100% COM-native
/// without enabling `Win32_System_Ole`.
#[repr(C)]
struct RawVariant {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    data: RawVariantData,
}

#[repr(C)]
#[derive(Clone, Copy)]
union RawVariantData {
    b_val: u8,
    i_val: i16,
    ui_val: u16,
    l_val: i32,
    ul_val: u32,
    ll_val: i64,
    bstr_val: *mut u16,
    raw: [usize; 2],
}

const _: () = assert!(size_of::<RawVariant>() == 8 + 2 * size_of::<usize>());

#[link(name = "oleaut32")]
unsafe extern "system" {
    fn VariantClear(pvarg: *mut RawVariant) -> i32;
    fn SysStringLen(bstr: *const u16) -> u32;
}

impl RawVariant {
    fn empty() -> Self {
        Self {
            vt: VT_EMPTY,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            data: RawVariantData { raw: [0; 2] },
        }
    }

    fn from_u8(value: u8) -> Self {
        let mut var = Self::empty();
        var.vt = VT_UI1;
        var.data.b_val = value;
        var
    }

    fn from_i32(value: i32) -> Self {
        let mut var = Self::empty();
        var.vt = VT_I4;
        var.data.l_val = value;
        var
    }

    fn as_string(&self) -> Option<String> {
        if self.vt != VT_BSTR {
            return None;
        }
        // SAFETY: `vt == VT_BSTR`, so `bstr_val` is the active union member.
        let ptr = unsafe { self.data.bstr_val };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `ptr` is a valid non-null COM `BSTR` owned by this `RawVariant`.
        let len = unsafe { SysStringLen(ptr) } as usize;
        // SAFETY: `ptr` points to `len` initialized UTF-16 code units.
        let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
        Some(String::from_utf16_lossy(slice))
    }

    fn as_u8(&self) -> Option<u8> {
        // SAFETY: each branch reads only the union field matching the active `self.vt` discriminant.
        unsafe {
            match self.vt {
                VT_UI1 => Some(self.data.b_val),
                VT_I2 => u8::try_from(self.data.i_val).ok(),
                VT_UI2 => u8::try_from(self.data.ui_val).ok(),
                VT_I4 | VT_INT => u8::try_from(self.data.l_val).ok(),
                VT_UI4 | VT_UINT => u8::try_from(self.data.ul_val).ok(),
                _ => None,
            }
        }
    }
}

impl Drop for RawVariant {
    fn drop(&mut self) {
        if self.vt != VT_EMPTY {
            // SAFETY: `self` is a valid `VARIANT` initialized by us or COM; `VariantClear` releases any owned resources.
            unsafe {
                let _ = VariantClear(self);
            }
        }
    }
}

type WbemGetFn = unsafe extern "system" fn(
    *mut c_void,
    PCWSTR,
    i32,
    *mut RawVariant,
    *mut i32,
    *mut i32,
) -> HRESULT;

type WbemPutFn =
    unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *const RawVariant, i32) -> HRESULT;

/// Reads vtable slot `slot` of a live COM interface pointer.
///
/// # Safety
/// `this` must be a live COM interface pointer whose vtable has more than `slot` entries.
unsafe fn com_vtable_slot(this: *mut c_void, slot: usize) -> usize {
    // SAFETY: per caller contract, `*this` is a vtable pointer with at least `slot + 1` entries.
    unsafe { *(*(this as *const *const usize)).add(slot) }
}

fn wbem_get(obj: &IWbemClassObject, name: PCWSTR) -> Result<RawVariant, HRESULT> {
    let mut val = RawVariant::empty();
    // SAFETY: `obj` is a live `IWbemClassObject`; slot 4 is `Get` taking a `VARIANT` out-pointer.
    let hr = unsafe {
        let get_fn: WbemGetFn =
            std::mem::transmute(com_vtable_slot(obj.as_raw(), WBEM_CLASS_OBJECT_GET_SLOT));
        get_fn(
            obj.as_raw(),
            name,
            0,
            &raw mut val,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if hr.is_ok() { Ok(val) } else { Err(hr) }
}

fn wbem_put(obj: &IWbemClassObject, name: PCWSTR, value: &RawVariant) -> Result<(), HRESULT> {
    // SAFETY: `obj` is a live `IWbemClassObject`; slot 5 is `Put` taking a `VARIANT` in-pointer.
    let hr = unsafe {
        let put_fn: WbemPutFn =
            std::mem::transmute(com_vtable_slot(obj.as_raw(), WBEM_CLASS_OBJECT_PUT_SLOT));
        put_fn(obj.as_raw(), name, 0, value, 0)
    };
    if hr.is_ok() { Ok(()) } else { Err(hr) }
}

fn connect_wmi_root_wmi() -> Result<IWbemServices, BrightnessError> {
    // SAFETY: COM apartment is initialized by the caller; `WbemLocator` is a documented in-proc CLSID.
    let locator: IWbemLocator =
        unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER) }
            .map_err(|_| BrightnessError::WmiUnavailable)?;

    let empty = BSTR::new();
    // SAFETY: all `BSTR` arguments are valid for the duration of the synchronous `ConnectServer` call.
    let services: IWbemServices = unsafe {
        locator.ConnectServer(
            &BSTR::from(r"ROOT\WMI"),
            &empty,
            &empty,
            &empty,
            0,
            &empty,
            None,
        )
    }
    .map_err(|_| BrightnessError::WmiUnavailable)?;

    // SAFETY: `services` is a live WMI proxy; apply the standard Microsoft WMI impersonation blanket.
    unsafe {
        CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
    .map_err(|_| BrightnessError::WmiUnavailable)?;

    Ok(services)
}

/// One `ROOT\WMI` connection kept for the lifetime of the calling thread.
///
/// WMI proxies are apartment-bound, so the connection owns the COM
/// initialization that created it. Field order matters: the proxy must be
/// released before the apartment uninitializes.
struct WmiConnection {
    services: IWbemServices,
    _apartment: ComApartment,
}

impl WmiConnection {
    fn connect() -> Result<Self, BrightnessError> {
        let apartment = ComApartment::mta().ok_or(BrightnessError::WmiUnavailable)?;
        let services = connect_wmi_root_wmi()?;
        Ok(Self {
            services,
            _apartment: apartment,
        })
    }
}

thread_local! {
    /// The brightness worker reuses one connection instead of reconnecting for
    /// every query and every debounced write. It lives and dies with the thread
    /// (see [`release_wmi_connection`]) and is discarded after a failed
    /// operation so the next one reconnects.
    static WMI_CONNECTION: RefCell<Option<WmiConnection>> = const { RefCell::new(None) };
}

/// Runs `op` against a cached value, connecting on first use and discarding the
/// cached value when `op` fails so the next call reconnects.
fn with_cached<T, U, E>(
    slot: &mut Option<T>,
    connect: impl FnOnce() -> Result<T, E>,
    op: impl FnOnce(&T) -> Result<U, E>,
) -> Result<U, E> {
    let result = if let Some(value) = slot {
        op(value)
    } else {
        let value = connect()?;
        let result = op(&value);
        *slot = Some(value);
        result
    };
    if result.is_err() {
        *slot = None;
    }
    result
}

fn with_wmi_services<U>(
    op: impl FnOnce(&IWbemServices) -> Result<U, BrightnessError>,
) -> Result<U, BrightnessError> {
    WMI_CONNECTION.with(|cell| {
        let mut slot = cell.borrow_mut();
        with_cached(&mut slot, WmiConnection::connect, |connection| {
            op(&connection.services)
        })
    })
}

/// Drops this thread's cached WMI connection (and its COM apartment) before the
/// thread exits or tears its apartment down.
fn release_wmi_connection() {
    WMI_CONNECTION.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            *guard = None;
        }
    });
}

fn query_wmi_brightness() -> Result<Vec<WmiMonitorEntry>, BrightnessError> {
    with_wmi_services(|services| {
        let flags =
            WBEM_GENERIC_FLAG_TYPE(WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0);

        // SAFETY: `services` is connected with proxy blanket configured; query strings are valid BSTRs.
        let enumerator: IEnumWbemClassObject = unsafe {
            services.ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT InstanceName, CurrentBrightness FROM WmiMonitorBrightness"),
                flags,
                None,
            )
        }
        .map_err(|_| BrightnessError::WmiUnavailable)?;

        let mut entries = Vec::new();
        loop {
            let mut objects: [Option<IWbemClassObject>; 1] = [None];
            let mut returned = 0u32;
            // Bounded 3 s timeout so a stalled WMI provider cannot hang the brightness worker indefinitely.
            // SAFETY: `objects` has length 1 and `returned` is a valid out-pointer.
            let hr = unsafe { enumerator.Next(3_000, &mut objects, &raw mut returned) };
            if hr.is_err() || returned == 0 {
                break;
            }
            let Some(obj) = objects[0].take() else {
                break;
            };
            let instance = wbem_get(&obj, w!("InstanceName"))
                .ok()
                .and_then(|v| v.as_string());
            let brightness = wbem_get(&obj, w!("CurrentBrightness"))
                .ok()
                .and_then(|v| v.as_u8());
            if let (Some(instance_name), Some(brightness)) = (instance, brightness)
                && !instance_name.trim().is_empty()
            {
                entries.push(WmiMonitorEntry {
                    instance_name,
                    brightness: brightness.min(100),
                });
            }
        }

        Ok(entries)
    })
}

/// Writes the WMI brightness for `instance_name`, refreshing the cached instance
/// name once when the first write fails. A display topology change can invalidate
/// the cached name, so `WmiSetBrightness` fails with WBEM_E_NOT_FOUND; re-running
/// `refresh` (which re-enumerates monitors) and retrying recovers the join. The
/// write and refresh steps are injected so the retry policy stays testable
/// without live WMI hardware.
fn set_wmi_brightness_with_retry(
    instance_name: &str,
    level: u8,
    mut write: impl FnMut(&str, u8) -> Result<(), BrightnessError>,
    refresh: impl FnOnce() -> Option<String>,
) -> Result<(), BrightnessError> {
    let first = write(instance_name, level);
    if first.is_ok() {
        return Ok(());
    }
    match refresh() {
        Some(name) => write(&name, level),
        None => first,
    }
}

fn set_wmi_brightness(instance_name: &str, level: u8) -> Result<(), BrightnessError> {
    with_wmi_services(|services| {
        let mut class_obj: Option<IWbemClassObject> = None;

        // SAFETY: `services` is a live WMI connection; `class_obj` is a valid out-pointer.
        unsafe {
            services.GetObject(
                &BSTR::from("WmiMonitorBrightnessMethods"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                Some(&raw mut class_obj),
                None,
            )
        }
        .map_err(|_| BrightnessError::WmiUnavailable)?;
        let class_obj = class_obj.ok_or(BrightnessError::WmiUnavailable)?;

        let mut in_sig: Option<IWbemClassObject> = None;
        // SAFETY: `class_obj` is a live WMI class definition; `in_sig` is a valid out-pointer.
        unsafe {
            class_obj.GetMethod(
                w!("WmiSetBrightness"),
                0,
                &raw mut in_sig,
                std::ptr::null_mut(),
            )
        }
        .map_err(|_| BrightnessError::WmiUnavailable)?;
        let in_sig = in_sig.ok_or(BrightnessError::WmiUnavailable)?;

        // SAFETY: `in_sig` is a live method input parameter class.
        let in_params = unsafe { in_sig.SpawnInstance(0) }
            .map_err(|e| BrightnessError::IoFailed(format!("WMI SpawnInstance failed: {e}")))?;

        wbem_put(&in_params, w!("Timeout"), &RawVariant::from_i32(0))
            .map_err(|hr| BrightnessError::IoFailed(format!("WMI Put(Timeout) failed: {hr:?}")))?;
        wbem_put(
            &in_params,
            w!("Brightness"),
            &RawVariant::from_u8(level.min(100)),
        )
        .map_err(|hr| BrightnessError::IoFailed(format!("WMI Put(Brightness) failed: {hr:?}")))?;

        let object_path = BSTR::from(format!(
            "WmiMonitorBrightnessMethods.InstanceName='{}'",
            escape_wql_string(instance_name)
        ));
        // SAFETY: `object_path`, method name, and `in_params` are valid for the synchronous `ExecMethod` call.
        unsafe {
            services.ExecMethod(
                &object_path,
                &BSTR::from("WmiSetBrightness"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                &in_params,
                None,
                None,
            )
        }
        .map_err(|e| BrightnessError::IoFailed(format!("WMI WmiSetBrightness failed: {e}")))
    })
}

// ---------------------------------------------------------------------------
// Mock backend (for unit tests without hardware)
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct MockState {
    monitors: Vec<MonitorBrightness>,
    writes: Vec<(String, u8)>,
    enumerate_count: usize,
    write_error: Option<BrightnessError>,
    write_delay: Duration,
}

/// Deterministic in-memory [`BrightnessBackend`] for unit tests (zero Win32 / hardware I/O).
#[derive(Debug)]
pub struct MockBrightnessBackend {
    state: Mutex<MockState>,
}

impl MockBrightnessBackend {
    /// Creates a mock backend seeded with `monitors`.
    #[must_use]
    pub fn new(monitors: Vec<MonitorBrightness>) -> Self {
        Self {
            state: Mutex::new(MockState {
                monitors,
                writes: Vec::new(),
                enumerate_count: 0,
                write_error: None,
                write_delay: Duration::ZERO,
            }),
        }
    }

    /// Replaces the mock monitor list (e.g., to simulate external OSD or topology changes).
    pub fn set_monitors(&self, monitors: Vec<MonitorBrightness>) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.monitors = monitors;
    }

    /// Returns a snapshot of the current mock monitors.
    #[must_use]
    pub fn monitors(&self) -> Vec<MonitorBrightness> {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.monitors.clone()
    }

    /// Returns every `(id, level)` write received by `set_brightness` in call order.
    #[must_use]
    pub fn write_log(&self) -> Vec<(String, u8)> {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.writes.clone()
    }

    /// Clears the recorded write log.
    pub fn clear_write_log(&self) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.writes.clear();
    }

    /// Returns how many times `enumerate_monitors` has been invoked.
    #[must_use]
    pub fn enumerate_count(&self) -> usize {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.enumerate_count
    }
}

impl BrightnessBackend for MockBrightnessBackend {
    fn enumerate_monitors(&self) -> Vec<MonitorBrightness> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.enumerate_count += 1;
        guard.monitors.clone()
    }

    fn set_brightness(&self, id: &str, level: u8) -> Result<(), BrightnessError> {
        let delay = {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard.write_delay
        };
        if !delay.is_zero() {
            thread::sleep(delay);
        }

        let clamped = level.min(100);
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.writes.push((id.to_owned(), clamped));
        if let Some(err) = guard.write_error.clone() {
            return Err(err);
        }
        let Some(mon) = guard
            .monitors
            .iter_mut()
            .find(|m| m.id.eq_ignore_ascii_case(id))
        else {
            return Err(BrightnessError::MonitorNotFound);
        };
        if !mon.is_supported() {
            return Err(BrightnessError::DdcUnavailable);
        }
        mon.level = clamped;
        drop(guard);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Non-blocking debounced controller (BrightnessController)
// ---------------------------------------------------------------------------

/// Snapshot returned cheaply to UI renderers (chip, flyout, island, tooltips).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrightnessSnapshot {
    pub monitors: Vec<MonitorBrightness>,
    /// True during the very first enumeration or an explicit Refresh click.
    pub loading: bool,
    /// True once at least one enumeration completed.
    pub initialized: bool,
    /// Monotonically incremented on every optimistic write or completed refresh.
    pub revision: u64,
}

#[derive(Clone, Copy, Debug)]
struct PendingWrite {
    level: u8,
    first_queued_at: Instant,
    last_queued_at: Instant,
}

type CompleteCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct ControllerState {
    snapshot: BrightnessSnapshot,
    pending_writes: HashMap<String, PendingWrite>,
    last_write_at: HashMap<String, Instant>,
    last_refresh_at: Option<Instant>,
    refresh_requested: bool,
    refresh_force: bool,
    refresh_not_before: Option<Instant>,
    on_complete: Vec<CompleteCallback>,
    /// Incremented on every `shutdown()` / `Drop`; an active worker exits as soon as
    /// `worker_gen != my_gen`.
    worker_gen: u64,
}

struct ControllerShared {
    backend: Arc<dyn BrightnessBackend>,
    write_debounce: Duration,
    display_change_debounce: Duration,
    echo_suppression: Duration,
    refresh_cooldown: Duration,
    state: Mutex<ControllerState>,
    /// Serializes synchronous backend writes across worker generations so an
    /// in-flight write from a shut-down worker cannot finish after a newer write.
    write_gate: Mutex<()>,
    wake: Condvar,
}

/// Async, debounced multi-monitor brightness controller.
/// Zero background threads are spawned until the first `refresh_async`,
/// `schedule_display_change_refresh`, or brightness write call.
pub struct BrightnessController {
    inner: Arc<ControllerShared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Default for BrightnessController {
    fn default() -> Self {
        Self::new()
    }
}

impl BrightnessController {
    /// Production controller backed by [`Win32BrightnessBackend`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_backend(
            Arc::new(Win32BrightnessBackend::default()),
            DEFAULT_WRITE_DEBOUNCE,
        )
    }

    /// Isolated, threadless preview controller pre-seeded with deterministic synthetic
    /// monitors. Never spawns a worker thread or touches Win32/WMI/DDC hardware APIs.
    #[must_use]
    pub fn for_preview(monitors: Vec<MonitorBrightness>) -> Self {
        let controller = Self::with_backend(
            Arc::new(MockBrightnessBackend::new(monitors.clone())),
            Duration::ZERO,
        );
        let mut guard = controller
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        guard.snapshot = BrightnessSnapshot {
            monitors,
            loading: false,
            initialized: true,
            revision: 1,
        };
        drop(guard);
        controller
    }

    /// Test constructor with injected backend and custom debounce window
    /// (e.g. `Duration::ZERO` in tests).
    #[must_use]
    pub fn with_backend(backend: Arc<dyn BrightnessBackend>, write_debounce: Duration) -> Self {
        Self::with_timings(
            backend,
            write_debounce,
            DISPLAY_CHANGE_DEBOUNCE,
            ECHO_SUPPRESSION_WINDOW,
            REFRESH_COOLDOWN,
        )
    }

    /// Internal constructor allowing unit tests to override secondary timing windows.
    fn with_timings(
        backend: Arc<dyn BrightnessBackend>,
        write_debounce: Duration,
        display_change_debounce: Duration,
        echo_suppression: Duration,
        refresh_cooldown: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(ControllerShared {
                backend,
                write_debounce,
                display_change_debounce,
                echo_suppression,
                refresh_cooldown,
                state: Mutex::new(ControllerState::default()),
                write_gate: Mutex::new(()),
                wake: Condvar::new(),
            }),
            worker: Mutex::new(None),
        }
    }

    /// Fast, non-blocking read of cached monitor brightness state (safe on UI/render thread).
    #[must_use]
    pub fn snapshot(&self) -> BrightnessSnapshot {
        let guard = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        guard.snapshot.clone()
    }

    /// Triggers an asynchronous monitor scan on the worker thread.
    /// Coalesces duplicate requests; `on_complete` (if provided, e.g. `LiveUpdateHandle::notify`)
    /// is invoked on the worker thread after state updates.
    /// `force == false` respects a 30 s cooldown when already initialized.
    pub fn refresh_async(&self, force: bool, on_complete: Option<CompleteCallback>) {
        let should_spawn = {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !force
                && state.snapshot.initialized
                && !state.refresh_requested
                && state
                    .last_refresh_at
                    .is_some_and(|t| t.elapsed() < self.inner.refresh_cooldown)
            {
                false
            } else {
                if (!state.snapshot.initialized || force) && !state.snapshot.loading {
                    state.snapshot.loading = true;
                    state.snapshot.revision = state.snapshot.revision.wrapping_add(1);
                }
                state.refresh_requested = true;
                if force {
                    state.refresh_force = true;
                    state.last_write_at.clear();
                }
                state.refresh_not_before = None;
                if let Some(cb) = on_complete {
                    state.on_complete.push(cb);
                }
                true
            }
        };

        if should_spawn {
            self.ensure_worker();
            self.inner.wake.notify_all();
        }
    }

    /// Debounced display-topology re-probe (for `WM_DISPLAYCHANGE`, coalesces 400 ms bursts).
    pub fn schedule_display_change_refresh(&self, on_complete: Option<CompleteCallback>) {
        {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.refresh_requested = true;
            state.refresh_force = true;
            state.refresh_not_before = Some(Instant::now() + self.inner.display_change_debounce);
            if let Some(cb) = on_complete {
                state.on_complete.push(cb);
            }
        }
        self.ensure_worker();
        self.inner.wake.notify_all();
    }

    /// Optimistically sets one monitor's brightness (or all monitors in unison when `unison == true`),
    /// immediately bumping `revision` for 240fps UI feedback, and schedules a 35 ms debounced
    /// latest-wins hardware write on the worker thread.
    /// Returns the anchor monitor's clamped target level `Some(u8)` (or `None` if unsupported/missing).
    pub fn set_monitor_brightness(&self, id: &str, level: u8, unison: bool) -> Option<u8> {
        let target = level.min(100);
        let (result, queued_any) = {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let anchor_idx = state
                .snapshot
                .monitors
                .iter()
                .position(|m| m.id.eq_ignore_ascii_case(id) && m.is_supported())?;

            let changed = if unison {
                apply_unison_delta(&mut state.snapshot.monitors, id, target)
            } else {
                let mon = &mut state.snapshot.monitors[anchor_idx];
                if mon.level == target {
                    Vec::new()
                } else {
                    mon.level = target;
                    vec![(mon.id.clone(), target)]
                }
            };

            let queued_any = !changed.is_empty();
            if queued_any {
                queue_optimistic_writes(&mut state, changed);
            }
            drop(state);
            (Some(target), queued_any)
        };

        if queued_any {
            self.ensure_worker();
            self.inner.wake.notify_all();
        }
        result
    }

    /// Optimistically steps brightness by `delta_pct` (wheel / island quick actions) and queues
    /// debounced hardware write(s). Returns the updated primary/target level for HUD display.
    pub fn step_brightness(
        &self,
        preferred_device: Option<&str>,
        delta_pct: i16,
        unison: bool,
    ) -> Option<u8> {
        self.step_if(preferred_device, delta_pct, unison, |_| true)
    }

    /// [`Self::step_brightness`] for one monitor id: does nothing when that monitor is gone
    /// or unsupported instead of falling back to another display.
    pub fn step_monitor_brightness(&self, id: &str, delta_pct: i16, unison: bool) -> Option<u8> {
        self.step_if(Some(id), delta_pct, unison, |monitors| {
            monitors
                .iter()
                .any(|m| m.id.eq_ignore_ascii_case(id) && m.is_supported())
        })
    }

    fn step_if(
        &self,
        preferred_device: Option<&str>,
        delta_pct: i16,
        unison: bool,
        allowed: impl FnOnce(&[MonitorBrightness]) -> bool,
    ) -> Option<u8> {
        let (display_pct, queued_any) = {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !allowed(&state.snapshot.monitors) {
                return None;
            }
            let (changed, display_pct) = apply_step(
                &mut state.snapshot.monitors,
                preferred_device,
                delta_pct,
                unison,
            );
            let queued_any = !changed.is_empty();
            if queued_any {
                queue_optimistic_writes(&mut state, changed);
            }
            drop(state);
            (display_pct, queued_any)
        };

        if queued_any {
            self.ensure_worker();
            self.inner.wake.notify_all();
        }
        display_pct
    }

    /// Stops the worker thread cleanly and clears cached monitor state (called when widget disabled).
    pub fn shutdown(&self) {
        {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.worker_gen = state.worker_gen.wrapping_add(1);
            state.snapshot = BrightnessSnapshot::default();
            state.pending_writes.clear();
            state.last_write_at.clear();
            state.last_refresh_at = None;
            state.refresh_requested = false;
            state.refresh_force = false;
            state.refresh_not_before = None;
            state.on_complete.clear();
        }
        self.inner.wake.notify_all();

        // Detach rather than joining on the caller (dock UI) thread: slow DDC/CI I2C calls
        // or sleeping displays can take seconds, and the bumped `worker_gen` ensures the old
        // worker exits cleanly at its next checkpoint without publishing stale state.
        let _detached = {
            let mut worker_guard = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
            worker_guard.take()
        };
    }

    fn ensure_worker(&self) {
        let mut worker_guard = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        if worker_guard.as_ref().is_some_and(|h| !h.is_finished()) {
            return;
        }
        let my_gen = {
            let state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.worker_gen
        };
        let shared = Arc::clone(&self.inner);
        match thread::Builder::new()
            .name("otb-brightness".to_owned())
            .spawn(move || worker_loop(&shared, my_gen))
        {
            Ok(handle) => *worker_guard = Some(handle),
            Err(err) => {
                log::warn(format!("Failed to spawn otb-brightness worker: {err}"));
            }
        }
    }

    #[cfg(test)]
    fn has_live_worker(&self) -> bool {
        let guard = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        guard.as_ref().is_some_and(|h| !h.is_finished())
    }
}

impl Drop for BrightnessController {
    fn drop(&mut self) {
        {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.worker_gen = state.worker_gen.wrapping_add(1);
            state.pending_writes.clear();
            state.refresh_requested = false;
            state.on_complete.clear();
        }
        self.inner.wake.notify_all();
        // The generation bump makes the worker leave at its next checkpoint, but
        // an in-flight DDC/CI call can take seconds: confirm the exit within a
        // short deadline, then detach so UI teardown is never blocked by I2C.
        let handle = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(handle) = handle
            && !opentaskbar_core::threads::join_with_deadline(handle, BRIGHTNESS_JOIN_TIMEOUT)
        {
            log::warn(
                "otb-brightness worker did not stop within the teardown deadline; detaching.",
            );
        }
    }
}

fn queue_optimistic_writes(state: &mut ControllerState, changed: Vec<(String, u8)>) {
    let now = Instant::now();
    state.snapshot.revision = state.snapshot.revision.wrapping_add(1);
    for (mon_id, new_level) in changed {
        state.last_write_at.insert(mon_id.clone(), now);
        state
            .pending_writes
            .entry(mon_id)
            .and_modify(|pending| {
                pending.level = new_level;
                pending.last_queued_at = now;
            })
            .or_insert(PendingWrite {
                level: new_level,
                first_queued_at: now,
                last_queued_at: now,
            });
    }
}

fn write_due_at(pending: PendingWrite, write_debounce: Duration) -> Instant {
    if write_debounce.is_zero() {
        return pending.last_queued_at;
    }
    let debounce_due = pending.last_queued_at + write_debounce;
    let live_due = pending.first_queued_at + write_debounce.saturating_add(LIVE_TRACK_EXTRA);
    debounce_due.min(live_due)
}

enum WorkerAction {
    Exit,
    Writes(Vec<(String, u8)>),
    Refresh {
        force: bool,
        callbacks: Vec<CompleteCallback>,
    },
}

fn worker_loop(shared: &ControllerShared, my_gen: u64) {
    worker_loop_inner(shared, my_gen);
    // The cached ROOT\WMI connection is bound to this worker's apartment.
    release_wmi_connection();
}

fn worker_loop_inner(shared: &ControllerShared, my_gen: u64) {
    loop {
        let action = next_worker_action(shared, my_gen);
        match action {
            WorkerAction::Exit => break,
            WorkerAction::Writes(writes) => {
                for (id, level) in writes {
                    let _write_guard = shared
                        .write_gate
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    if is_worker_cancelled(shared, my_gen) {
                        return;
                    }
                    let write_result = shared.backend.set_brightness(&id, level);
                    drop(_write_guard);
                    let mut state = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
                    if state.worker_gen != my_gen {
                        return;
                    }
                    match write_result {
                        Ok(()) => {
                            state.last_write_at.insert(id, Instant::now());
                        }
                        Err(err) => {
                            // The optimistic level in the snapshot was not
                            // applied by the hardware; do not echo-suppress
                            // the correction and force a re-read so the UI
                            // converges back to the real level.
                            log::warn(format!(
                                "brightness write failed for {id} at level {level}: {err:?}"
                            ));
                            state.last_write_at.remove(&id);
                            state.refresh_requested = true;
                            state.refresh_force = true;
                        }
                    }
                }
            }
            WorkerAction::Refresh { force, callbacks } => {
                let mut fresh = shared.backend.enumerate_monitors();
                let now = Instant::now();
                let still_alive = {
                    let mut state = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
                    if state.worker_gen != my_gen {
                        false
                    } else {
                        apply_echo_suppression(
                            &mut fresh,
                            &state,
                            force,
                            now,
                            shared.echo_suppression,
                        );
                        state.snapshot.monitors = fresh;
                        state.snapshot.loading = false;
                        state.snapshot.initialized = true;
                        state.snapshot.revision = state.snapshot.revision.wrapping_add(1);
                        state.last_refresh_at = Some(now);
                        true
                    }
                };
                if !still_alive {
                    return;
                }
                for cb in callbacks {
                    cb();
                }
            }
        }
    }
}

fn is_worker_cancelled(shared: &ControllerShared, my_gen: u64) -> bool {
    let state = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.worker_gen != my_gen
}

fn next_worker_action(shared: &ControllerShared, my_gen: u64) -> WorkerAction {
    let mut state = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if state.worker_gen != my_gen {
            return WorkerAction::Exit;
        }

        let now = Instant::now();

        // 1. Collect any debounced hardware writes whose deadline has elapsed.
        let mut due_ids = Vec::new();
        let mut next_wake: Option<Instant> = None;
        for (id, &pending) in &state.pending_writes {
            let due = write_due_at(pending, shared.write_debounce);
            if due <= now {
                due_ids.push(id.clone());
            } else {
                next_wake = Some(next_wake.map_or(due, |cur| cur.min(due)));
            }
        }
        if !due_ids.is_empty() {
            due_ids.sort();
            let mut batch = Vec::with_capacity(due_ids.len());
            for id in due_ids {
                if let Some(pending) = state.pending_writes.remove(&id) {
                    batch.push((id, pending.level));
                }
            }
            return WorkerAction::Writes(batch);
        }

        // 2. Check for a ready refresh request.
        if state.refresh_requested {
            match state.refresh_not_before {
                Some(not_before) if not_before > now => {
                    next_wake = Some(next_wake.map_or(not_before, |cur| cur.min(not_before)));
                }
                _ => {
                    state.refresh_requested = false;
                    let force = state.refresh_force;
                    state.refresh_force = false;
                    state.refresh_not_before = None;
                    let callbacks = std::mem::take(&mut state.on_complete);
                    return WorkerAction::Refresh { force, callbacks };
                }
            }
        }

        // 3. Sleep until either a deadline expires or new work arrives.
        if let Some(deadline) = next_wake {
            let wait_for = deadline.saturating_duration_since(Instant::now());
            if !wait_for.is_zero() {
                let (guard, _) = shared
                    .wake
                    .wait_timeout(state, wait_for)
                    .unwrap_or_else(PoisonError::into_inner);
                state = guard;
            }
        } else {
            state = shared
                .wake
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

fn apply_echo_suppression(
    fresh: &mut [MonitorBrightness],
    state: &ControllerState,
    force: bool,
    now: Instant,
    echo_window: Duration,
) {
    for mon in fresh.iter_mut().filter(|m| m.is_supported()) {
        // Always preserve an actively queued (not-yet-flushed) optimistic level.
        if let Some(pending) = state.pending_writes.get(&mon.id) {
            mon.level = pending.level;
            continue;
        }
        if force {
            continue;
        }
        let recently_written = state
            .last_write_at
            .get(&mon.id)
            .is_some_and(|&written_at| now.saturating_duration_since(written_at) < echo_window);
        if recently_written
            && let Some(existing) = state
                .snapshot
                .monitors
                .iter()
                .find(|m| m.id.eq_ignore_ascii_case(&mon.id) && m.is_supported())
        {
            mon.level = existing.level;
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/brightness_tests.rs"]
mod tests;
