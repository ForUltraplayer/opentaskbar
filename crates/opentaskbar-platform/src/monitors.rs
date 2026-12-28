//! Display enumeration, fullscreen/restore detection, and screen-capture
//! overlay probes shared by the dock, flyouts, and menus.
//!
//! Extracted from the app crate's platform::win32 glue so the gpui-free UI
//! crate can cover its monitors without depending on the whole app-local
//! Win32 bridge.
// Legacy Win32 FFI glue; new code must satisfy the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::unwrap_used)]
#![allow(
    clippy::borrow_as_ptr,
    clippy::ref_as_ptr,
    clippy::ptr_cast_constness,
    clippy::inline_always,
    clippy::large_stack_arrays,
    clippy::unchecked_time_subtraction
)]

use std::cell::{Cell, RefCell};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use opentaskbar_core::dynamic_island::{
    INDEPENDENT_PLACEMENT_PREFIX, WidgetPlacementTarget, encode_widget_placement_targets,
    widget_placement_targets,
};
use opentaskbar_core::settings::{DockSettings, MonitorDockMode};

use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW,
    GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOTOWNER, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClassNameW,
    GetClientRect, GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, WS_CAPTION, WS_EX_APPWINDOW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_THICKFRAME,
};
use windows_sys::core::BOOL;

use crate::win32_helpers::primary_screen_px;

/// `MONITORINFOF_PRIMARY` flag (kept local; windows-sys does not export it).
const MONITORINFOF_PRIMARY: u32 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    pub handle: usize,
    pub device_name: String,
    pub stable_id: Option<String>,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub dpi_scale: f32,
    pub is_primary: bool,
}

impl MonitorInfo {
    /// Identifier for persistent per-display settings. GDI device names are
    /// only a fallback when Windows cannot identify the physical monitor.
    pub fn settings_id(&self) -> &str {
        self.stable_id.as_deref().unwrap_or(&self.device_name)
    }

    pub fn width(&self) -> i32 {
        (self.right - self.left).max(1)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(1)
    }

    pub fn display_label(&self) -> String {
        let short = self.device_name.trim_start_matches(r"\\.\").trim();
        if short.is_empty() {
            "Display".to_owned()
        } else {
            short.to_owned()
        }
    }
}

use crate::win32_helpers::wide;

/// Pure Win32->`MonitorInfo` conversion shared by `EnumDisplayMonitors` and the
/// single-monitor fallback. Kept side-effect free so signed virtual-desktop
/// origins and DPI scaling can be tested without a live display.
fn monitor_from_raw(
    handle: usize,
    device_name: String,
    rect: (i32, i32, i32, i32),
    dpi_x: u32,
    is_primary: bool,
) -> MonitorInfo {
    let (left, top, right, bottom) = rect;
    let dpi_scale = if dpi_x == 0 { 1.0 } else { dpi_x as f32 / 96.0 };
    MonitorInfo {
        handle,
        device_name,
        stable_id: None,
        left,
        top,
        right,
        bottom,
        dpi_scale,
        is_primary,
    }
}

/// Primary monitor first; the fallback entry is already primary when present.
fn order_monitors(mut monitors: Vec<MonitorInfo>) -> Vec<MonitorInfo> {
    monitors.sort_by_key(|monitor| !monitor.is_primary);
    monitors
}

/// A changed handle also invalidates monitor filters even if the bounds match.
/// A temporarily missing CCD identity alone does not invalidate the layout.
#[must_use]
pub fn same_display_topology(a: &[MonitorInfo], b: &[MonitorInfo]) -> bool {
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    let compatible = |x: &MonitorInfo, y: &MonitorInfo| {
        x.handle != 0
            && x.handle == y.handle
            && x.device_name.eq_ignore_ascii_case(&y.device_name)
            && (x.left, x.top, x.right, x.bottom) == (y.left, y.top, y.right, y.bottom)
            && x.dpi_scale.to_bits() == y.dpi_scale.to_bits()
            && x.is_primary == y.is_primary
            && match (x.stable_id.as_deref(), y.stable_id.as_deref()) {
                (Some(old), Some(new)) => old.eq_ignore_ascii_case(new),
                // Bind saved per-display settings once CCD recovers. A
                // temporary loss of identity alone must not rebuild the dock.
                (None, Some(_)) => false,
                _ => true,
            }
    };
    // A handle identifies exactly one display on each side, independent of
    // enumeration order. Reject duplicate handles without a scratch vector.
    a.iter().enumerate().all(|(index, x)| {
        !a[..index]
            .iter()
            .any(|previous| previous.handle == x.handle)
            && b.iter().any(|y| compatible(x, y))
    })
}

#[derive(Default)]
struct MonitorTarget {
    friendly_name: String,
    device_path: String,
}

/// Queries Windows CCD (`QueryDisplayConfig`) for active monitors' EDID friendly names,
/// keyed by lowercased GDI device name (e.g. `\\.\display1` -> `"DELL U2723QE"`).
/// Returns an empty map if Windows reports no active friendly names; callers fall back
/// to `MonitorInfo::display_label()`.
pub fn friendly_monitor_names() -> std::collections::HashMap<String, String> {
    monitor_targets()
        .into_iter()
        .filter_map(|(name, targets)| {
            targets
                .into_iter()
                .find(|target| !target.friendly_name.is_empty())
                .map(|target| (name, target.friendly_name))
        })
        .collect()
}

fn monitor_targets() -> std::collections::HashMap<String, Vec<MonitorTarget>> {
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
        QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };

    let mut names: std::collections::HashMap<String, Vec<MonitorTarget>> =
        std::collections::HashMap::new();
    let mut path_count = 0u32;
    let mut mode_count = 0u32;
    // SAFETY: out-pointers are valid stack locals.
    let status = unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
    };
    if status.0 != 0 || path_count == 0 {
        return names;
    }

    let mut query_attempts = 0u8;
    let (paths, path_count) = loop {
        query_attempts += 1;
        let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> =
            vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> =
            vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        // SAFETY: buffers match the sizes returned by `GetDisplayConfigBufferSizes`.
        let status = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if status == windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER && query_attempts < 3 {
            // The topology changed between the size query and the data query.
            // Re-read both sizes rather than returning an empty identity map.
            // SAFETY: out-pointers are valid stack locals.
            let resized = unsafe {
                GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            };
            if resized.0 != 0 || path_count == 0 {
                return names;
            }
            continue;
        }
        if status.0 != 0 {
            return names;
        }
        break (paths, path_count);
    };

    for path in paths.iter().take(path_count as usize) {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        source.header.adapterId = path.sourceInfo.adapterId;
        source.header.id = path.sourceInfo.id;
        // SAFETY: `source.header` is initialized with the matching struct size and type.
        if unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } != 0 {
            continue;
        }
        let src_end = source
            .viewGdiDeviceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(source.viewGdiDeviceName.len());
        let gdi_name = String::from_utf16_lossy(&source.viewGdiDeviceName[..src_end]);
        let gdi_key = gdi_name.trim().to_ascii_lowercase();
        if gdi_key.is_empty() {
            continue;
        }

        let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
        target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
        target.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
        target.header.adapterId = path.targetInfo.adapterId;
        target.header.id = path.targetInfo.id;
        // SAFETY: `target.header` is initialized with the matching struct size and type.
        if unsafe { DisplayConfigGetDeviceInfo(&mut target.header) } != 0 {
            continue;
        }
        let tgt_end = target
            .monitorFriendlyDeviceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(target.monitorFriendlyDeviceName.len());
        let friendly = String::from_utf16_lossy(&target.monitorFriendlyDeviceName[..tgt_end])
            .trim()
            .to_owned();
        let path_end = target
            .monitorDevicePath
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(target.monitorDevicePath.len());
        let device_path = String::from_utf16_lossy(&target.monitorDevicePath[..path_end]);
        names.entry(gdi_key).or_default().push(MonitorTarget {
            friendly_name: friendly,
            device_path,
        });
    }

    names
}

/// Enumerates monitors for persistent settings at startup or topology changes.
/// A mirrored GDI source with multiple physical targets has no unique monitor ID.
pub fn enumerate_display_monitors() -> Vec<MonitorInfo> {
    let mut monitors = enumerate_monitors();
    let targets = monitor_targets();
    let target_paths: Vec<String> = targets
        .values()
        .flatten()
        .map(|target| target.device_path.to_ascii_lowercase())
        .collect();
    let stable_ids = stable_monitor_ids(&target_paths);
    for monitor in &mut monitors {
        if let Some(entries) = targets.get(&monitor.device_name.to_ascii_lowercase())
            && let [entry] = entries.as_slice()
        {
            monitor.stable_id = stable_ids
                .get(&entry.device_path.to_ascii_lowercase())
                .cloned();
        }
    }
    // Never assign a supposedly unique ID to multiple independent desktop views.
    let mut counts = std::collections::HashMap::new();
    for id in monitors
        .iter()
        .filter_map(|monitor| monitor.stable_id.as_ref())
    {
        *counts.entry(id.clone()).or_insert(0usize) += 1;
    }
    for monitor in &mut monitors {
        if monitor
            .stable_id
            .as_ref()
            .is_some_and(|id| counts.get(id) != Some(&1))
        {
            monitor.stable_id = None;
        }
    }
    monitors
}

/// Device-interface path -> stable monitor ID, resolved through WinRT once per
/// path and kept for the session. A stable ID belongs to the physical monitor's
/// device path, so an entry stays valid across topology changes; a path whose
/// query failed is absent and retried by the next enumeration.
static STABLE_MONITOR_IDS: LazyLock<Mutex<std::collections::HashMap<String, String>>> =
    LazyLock::new(Mutex::default);

/// Returns cached stable IDs, resolving only when a requested path is unknown.
fn stable_monitor_ids(device_paths: &[String]) -> std::collections::HashMap<String, String> {
    let mut cache = STABLE_MONITOR_IDS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    cached_stable_ids(&mut cache, device_paths, query_stable_monitor_ids)
}

/// Cache policy for [`stable_monitor_ids`]: a fully cached request runs no
/// query; otherwise the resolver runs once and its results are merged.
fn cached_stable_ids(
    cache: &mut std::collections::HashMap<String, String>,
    device_paths: &[String],
    resolve: impl FnOnce() -> std::collections::HashMap<String, String>,
) -> std::collections::HashMap<String, String> {
    if !device_paths.is_empty() && device_paths.iter().all(|path| cache.contains_key(path)) {
        return cache.clone();
    }
    cache.extend(resolve());
    cache.clone()
}

fn query_stable_monitor_ids() -> std::collections::HashMap<String, String> {
    use windows::Devices::Display::Core::{
        DisplayManager, DisplayManagerOptions, IDisplayManagerStatics,
    };
    use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
    use windows::core::{Interface, Type, factory};

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: balances this thread's successful RoInitialize.
            unsafe { RoUninitialize() };
        }
    }

    // SAFETY: both owning UI threads use STA. The guard balances successful initialization.
    if unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.is_err() {
        return std::collections::HashMap::new();
    }
    let _apartment = Apartment;
    // DisplayManager::Create caches its activation factory for the process lifetime.
    // RoUninitialize can unload DispBroker.dll between calls (e.g. before GPUI starts),
    // leaving that cached factory unusable. Acquire and release a fresh factory in
    // the current apartment instead.
    let Ok(factory) = factory::<DisplayManager, IDisplayManagerStatics>() else {
        return std::collections::HashMap::new();
    };
    // SAFETY: the factory is alive in the initialized apartment, and the out pointer
    // matches the generated IDisplayManagerStatics::Create ABI.
    let manager: windows::core::Result<DisplayManager> = unsafe {
        let mut result = std::ptr::null_mut();
        (Interface::vtable(&factory).Create)(
            Interface::as_raw(&factory),
            DisplayManagerOptions::None,
            &mut result,
        )
        .and_then(|| Type::from_abi(result))
    };
    let Ok(manager) = manager else {
        return std::collections::HashMap::new();
    };
    let Ok(targets) = manager.GetCurrentTargets() else {
        return std::collections::HashMap::new();
    };
    let mut ids = std::collections::HashMap::new();
    for index in 0..targets.Size().unwrap_or(0) {
        let Ok(target) = targets.GetAt(index) else {
            continue;
        };
        if !target.IsConnected().unwrap_or(false) {
            continue;
        }
        let (Ok(path), Ok(id)) = (target.DeviceInterfacePath(), target.StableMonitorId()) else {
            continue;
        };
        let path = path.to_string_lossy().to_ascii_lowercase();
        let id = id.to_string_lossy();
        if !path.is_empty() && !id.is_empty() {
            // Encode the opaque identifier without changing its case or introducing
            // placement delimiters. This also keeps the existing case-insensitive lookups safe.
            let mut encoded = String::from("monitor-");
            for byte in id.bytes() {
                use std::fmt::Write;
                let _ = write!(encoded, "{byte:02x}");
            }
            if encoded.len() <= 512 {
                ids.insert(path, encoded);
            }
        }
    }
    ids
}

/// Enumerates all active monitors with signed physical coordinates and per-monitor DPI.
/// Primary monitor is always placed first; supports negative coordinates (left-of-primary monitors).
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn enum_cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        // SAFETY: `lparam` points to `Vec<MonitorInfo>` alive for the duration of `EnumDisplayMonitors`.
        unsafe {
            let list = &mut *(lparam as *mut Vec<MonitorInfo>);
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(hmon, (&mut info as *mut MONITORINFOEXW).cast()) != 0 {
                let mut dpi_x = 96u32;
                let mut dpi_y = 96u32;
                let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
                let end = info
                    .szDevice
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(info.szDevice.len());
                let device_name = String::from_utf16_lossy(&info.szDevice[..end]);
                list.push(monitor_from_raw(
                    hmon as usize,
                    device_name,
                    (
                        info.monitorInfo.rcMonitor.left,
                        info.monitorInfo.rcMonitor.top,
                        info.monitorInfo.rcMonitor.right,
                        info.monitorInfo.rcMonitor.bottom,
                    ),
                    dpi_x,
                    (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0,
                ));
            }
            1
        }
    }

    let mut monitors: Vec<MonitorInfo> = Vec::with_capacity(4);
    // SAFETY: synchronous Win32 monitor enumeration.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_cb),
            (&mut monitors as *mut Vec<MonitorInfo>) as LPARAM,
        );
    }
    if monitors.is_empty() {
        let (w, h) = primary_screen_px();
        monitors.push(monitor_from_raw(
            0,
            r"\\.\DISPLAY1".to_owned(),
            (0, 0, w, h),
            96,
            true,
        ));
    }
    order_monitors(monitors)
}

pub fn monitor_refresh_hz(device_name: &str) -> u32 {
    if device_name.is_empty() {
        return 60;
    }
    let name_w = wide(device_name);
    let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
    dm.dmSize = size_of::<DEVMODEW>() as u16;
    let ok = unsafe { EnumDisplaySettingsW(name_w.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) };
    if ok != 0 && dm.dmDisplayFrequency > 1 {
        dm.dmDisplayFrequency.max(15)
    } else {
        60
    }
}

pub fn max_connected_refresh_hz() -> u32 {
    enumerate_monitors()
        .iter()
        .map(|m| monitor_refresh_hz(&m.device_name))
        .max()
        .unwrap_or(60)
        .max(15)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForegroundProbe {
    OwnProcess,
    DesktopOrEmpty,
    Window(usize),
}

#[must_use]
pub fn is_desktop_or_shell_window_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

#[must_use]
pub fn classify_foreground_window(
    hwnd: usize,
    is_own_process: bool,
    class_name: Option<&str>,
) -> ForegroundProbe {
    if hwnd == 0 {
        return ForegroundProbe::DesktopOrEmpty;
    }
    if is_own_process {
        return ForegroundProbe::OwnProcess;
    }
    if class_name.is_some_and(is_desktop_or_shell_window_class) {
        return ForegroundProbe::DesktopOrEmpty;
    }
    ForegroundProbe::Window(hwnd)
}

fn read_window_class_name(hwnd: HWND) -> Option<String> {
    let mut cls = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32) };
    if len > 0 {
        Some(String::from_utf16_lossy(&cls[..len as usize]))
    } else {
        None
    }
}

pub fn try_get_foreground_application_window() -> ForegroundProbe {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return ForegroundProbe::DesktopOrEmpty;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        if pid == GetCurrentProcessId() {
            return ForegroundProbe::OwnProcess;
        }
        let root = GetAncestor(fg, GA_ROOTOWNER);
        let resolved = if !root.is_null() { root } else { fg };
        if IsWindowVisible(resolved) == 0 || IsIconic(resolved) != 0 {
            return ForegroundProbe::DesktopOrEmpty;
        }
        let mut cloaked_val: u32 = 0;
        let cloaked = DwmGetWindowAttribute(
            resolved,
            DWMWA_CLOAKED as u32,
            (&mut cloaked_val as *mut u32).cast(),
            size_of::<u32>() as u32,
        ) == 0
            && cloaked_val != 0;
        if cloaked {
            return ForegroundProbe::DesktopOrEmpty;
        }
        let fg_class = read_window_class_name(fg);
        if fg_class
            .as_deref()
            .is_some_and(is_desktop_or_shell_window_class)
        {
            return ForegroundProbe::DesktopOrEmpty;
        }
        let resolved_class = if resolved == fg {
            fg_class
        } else {
            read_window_class_name(resolved)
        };
        classify_foreground_window(resolved as usize, false, resolved_class.as_deref())
    }
}

pub fn is_window_on_monitor(hwnd_val: usize, monitor_handle: usize) -> bool {
    if hwnd_val == 0 || monitor_handle == 0 {
        return false;
    }
    unsafe {
        let hmon = MonitorFromWindow(hwnd_val as HWND, MONITOR_DEFAULTTONEAREST);
        (hmon as usize) == monitor_handle
    }
}

fn rect_covers_monitor_exact(rect: (i32, i32, i32, i32), monitor: &MonitorInfo) -> bool {
    let (left, top, right, bottom) = rect;
    right > left
        && bottom > top
        && left <= monitor.left
        && top <= monitor.top
        && right >= monitor.right
        && bottom >= monitor.bottom
}

/// Pure fullscreen eligibility check: skips cloaked windows (other virtual desktops /
/// hidden UWP shells) and excludes normal captioned or maximized resizable windows
/// (`WS_CAPTION`, or `IsZoomed` with `WS_THICKFRAME`/`WS_CAPTION`) that naturally match
/// `rcMonitor` whenever auto-hide removes the AppBar work-area reservation.
///
/// Games that implement borderless fullscreen by keeping `WS_CAPTION` (without
/// `WS_THICKFRAME` or `IsZoomed`) and pushing the title bar off-screen still qualify
/// when their screen-space `client_rect` covers the entire monitor.
pub fn is_borderless_fullscreen_candidate(
    style: u32,
    is_zoomed: bool,
    cloaked: bool,
    rect: (i32, i32, i32, i32),
    client_rect: Option<(i32, i32, i32, i32)>,
    monitor: &MonitorInfo,
) -> bool {
    if cloaked {
        return false;
    }
    let has_caption = (style & WS_CAPTION) == WS_CAPTION;
    let has_thickframe = (style & WS_THICKFRAME) != 0;
    if has_caption {
        if is_zoomed || has_thickframe {
            return false;
        }
        return client_rect.is_some_and(|client| rect_covers_monitor_exact(client, monitor));
    }
    if is_zoomed && has_thickframe {
        return false;
    }
    rect_covers_monitor_exact(rect, monitor)
}

/// Whether a window takes part in the fullscreen walk: it must own a taskbar
/// button and receive input. `WS_EX_LAYERED` with `WS_EX_TRANSPARENT` passes every
/// click to the window below, so such an overlay is never the app in use and must
/// neither count as fullscreen nor hide the window it floats over from the walk.
/// `WS_EX_TRANSPARENT` alone only changes paint order, and a game may use
/// `WS_EX_LAYERED` alone, so neither flag excludes a window by itself.
#[must_use]
pub(crate) const fn joins_fullscreen_scan(ex_style: u32, owned: bool) -> bool {
    const CLICK_THROUGH: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT;
    if ex_style & CLICK_THROUGH == CLICK_THROUGH {
        return false;
    }
    let app_window = (ex_style & WS_EX_APPWINDOW) != 0;
    if owned {
        return app_window;
    }
    ((ex_style & WS_EX_NOACTIVATE) == 0 || app_window) && (ex_style & WS_EX_TOOLWINDOW) == 0
}

/// One step of the top-down z-order walk in [`is_any_fullscreen_on_monitor`] over
/// the monitor's application windows: `Some(true)` when the window is fullscreen,
/// `Some(false)` when a normal window sits above any fullscreen one (the user
/// switched away from a game that keeps running), and `None` to keep walking
/// past a non-fullscreen always-on-top window that floats over everything.
pub fn fullscreen_scan_verdict(fullscreen: bool, topmost: bool) -> Option<bool> {
    if fullscreen {
        Some(true)
    } else if topmost {
        None
    } else {
        Some(false)
    }
}

/// The dock hides for a fullscreen app only while that app owns the foreground.
/// A game or video left running behind another window (or on the desktop) must
/// not keep the dock hidden: switching away should bring it back. A screen-capture
/// overlay (`Win+Shift+S`, Snipping Tool) taking the foreground is not switching
/// away: it floats over the fullscreen app, so the dock stays hidden like the
/// native taskbar instead of popping up inside the capture.
#[must_use]
pub(crate) const fn fullscreen_suppresses_dock(
    fullscreen_pid: u32,
    foreground_pid: u32,
    foreground_is_screen_capture: bool,
) -> bool {
    fullscreen_pid != 0
        && foreground_pid != 0
        && (foreground_pid == fullscreen_pid || foreground_is_screen_capture)
}

/// Per-monitor result of one top-down z-order walk: `(monitor handle, pid)` where
/// `pid` owns the fullscreen window topping that monitor, or 0 when a normal
/// window sits above any fullscreen one. Monitors without an entry hold no
/// eligible application window.
pub(crate) type FullscreenTops = Vec<(usize, u32)>;

/// Records one eligible window of the single-pass walk. Only the first decisive
/// window of each monitor counts, exactly as the per-monitor walk stopped there;
/// a non-fullscreen always-on-top window leaves the monitor undecided.
pub fn record_fullscreen_step(
    tops: &mut FullscreenTops,
    monitor: usize,
    fullscreen: bool,
    topmost: bool,
    pid: u32,
) {
    if tops.iter().any(|&(handle, _)| handle == monitor) {
        return;
    }
    if let Some(found) = fullscreen_scan_verdict(fullscreen, topmost) {
        tops.push((monitor, if found { pid } else { 0 }));
    }
}

/// Pid of the fullscreen window topping `monitor` in `tops`, or 0.
pub fn fullscreen_pid_on_monitor(tops: &[(usize, u32)], monitor: usize) -> u32 {
    tops.iter()
        .find(|&&(handle, _)| handle == monitor)
        .map_or(0, |&(_, pid)| pid)
}

struct FullscreenWindowProbe {
    nearest: usize,
    style: u32,
    is_zoomed: bool,
    cloaked: bool,
    rect: (i32, i32, i32, i32),
    client_rect: Option<(i32, i32, i32, i32)>,
    topmost: bool,
    pid: u32,
}

/// Evaluates one window rectangle against every unresolved monitor it covers
/// (or its nearest monitor when it does not fully cover any monitor) so a
/// borderless fullscreen window spanning two displays hides both docks.
fn record_window_fullscreen_steps(
    tops: &mut FullscreenTops,
    monitors: &[MonitorInfo],
    window: &FullscreenWindowProbe,
) {
    let mut matched_any = false;
    for monitor in monitors {
        if tops.iter().any(|&(handle, _)| handle == monitor.handle) {
            continue;
        }
        if !rect_covers_monitor_exact(window.rect, monitor) {
            continue;
        }
        matched_any = true;
        let fullscreen = is_borderless_fullscreen_candidate(
            window.style,
            window.is_zoomed,
            window.cloaked,
            window.rect,
            window.client_rect,
            monitor,
        );
        record_fullscreen_step(tops, monitor.handle, fullscreen, window.topmost, window.pid);
    }
    if !matched_any
        && let Some(monitor) = monitors
            .iter()
            .find(|monitor| monitor.handle == window.nearest)
        && !tops.iter().any(|&(handle, _)| handle == window.nearest)
    {
        let fullscreen = is_borderless_fullscreen_candidate(
            window.style,
            window.is_zoomed,
            window.cloaked,
            window.rect,
            window.client_rect,
            monitor,
        );
        record_fullscreen_step(tops, window.nearest, fullscreen, window.topmost, window.pid);
    }
}

/// One `EnumWindows` pass over the z-order that resolves every monitor at once,
/// instead of one full walk per monitor.
fn scan_fullscreen_tops() -> FullscreenTops {
    struct FullscreenScan {
        own_pid: u32,
        monitors: Vec<MonitorInfo>,
        tops: FullscreenTops,
    }
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let scan = &mut *(lparam as *mut FullscreenScan);
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == scan.own_pid {
                return 1;
            }
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) as usize;
            let mut cloaked_val: u32 = 0;
            let cloaked = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&mut cloaked_val as *mut u32).cast(),
                size_of::<u32>() as u32,
            ) == 0
                && cloaked_val != 0;
            if cloaked {
                return 1;
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if !joins_fullscreen_scan(ex, !GetWindow(hwnd, GW_OWNER).is_null()) {
                return 1;
            }
            let mut cls = [0u16; 64];
            let len = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32);
            if len > 0 {
                let name = &cls[..len as usize];
                if [
                    "Progman",
                    "WorkerW",
                    "Shell_TrayWnd",
                    "Shell_SecondaryTrayWnd",
                    "Windows.UI.Core.CoreWindow",
                ]
                .iter()
                .any(|shell| name.iter().copied().eq(shell.encode_utf16()))
                {
                    return 1;
                }
            }
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let is_zoomed = IsZoomed(hwnd) != 0;
            let mut rc: RECT = std::mem::zeroed();
            let hr = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut rc as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            );
            if hr != 0 && GetWindowRect(hwnd, &mut rc) == 0 {
                return 1;
            }
            let client_rect =
                if (style & WS_CAPTION) == WS_CAPTION && !is_zoomed && (style & WS_THICKFRAME) == 0
                {
                    let mut client: RECT = std::mem::zeroed();
                    if GetClientRect(hwnd, &mut client) != 0
                        && client.right > client.left
                        && client.bottom > client.top
                    {
                        let mut top_left = POINT {
                            x: client.left,
                            y: client.top,
                        };
                        let mut bottom_right = POINT {
                            x: client.right,
                            y: client.bottom,
                        };
                        if ClientToScreen(hwnd, &mut top_left) != 0
                            && ClientToScreen(hwnd, &mut bottom_right) != 0
                        {
                            Some((top_left.x, top_left.y, bottom_right.x, bottom_right.y))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
            record_window_fullscreen_steps(
                &mut scan.tops,
                &scan.monitors,
                &FullscreenWindowProbe {
                    nearest: hmon,
                    style,
                    is_zoomed,
                    cloaked,
                    rect: (rc.left, rc.top, rc.right, rc.bottom),
                    client_rect,
                    topmost: (ex & WS_EX_TOPMOST) != 0,
                    pid,
                },
            );
            // Every monitor resolved: the rest of the z-order cannot change anything.
            if scan.tops.len() >= scan.monitors.len() {
                0
            } else {
                1
            }
        }
    }

    let monitors = enumerate_monitors();
    if monitors.is_empty() {
        return Vec::new();
    }
    let monitor_count = monitors.len();
    let mut scan = FullscreenScan {
        own_pid: unsafe { GetCurrentProcessId() },
        monitors,
        tops: Vec::with_capacity(monitor_count),
    };
    unsafe {
        EnumWindows(Some(enum_cb), (&mut scan as *mut FullscreenScan) as LPARAM);
    }
    scan.tops
}

/// Applies the per-monitor z-order result to a fullscreen pid found by the walk.
///
/// The walk already stops at the first eligible application window for each
/// monitor. A normal window above a fullscreen candidate therefore records pid
/// zero, so the scan's pid is the authority instead of a global foreground-PID
/// comparison. The scan excludes this process (including its Alt+Tab surface)
/// and capture overlays are handled by the same topmost-window walk, so no
/// additional foreground query is needed here.
fn fullscreen_pid_suppresses_dock(_monitor: usize, found_pid: u32) -> bool {
    // Reuse the pure policy helper while treating the scan's decisive pid as
    // the foreground identity. This keeps its zero-PID guard and its existing
    // unit-test contract without reintroducing a cross-monitor foreground gate.
    fullscreen_suppresses_dock(found_pid, found_pid, false)
}

/// True when the top-most eligible application window on `monitor` is fullscreen.
/// Always runs a fresh walk; UI-thread callers use
/// [`is_any_fullscreen_on_monitor_cached`].
pub fn is_any_fullscreen_on_monitor(monitor: &MonitorInfo) -> bool {
    if monitor.handle == 0 {
        return false;
    }
    fullscreen_pid_suppresses_dock(
        monitor.handle,
        fullscreen_pid_on_monitor(&scan_fullscreen_tops(), monitor.handle),
    )
}

/// How long one single-pass fullscreen walk answers every dock and the Dynamic
/// Island on the UI thread when no window-set change invalidates it. Window
/// create/show/hide/reorder and desktop switches bump
/// [`opentaskbar_shell::window_events`], so this fallback only covers events
/// the shell does not deliver.
pub(crate) const FULLSCREEN_SCAN_FALLBACK_TTL: Duration = Duration::from_secs(5);

/// The last single-pass fullscreen walk, shared by every caller on one thread.
#[derive(Default)]
pub struct FullscreenScanCache {
    taken: Option<Instant>,
    tops: FullscreenTops,
    generation: u64,
}

impl FullscreenScanCache {
    /// Returns the cached per-monitor tops, re-running `scan` when `force` is set,
    /// the shell reported a window-set change (`generation`), or the cached walk
    /// is older than [`FULLSCREEN_SCAN_FALLBACK_TTL`].
    pub fn tops_with(
        &mut self,
        now: Instant,
        force: bool,
        generation: u64,
        scan: impl FnOnce() -> FullscreenTops,
    ) -> &[(usize, u32)] {
        let stale = force
            || self.generation != generation
            || self.taken.is_none_or(|taken| {
                now.saturating_duration_since(taken) >= FULLSCREEN_SCAN_FALLBACK_TTL
            });
        if stale {
            self.tops = scan();
            self.taken = Some(now);
            self.generation = generation;
        }
        &self.tops
    }
}

thread_local! {
    static FULLSCREEN_SCAN_CACHE: RefCell<FullscreenScanCache> =
        RefCell::new(FullscreenScanCache::default());
}

/// [`is_any_fullscreen_on_monitor`] answered from one walk shared by every
/// monitor's dock and the Dynamic Island for up to 1 s. `force_rescan` refreshes
/// the shared walk first (explicit rechecks after a fullscreen change notice).
/// The per-monitor z-order walk is refreshed when forced or stale.
pub fn is_any_fullscreen_on_monitor_cached(monitor: &MonitorInfo, force_rescan: bool) -> bool {
    if monitor.handle == 0 {
        return false;
    }
    let found_pid = FULLSCREEN_SCAN_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        fullscreen_pid_on_monitor(
            cache.tops_with(
                Instant::now(),
                force_rescan,
                opentaskbar_shell::window_events::generation(),
                scan_fullscreen_tops,
            ),
            monitor.handle,
        )
    });
    fullscreen_pid_suppresses_dock(monitor.handle, found_pid)
}

/// True when `exe_path` belongs to the Windows screen-capture **overlay** host
/// (`ScreenClippingHost.exe` for `Win+Shift+S`).
///
/// `SnippingTool.exe` and `ScreenSketch.exe` are the capture applications, not
/// their overlay surface. After a capture their editor window stays in the
/// foreground; matching the process name would keep Dock menus, flyouts and
/// island input in capture mode after the screenshot is finished. Their
/// overlays continue to match through [`is_topmost_fullscreen_overlay`].
#[must_use]
pub fn is_screen_capture_exe(exe_path: &str) -> bool {
    let file = exe_path.rsplit(['\\', '/']).next().unwrap_or(exe_path);
    file.eq_ignore_ascii_case("ScreenClippingHost.exe")
}

/// True when a foreground window is a topmost borderless overlay covering `monitor`
/// (e.g. Windows 11 Snipping Tool capture surface, ShareX, Lightshot, Greenshot,
/// Flameshot, Snipaste). Kept separate from `is_any_fullscreen_on_monitor` so
/// `WS_EX_TOOLWINDOW` capture overlays are detected without hiding Dynamic Island
/// from screenshots.
#[must_use]
pub fn is_topmost_fullscreen_overlay(
    style: u32,
    ex_style: u32,
    cloaked: bool,
    rect: (i32, i32, i32, i32),
    monitor: &MonitorInfo,
) -> bool {
    if cloaked
        || (ex_style & WS_EX_TOPMOST) == 0
        || (ex_style & WS_EX_TRANSPARENT) != 0
        || (style & WS_CAPTION) != 0
    {
        return false;
    }
    rect_covers_monitor(rect, monitor)
}

fn rect_covers_monitor(rect: (i32, i32, i32, i32), monitor: &MonitorInfo) -> bool {
    let tol = 4;
    rect.0 <= monitor.left + tol
        && rect.1 <= monitor.top + tol
        && rect.2 >= monitor.right - tol
        && rect.3 >= monitor.bottom - tol
}

/// True for the capture surface Snipping Tool draws in its own process on newer
/// Windows builds (`Win+Shift+S`): a topmost window covering `monitor` that keeps a
/// caption style, so [`is_topmost_fullscreen_overlay`] alone misses it. Only that
/// window counts; the editor left in the foreground after a capture is neither
/// topmost nor monitor-sized, so menus and flyouts leave capture mode with it.
#[must_use]
pub fn is_capture_app_overlay(
    exe_path: &str,
    ex_style: u32,
    cloaked: bool,
    rect: (i32, i32, i32, i32),
    monitor: &MonitorInfo,
) -> bool {
    let file = exe_path.rsplit(['\\', '/']).next().unwrap_or(exe_path);
    (file.eq_ignore_ascii_case("SnippingTool.exe") || file.eq_ignore_ascii_case("ScreenSketch.exe"))
        && !cloaked
        && (ex_style & WS_EX_TOPMOST) != 0
        && (ex_style & WS_EX_TRANSPARENT) == 0
        && rect_covers_monitor(rect, monitor)
}

/// Full image path of `pid`, if the process can be queried.
fn process_image_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION` is read-only and
    // the returned handle is closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(handle);
        (ok && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn pid_is_screen_capture_exe(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    thread_local! {
        static LAST_CAPTURE_PID: std::cell::Cell<(u32, bool)> = const { std::cell::Cell::new((0, false)) };
    }
    if let Some(cached) = LAST_CAPTURE_PID.with(|cell| {
        let (last_pid, is_cap) = cell.get();
        (last_pid == pid).then_some(is_cap)
    }) {
        return cached;
    }
    let is_cap = process_image_path(pid).is_some_and(|path| is_screen_capture_exe(&path));
    LAST_CAPTURE_PID.with(|cell| cell.set((pid, is_cap)));
    is_cap
}

thread_local! {
    /// `(foreground HWND, monitor handle, result)` of the last capture probe.
    ///
    /// The island polls `is_screen_capture_overlay_active` on every visibility
    /// tick and `WM_NCHITTEST`. Both the process query and `DwmGetWindowAttribute`
    /// are synchronous cross-process calls; while Windows is busy compositing a
    /// capture overlay they can stall the dock UI thread. The probe is pure for
    /// an unchanged foreground window on the same monitor, so cache the answer
    /// and recompute only when either key changes.
    static CAPTURE_OVERLAY_CACHE: Cell<(usize, usize, bool)> = const { Cell::new((0, 0, false)) };
}

/// True while a screen-capture overlay (`Win+Shift+S` / Snipping Tool or a topmost
/// borderless fullscreen capture overlay) owns the foreground on `monitor`.
/// Dynamic Island uses this to enable `WS_EX_TRANSPARENT` click-through while
/// staying visible so the user can still capture it in screenshots.
pub fn is_screen_capture_overlay_active(monitor: &MonitorInfo) -> bool {
    if monitor.handle == 0 {
        return false;
    }
    // SAFETY: read-only foreground query.
    let hwnd = unsafe { GetForegroundWindow() } as usize;
    CAPTURE_OVERLAY_CACHE.with(|cache| {
        let (cached_hwnd, cached_monitor, cached_result) = cache.get();
        if cached_hwnd == hwnd && cached_monitor == monitor.handle {
            return cached_result;
        }
        let result = capture_overlay_active(hwnd, monitor);
        cache.set((hwnd, monitor.handle, result));
        result
    })
}

fn capture_overlay_active(hwnd_val: usize, monitor: &MonitorInfo) -> bool {
    if hwnd_val == 0 {
        return false;
    }
    let hwnd = hwnd_val as HWND;
    // SAFETY: read-only Win32 queries on the current foreground HWND.
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }
        let mut cloaked_val: u32 = 0;
        let cloaked = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked_val as *mut u32).cast(),
            size_of::<u32>() as u32,
        ) == 0
            && cloaked_val != 0;
        if cloaked {
            return false;
        }
        let mut cls = [0u16; 64];
        let len = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32);
        if len > 0 {
            let name = String::from_utf16_lossy(&cls[..len as usize]);
            if matches!(
                name.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return false;
            }
        }
        if pid_is_screen_capture_exe(pid) {
            return true;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let mut rc: RECT = std::mem::zeroed();
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&mut rc as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        );
        if hr != 0 && GetWindowRect(hwnd, &mut rc) == 0 {
            return false;
        }
        let rect = (rc.left, rc.top, rc.right, rc.bottom);
        is_topmost_fullscreen_overlay(style, ex_style, cloaked, rect, monitor)
            || process_image_path(pid)
                .is_some_and(|path| is_capture_app_overlay(&path, ex_style, cloaked, rect, monitor))
    }
}

/// Convenience wrapper over [`is_screen_capture_overlay_active`] for callers
/// that only have the foreground HWND: resolves the monitor the foreground
/// window covers and applies the same overlay rules.
#[must_use]
pub fn is_screen_capture_overlay_active_foreground() -> bool {
    // SAFETY: read-only Win32 queries on the current foreground HWND.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return false;
    }
    let mut rc: RECT = RECT::default();
    let monitor = if unsafe { GetWindowRect(hwnd, &mut rc) } != 0 {
        monitor_for_point_px((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2)
    } else {
        monitor_for_point_px(0, 0)
    };
    is_screen_capture_overlay_active(&monitor)
}

/// Rate floor of the z-order capture scan: a reorder storm must not turn every
/// mouse move into a full enumeration.
const CAPTURE_SCAN_MIN_INTERVAL: Duration = Duration::from_millis(250);
/// Slow fallback for capture overlays that never emit the expected WinEvents.
const CAPTURE_SCAN_FALLBACK_TTL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
struct CaptureScanEntry {
    at: Instant,
    monitor: usize,
    generation: u64,
    found: bool,
}

/// Cached answer of the last z-order capture scan when it may still be reused.
///
/// The 250 ms floor is kept even when the shell reported a change, so event
/// storms stay bounded exactly like the old fixed TTL; between events the
/// answer is reused until the slow fallback expires.
fn capture_scan_cached(
    entry: Option<CaptureScanEntry>,
    now: Instant,
    monitor: usize,
    generation: u64,
) -> Option<bool> {
    let entry = entry?;
    if entry.monitor != monitor {
        return None;
    }
    let age = now.saturating_duration_since(entry.at);
    if age < CAPTURE_SCAN_MIN_INTERVAL {
        return Some(entry.found);
    }
    if entry.generation == generation && age < CAPTURE_SCAN_FALLBACK_TTL {
        return Some(entry.found);
    }
    None
}

thread_local! {
    /// Last z-order capture scan, keyed by monitor and shell change generation.
    static CAPTURE_SCAN_CACHE: std::cell::RefCell<Option<CaptureScanEntry>> =
        const { std::cell::RefCell::new(None) };
}

/// True while a screen-capture overlay covers `monitor`, whether or not it
/// currently owns the foreground. The foreground-only probe misses the drag
/// phase when the overlay never becomes the foreground window (or focus
/// returns to the app behind it), which let the topmost dock keep claiming
/// hit tests during `Win+Shift+S` selection drags. Falls back to a cached
/// (250 ms) z-order scan for a topmost monitor-covering overlay.
#[must_use]
pub fn capture_overlay_present(monitor: &MonitorInfo) -> bool {
    if is_screen_capture_overlay_active(monitor) {
        return true;
    }
    if monitor.handle == 0 {
        return false;
    }
    let now = std::time::Instant::now();
    let generation = opentaskbar_shell::window_events::generation();
    let cached = CAPTURE_SCAN_CACHE
        .with(|cache| capture_scan_cached(*cache.borrow(), now, monitor.handle, generation));
    if let Some(found) = cached {
        return found;
    }
    struct Scan {
        own_pid: u32,
        monitor: (i32, i32, i32, i32),
        monitor_handle: usize,
        found: bool,
    }
    unsafe extern "system" fn scan_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` points at the caller's live `Scan` for the whole walk.
        let scan = unsafe { &mut *(lparam as *mut Scan) };
        if scan.found {
            return 0;
        }
        // SAFETY: read-only queries on enumerated windows.
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 || pid == scan.own_pid {
                return 1;
            }
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if (ex_style & WS_EX_TOPMOST) == 0 || (ex_style & WS_EX_TRANSPARENT) != 0 {
                return 1;
            }
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if hmon as usize != scan.monitor_handle {
                return 1;
            }
            let mut cls = [0u16; 64];
            let len = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32);
            let class_name = if len > 0 {
                String::from_utf16_lossy(&cls[..len as usize])
            } else {
                String::new()
            };
            if matches!(
                class_name.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return 1;
            }
            let mut rc: RECT = std::mem::zeroed();
            let hr = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut rc as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            );
            if hr != 0 && GetWindowRect(hwnd, &mut rc) == 0 {
                return 1;
            }
            let rect = (rc.left, rc.top, rc.right, rc.bottom);
            if !rect_covers_monitor(rect, &scan_monitor(scan)) {
                return 1;
            }
            let mut cloaked_val: u32 = 0;
            let cloaked = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&mut cloaked_val as *mut u32).cast(),
                size_of::<u32>() as u32,
            ) == 0
                && cloaked_val != 0;
            if cloaked {
                return 1;
            }
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let monitor_info = scan_monitor(scan);
            // The Win11 snip surface is a topmost CoreWindow covering the
            // monitor (often with a caption style, so the borderless-overlay
            // predicate misses it); a topmost monitor-covering CoreWindow
            // that is not our own fullscreen-hidden dock is a capture
            // surface here. Ordinary fullscreen apps already hide the dock
            // through fullscreen suppression, so accepting it is harmless.
            let is_core_window_surface = class_name == "Windows.UI.Core.CoreWindow";
            let is_overlay = is_core_window_surface
                || is_topmost_fullscreen_overlay(style, ex_style, cloaked, rect, &monitor_info)
                || process_image_path(pid).is_some_and(|path| {
                    is_screen_capture_exe(&path)
                        || is_capture_app_overlay(&path, ex_style, cloaked, rect, &monitor_info)
                });
            if is_overlay {
                scan.found = true;
                return 0;
            }
            1
        }
    }
    fn scan_monitor(scan: &Scan) -> MonitorInfo {
        MonitorInfo {
            handle: scan.monitor_handle,
            device_name: String::new(),
            stable_id: None,
            left: scan.monitor.0,
            top: scan.monitor.1,
            right: scan.monitor.2,
            bottom: scan.monitor.3,
            dpi_scale: 1.0,
            is_primary: false,
        }
    }
    let mut scan = Scan {
        own_pid: unsafe { GetCurrentProcessId() },
        monitor: (monitor.left, monitor.top, monitor.right, monitor.bottom),
        monitor_handle: monitor.handle,
        found: false,
    };
    unsafe {
        EnumWindows(Some(scan_cb), (&mut scan as *mut Scan) as LPARAM);
    }
    let found = scan.found;
    CAPTURE_SCAN_CACHE.with(|cache| {
        *cache.borrow_mut() = Some(CaptureScanEntry {
            at: now,
            monitor: monitor.handle,
            generation,
            found,
        });
    });
    found
}

/// Returns the monitor containing a physical point, falling back to the primary monitor.
/// Popups must clamp against this, not `SM_CXSCREEN`/`SM_CYSCREEN`: on a monitor left of or
/// above the primary one the coordinates are negative, and primary-only clamping teleports
/// the popup to the wrong display.
pub fn monitor_for_point_px(x: i32, y: i32) -> MonitorInfo {
    let monitors = enumerate_monitors();
    monitors
        .iter()
        .find(|m| x >= m.left && x < m.right && y >= m.top && y < m.bottom)
        .cloned()
        .or_else(|| monitors.into_iter().next())
        .unwrap_or_else(|| {
            let (w, h) = primary_screen_px();
            monitor_from_raw(0, String::new(), (0, 0, w.max(1), h.max(1)), 96, true)
        })
}

pub fn monitor_matches_target(monitor: &MonitorInfo, target: &str) -> bool {
    let target_trimmed = target.trim();
    if target_trimmed.is_empty() {
        return false;
    }
    let label = monitor.display_label();
    if monitor.settings_id().eq_ignore_ascii_case(target_trimmed)
        || monitor.device_name.eq_ignore_ascii_case(target_trimmed)
        || label.eq_ignore_ascii_case(target_trimmed)
    {
        return true;
    }
    let target_short = strip_display_prefix(target_trimmed);
    !target_short.is_empty()
        && (strip_display_prefix(&monitor.device_name).eq_ignore_ascii_case(target_short)
            || label.eq_ignore_ascii_case(target_short))
}

/// Upgrades connected legacy GDI references together. Disconnected and ambiguous
/// legacy targets are retained, and a previously saved stable reference wins.
pub fn migrate_monitor_bindings(settings: &mut DockSettings, monitors: &[MonitorInfo]) -> bool {
    let stable_for = |target: &str| {
        if target.starts_with("monitor-") {
            return None;
        }
        let mut matches = monitors
            .iter()
            .filter(|monitor| monitor_matches_target(monitor, target));
        let monitor = matches.next()?;
        if matches.next().is_some()
            || monitor
                .stable_id
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(target))
        {
            return None;
        }
        monitor.stable_id.as_deref()
    };
    let mut changed = false;
    if let Some(id) = settings.target_display.as_deref().and_then(stable_for) {
        settings.target_display = Some(id.to_owned());
        changed = true;
    }
    for placement in settings.dynamic_island_placements.values_mut() {
        if placement
            .split_once(':')
            .is_some_and(|(prefix, _)| prefix.eq_ignore_ascii_case(INDEPENDENT_PLACEMENT_PREFIX))
        {
            let mut targets = widget_placement_targets(Some(placement));
            let mut targets_changed = false;
            for target in [&mut targets.dock, &mut targets.island] {
                match target {
                    WidgetPlacementTarget::Display(display) => {
                        if let Some(id) = stable_for(display) {
                            *display = id.to_owned();
                            targets_changed = true;
                        }
                    }
                    WidgetPlacementTarget::Displays(displays)
                    | WidgetPlacementTarget::AllExcept(displays) => {
                        for display in displays {
                            if let Some(id) = stable_for(display) {
                                *display = id.to_owned();
                                targets_changed = true;
                            }
                        }
                    }
                    WidgetPlacementTarget::Disabled | WidgetPlacementTarget::All => {}
                }
            }
            if targets_changed && let Some(encoded) = encode_widget_placement_targets(&targets) {
                *placement = encoded;
                changed = true;
            }
            continue;
        }
        let (prefix, target) = placement
            .split_once(':')
            .filter(|(prefix, _)| {
                prefix.eq_ignore_ascii_case("dock") || prefix.eq_ignore_ascii_case("both")
            })
            .map_or(("", placement.as_str()), |(prefix, target)| {
                (prefix, target)
            });
        if let Some(id) = stable_for(target) {
            *placement = if prefix.is_empty() {
                id.to_owned()
            } else {
                format!("{prefix}:{id}")
            };
            changed = true;
        }
    }

    let mut order_keys: Vec<_> = settings
        .dynamic_island_widget_orders
        .keys()
        .filter(|key| stable_for(key).is_some())
        .cloned()
        .collect();
    order_keys.sort();
    for key in order_keys {
        if let Some(id) = stable_for(&key)
            && let Some(order) = settings.dynamic_island_widget_orders.remove(&key)
        {
            settings
                .dynamic_island_widget_orders
                .entry(id.to_owned())
                .or_insert(order);
            changed = true;
        }
    }
    let pin_keys: Vec<_> = settings
        .monitor_dock_pins
        .keys()
        .filter(|key| stable_for(key).is_some())
        .cloned()
        .collect();
    for key in pin_keys {
        if let Some(id) = stable_for(&key)
            && let Some(pins) = settings.monitor_dock_pins.remove(&key)
        {
            settings
                .monitor_dock_pins
                .entry(id.to_owned())
                .or_insert(pins);
            changed = true;
        }
    }
    let profile_keys: Vec<_> = settings
        .monitor_dock_profiles
        .keys()
        .filter(|key| stable_for(key).is_some())
        .cloned()
        .collect();
    for key in profile_keys {
        if let Some(id) = stable_for(&key)
            && let Some(profile) = settings.monitor_dock_profiles.remove(&key)
        {
            // A saved stable profile takes precedence over a legacy GDI binding.
            if settings.monitor_dock_profile(id).is_none() {
                settings
                    .monitor_dock_profiles
                    .insert(id.to_owned(), profile);
            }
            changed = true;
        }
    }
    for field in [
        "DynamicIslandDisplayEnabled",
        "DynamicIslandCustomPositions",
        opentaskbar_core::settings::DISPLAY_DOCK_SCALE_KEY,
        opentaskbar_core::settings::DISPLAY_DOCK_HORIZONTAL_POSITION_KEY,
    ] {
        let Some(map) = settings
            .extra
            .get_mut(field)
            .and_then(serde_json::Value::as_object_mut)
        else {
            continue;
        };
        let keys: Vec<_> = map
            .keys()
            .filter(|key| stable_for(key).is_some())
            .cloned()
            .collect();
        for key in keys {
            if let Some(id) = stable_for(&key)
                && let Some(value) = map.remove(&key)
            {
                map.entry(id.to_owned()).or_insert(value);
                changed = true;
            }
        }
        if field == "DynamicIslandCustomPositions" {
            for value in map.values_mut() {
                if let Some(device) = value.get_mut("device")
                    && let Some(id) = device.as_str().and_then(stable_for)
                {
                    *device = serde_json::Value::String(id.to_owned());
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Persist migration only against a readable configuration, so a failed
/// identity query or an unreadable file cannot erase saved preferences.
/// Returns whether the file was rewritten.
pub fn migrate_saved_monitor_bindings(path: &std::path::Path, monitors: &[MonitorInfo]) -> bool {
    let result = opentaskbar_core::settings::update_settings(path, |latest| {
        let Ok(mut settings) = latest else {
            return Ok(None);
        };
        Ok(migrate_monitor_bindings(&mut settings, monitors).then_some(settings))
    });
    match result {
        Ok(written) => written.is_some(),
        Err(error) => {
            opentaskbar_core::log::warn(format!("Could not migrate monitor bindings: {error}"));
            false
        }
    }
}

/// Only acquire the settings write lock if this already-loaded snapshot has
/// migratable references. The persistence step still re-reads under the lock.
/// Returns whether the file was rewritten, so callers only reload when it was.
pub fn migrate_reloaded_monitor_bindings(
    path: &std::path::Path,
    loaded: &mut DockSettings,
    monitors: &[MonitorInfo],
) -> bool {
    if !migrate_monitor_bindings(loaded, monitors) {
        return false;
    }
    migrate_saved_monitor_bindings(path, monitors)
}

/// Resolves the index of the user's chosen main dock monitor in `all_monitors`.
/// Falls back to the Windows primary display, then index 0.
pub fn main_dock_monitor_index(
    all_monitors: &[MonitorInfo],
    settings: &DockSettings,
) -> Option<usize> {
    if all_monitors.is_empty() {
        return None;
    }
    Some(
        settings
            .target_display
            .as_deref()
            .filter(|target| !target.trim().is_empty())
            .and_then(|target| {
                all_monitors
                    .iter()
                    .position(|monitor| monitor_matches_target(monitor, target))
            })
            .or_else(|| all_monitors.iter().position(|monitor| monitor.is_primary))
            .unwrap_or(0),
    )
}

pub fn strip_display_prefix(value: &str) -> &str {
    value.trim().trim_start_matches(r"\\.\").trim()
}

/// Resolves which monitors host a Dynamic Island (and their assigned widgets) in
/// per-monitor mode, respecting global `dynamic_island_enable`, automatic placements
/// and fallback first, then applying explicit per-display overrides independently.
///
/// Shared by both `DynamicIslandManager::apply` and the Settings Displays preview so
/// runtime and UI always agree.
pub fn resolve_dynamic_island_displays(
    monitors: &[MonitorInfo],
    settings: &DockSettings,
    selected_widgets: &[String],
) -> Vec<(MonitorInfo, Vec<String>)> {
    if !settings.dynamic_island_enable || monitors.is_empty() {
        return Vec::new();
    }

    // Pass 1: resolve the automatic baseline before applying per-display overrides,
    // so enabling or disabling one display never alters fallback behavior on others.
    let per_monitor_widgets: Vec<Vec<String>> = monitors
        .iter()
        .map(|mon| {
            opentaskbar_core::dynamic_island::widgets_for_display(
                selected_widgets,
                &settings.dynamic_island_placements,
                mon.settings_id(),
            )
        })
        .collect();
    let any_assigned = per_monitor_widgets.iter().any(|ids| !ids.is_empty());
    let main_idx = main_dock_monitor_index(monitors, settings);

    // Pass 2: combine automatic eligibility with explicit per-display overrides.
    let mut resolved = Vec::new();
    for (idx, (mon, assigned)) in monitors.iter().zip(per_monitor_widgets).enumerate() {
        let auto_active = if any_assigned {
            !assigned.is_empty()
        } else if settings.show_on_all_monitors {
            true
        } else {
            main_idx == Some(idx)
        };
        let effective = match settings.dynamic_island_display_override(mon.settings_id()) {
            Some(explicit) => explicit,
            None => auto_active,
        };
        if effective {
            resolved.push((mon.clone(), assigned));
        }
    }

    resolved
}

/// Resolves the final target monitor for an island entry while guarding against legacy
/// custom-position redirects onto explicitly disabled displays or onto a display that
/// already hosts another island (which would create duplicate islands).
pub fn resolve_island_target_monitor<S: std::hash::BuildHasher>(
    key: &str,
    default_mon: MonitorInfo,
    monitors: &[MonitorInfo],
    settings: &DockSettings,
    claimed_devices: &std::collections::HashSet<String, S>,
) -> MonitorInfo {
    if let Some((device, _, _)) = settings.dynamic_island_custom_position(key)
        && let Some(saved) = monitors.iter().find(|m| monitor_matches_target(m, &device))
    {
        let same_monitor = monitor_matches_target(saved, default_mon.settings_id());
        if same_monitor {
            return saved.clone();
        }
        let saved_key = saved.settings_id().to_ascii_lowercase();
        let saved_disabled = settings.dynamic_island_display_override(saved.settings_id())
            == Some(false)
            && !settings.dynamic_island_follow_mouse();
        if !saved_disabled && !claimed_devices.contains(&saved_key) {
            return saved.clone();
        }
    }
    default_mon
}

/// Resolves the final `(manager_key, target_monitor, assigned_widgets)` set for
/// per-monitor Dynamic Island mode, including legacy custom-position redirects guarded
/// against disabled displays and duplicates. Shared by `DynamicIslandManager::apply`
/// and the Settings Displays snapshot so UI and runtime always agree.
pub fn resolve_effective_dynamic_island_displays(
    monitors: &[MonitorInfo],
    settings: &DockSettings,
    selected_widgets: &[String],
) -> Vec<(String, MonitorInfo, Vec<String>)> {
    let base = resolve_dynamic_island_displays(monitors, settings, selected_widgets);
    let mut claimed: std::collections::HashSet<String> = base
        .iter()
        .map(|(mon, _)| mon.settings_id().to_ascii_lowercase())
        .collect();
    let mut resolved = Vec::with_capacity(base.len());
    for (default_mon, widget_ids) in base {
        let key = default_mon.settings_id().to_ascii_lowercase();
        let target = resolve_island_target_monitor(&key, default_mon, monitors, settings, &claimed);
        claimed.insert(target.settings_id().to_ascii_lowercase());
        resolved.push((key, target, widget_ids));
    }
    resolved
}

/// Resolves which monitors host dock windows and marks which one is the main dock.
///
/// The main dock is always placed FIRST in the returned vector so `created.first()`
/// and the global hotkey owner always correspond to the user's chosen main display.
/// When `show_on_all_monitors` is `false`, only the main dock monitor is returned even
/// if a saved `mirror_main_dock` preference is `true`.
pub fn resolve_dock_monitors(
    all_monitors: &[MonitorInfo],
    settings: &DockSettings,
) -> Vec<(MonitorInfo, bool)> {
    let Some(main_idx) = main_dock_monitor_index(all_monitors, settings) else {
        return Vec::new();
    };

    let mut resolved = vec![(all_monitors[main_idx].clone(), true)];
    for (idx, monitor) in all_monitors.iter().enumerate() {
        if idx == main_idx {
            continue;
        }
        let enabled = match monitor
            .stable_id
            .as_deref()
            .and_then(|id| settings.monitor_dock_profile(id))
            .map(|profile| profile.mode)
        {
            Some(MonitorDockMode::Disabled) => false,
            None | Some(MonitorDockMode::Inherit) => settings.show_on_all_monitors,
            Some(_) => true,
        };
        if enabled {
            resolved.push((monitor.clone(), false));
        }
    }
    resolved
}

/// `true` when two widget IDs name the same widget (`stats` / `SystemStats`, ...).
pub fn island_widget_matches(a: &str, b: &str) -> bool {
    opentaskbar_core::dynamic_island::same_widget_id(a, b)
}

/// Clock and Focus stay visible in the island during Focus Mode when
/// `DynamicIslandShowFocusWidgets` is on.
pub fn is_focus_mode_widget(widget_id: &str) -> bool {
    island_widget_matches(widget_id, "clock") || island_widget_matches(widget_id, "focus")
}

#[cfg(test)]
#[path = "../tests/unit/monitors_tests.rs"]
mod tests;
