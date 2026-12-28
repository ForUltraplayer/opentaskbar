//! Native Background Apps (System Tray) enumeration and shared `DockFlyout` integration.
//!
//! One scrollable icon grid, toggle-close on the tray button, and a right-click
//! menu: the app's own, or ours (Open, Close Window, End Process, Pin) when it
//! has none or Ctrl is held.
#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or)]

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};

use opentaskbar_shell::tracker::{self, RunningWindow};
use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WAIT_OBJECT_0,
};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, FindWindowExW, GWL_EXSTYLE, GWLP_USERDATA,
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, HWND_MESSAGE, IsIconic, IsWindowVisible, MB_ICONWARNING, MB_OK,
    MessageBoxW, PostMessageW, SW_RESTORE, SW_SHOW, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindowAsync, WM_APP, WM_CLOSE,
    WM_CONTEXTMENU, WM_USER, WS_EX_TOOLWINDOW,
};

use crate::design::{Rgb, tokens::Rgba};
use crate::platform::explorer_tray::{self, ExplorerTrayTarget};
use crate::platform::live_tray::{self, LiveTrayIcon, TrayContextMenuResult};
use crate::platform::tray_host::{self, TrayIconInfo};
use crate::platform::{icon_cache, pins};
use crate::ui::flyout::{
    self, FlyoutAction, FlyoutBlock, FlyoutIcon, FlyoutOptions, FlyoutSpec, TrayIconCell,
};
use crate::ui::menu::{self, BorderStyle, MenuEntry, MenuIcon};

use super::worker_queue::IdleExitQueue;

/// Id of the first icon in the flyout grid; the others follow in order.
const APP_ICON_ID_BASE: u32 = 100;

struct ExternalMenuPlacementRequest {
    pid: u32,
    point: POINT,
    existing_popup_hwnds: Vec<usize>,
}

#[derive(Default)]
struct ExternalMenuPlacementState {
    worker_running: bool,
    pending: Option<ExternalMenuPlacementRequest>,
}

static EXTERNAL_MENU_PLACEMENT: Mutex<ExternalMenuPlacementState> =
    Mutex::new(ExternalMenuPlacementState {
        worker_running: false,
        pending: None,
    });

#[must_use]
fn should_place_external_popup(
    candidate_hwnd: usize,
    owner_pid: u32,
    request_pid: u32,
    existing_popup_hwnds: &[usize],
) -> bool {
    candidate_hwnd != 0
        && owner_pid == request_pid
        && !existing_popup_hwnds.contains(&candidate_hwnd)
}

fn queue_external_menu_placement(
    state: &mut ExternalMenuPlacementState,
    request: ExternalMenuPlacementRequest,
) -> bool {
    // Coalesce rapid requests to the latest clicked row; the pending slot stays bounded.
    state.pending = Some(request);
    if state.worker_running {
        false
    } else {
        state.worker_running = true;
        true
    }
}

fn external_menu_placement_worker() {
    loop {
        let mut request = {
            let mut state = EXTERNAL_MENU_PLACEMENT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(request) = state.pending.take() {
                request
            } else {
                state.worker_running = false;
                drop(state);
                return;
            }
        };

        let mut attempts = 0;
        while attempts < 40 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            let next_request = EXTERNAL_MENU_PLACEMENT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pending
                .take();
            if let Some(next_request) = next_request {
                request = next_request;
                attempts = 0;
                continue;
            }

            if try_place_external_menu_at(&request) {
                break;
            }
            attempts += 1;
        }
    }
}

/// Row index of a grid icon, or `None` for any other id.
#[must_use]
fn app_icon_index(id: u32) -> Option<usize> {
    Some(id.checked_sub(APP_ICON_ID_BASE)? as usize)
}

#[derive(Clone, Debug, Default)]
pub struct BackgroundApp {
    /// Stable display name (PE `FileDescription`/`ProductName`, or tooltip when
    /// PE version info is absent, or capitalized file stem).
    pub name: String,
    /// Optional live/transient tooltip text, kept independent from identity.
    pub tooltip: Option<String>,
    pub exe_path: String,
    /// Actionable top-level window; `0` when the tray owner has no eligible window.
    pub hwnd: usize,
    /// Owning process; `0` when no live process could be matched.
    pub pid: u32,
    /// Canonical stable pin key (`guid:<D>` or `path:<lower>`).
    pub key: Option<String>,
    /// Exact tray icon owner window handle from `Shell_NotifyIcon`, if observed.
    pub tray_hwnd: usize,
    /// Application-assigned tray icon ID (`NOTIFYICONDATA.uID`).
    pub tray_uid: Option<u32>,
    /// Canonical `D`-format tray icon GUID (`NIF_GUID`).
    pub tray_guid: Option<String>,
    /// Registered tray callback message (`NOTIFYICONDATA.uCallbackMessage`).
    pub callback_message: u32,
    /// Notification icon protocol version, if observed.
    pub tray_version: Option<u32>,
    /// Last native artwork available before this registration was observed.
    pub registry_icon: Option<icon_cache::RawIcon>,
}

#[derive(Clone)]
struct TrayFlyoutRow {
    path: String,
    app: Option<BackgroundApp>,
    key: Option<String>,
}

impl TrayFlyoutRow {
    fn gesture_identity(&self) -> String {
        let key = self
            .key
            .as_deref()
            .map(tray_host::canonical_pin_key)
            .filter(|key| !key.is_empty())
            .unwrap_or_else(|| tray_host::canonical_pin_key(&self.path));
        if let Some(app) = &self.app {
            // A pin key alone can identify several icons from the same exe.
            // Keep the process and notification registration in the gesture key.
            format!("app:{}:{}:{:?}:{key}", app.pid, app.tray_hwnd, app.tray_uid)
        } else {
            format!("pin:{key}")
        }
    }
}

#[derive(Clone)]
struct TrayFlyoutSnapshot {
    apps: Vec<BackgroundApp>,
    rows: Vec<TrayFlyoutRow>,
    icons: HashMap<String, FlyoutIcon>,
}

static LAST_TRAY_SNAPSHOT: OnceLock<Mutex<Option<TrayFlyoutSnapshot>>> = OnceLock::new();

fn last_tray_snapshot_cell() -> &'static Mutex<Option<TrayFlyoutSnapshot>> {
    LAST_TRAY_SNAPSHOT.get_or_init(|| Mutex::new(None))
}

fn cached_tray_snapshot(
    pinned_paths: &[String],
    pins_in_flyout_only: bool,
) -> Option<TrayFlyoutSnapshot> {
    let cached = last_tray_snapshot_cell()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()?;
    let rows = build_tray_flyout_rows(&cached.apps, pinned_paths, pins_in_flyout_only);
    Some(TrayFlyoutSnapshot {
        apps: cached.apps,
        rows,
        icons: cached.icons,
    })
}

enum TrayDiscoveryState {
    Loading,
    Ready(TrayFlyoutSnapshot),
    Failed,
}

struct TraySnapshotRequest {
    pinned_paths: Vec<String>,
    pins_in_flyout_only: bool,
    state: Arc<Mutex<TrayDiscoveryState>>,
    update: flyout::LiveUpdateHandle,
}

static TRAY_SNAPSHOT_REQUESTS: IdleExitQueue<TraySnapshotRequest> = IdleExitQueue::new();

fn mark_tray_request_failed(request: TraySnapshotRequest) {
    *request
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = TrayDiscoveryState::Failed;
    request.update.notify();
}

fn process_tray_snapshot_request(request: TraySnapshotRequest) {
    if request.update.is_closed() {
        return;
    }
    let snapshot = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let apps = enumerate_background_apps();
        let rows =
            build_tray_flyout_rows(&apps, &request.pinned_paths, request.pins_in_flyout_only);
        let paths: Vec<String> = rows.iter().map(|row| row.path.clone()).collect();
        let icons = icon_cache::resolve_batch_raw(&paths)
            .into_iter()
            .filter_map(|(path, raw)| {
                raw.map(|raw| {
                    (
                        path,
                        FlyoutIcon {
                            width: raw.width,
                            height: raw.height,
                            bgra: raw.pixels.clone(),
                        },
                    )
                })
            })
            .collect();
        TrayFlyoutSnapshot { apps, rows, icons }
    }));
    let mut state = request
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *state = if let Ok(snapshot) = snapshot {
        prune_name_caches(&snapshot, &request.pinned_paths);
        *last_tray_snapshot_cell()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(snapshot.clone());
        TrayDiscoveryState::Ready(snapshot)
    } else {
        opentaskbar_core::log::warn("Tray discovery worker panicked");
        TrayDiscoveryState::Failed
    };
    drop(state);
    request.update.notify();
}

/// Serves pending requests, then exits: the thread only lives while there is work.
fn tray_snapshot_worker_main() {
    while let Some(request) = TRAY_SNAPSHOT_REQUESTS.next_or_retire() {
        process_tray_snapshot_request(request);
    }
}

fn request_tray_snapshot(request: TraySnapshotRequest) -> bool {
    let state = request.state.clone();
    let (spawn, superseded) = TRAY_SNAPSHOT_REQUESTS.replace(request);
    if let Some(superseded) = superseded
        && !Arc::ptr_eq(&state, &superseded.state)
    {
        mark_tray_request_failed(superseded);
    }
    if !spawn {
        return true;
    }

    let started = std::thread::Builder::new()
        .name("opentaskbar-tray-snapshot".into())
        .spawn(tray_snapshot_worker_main);
    match started {
        Ok(_) => true,
        Err(error) => {
            opentaskbar_core::log::warn(format!("Tray discovery worker failed to start: {error}"));
            for request in TRAY_SNAPSHOT_REQUESTS.abort_start() {
                mark_tray_request_failed(request);
            }
            false
        }
    }
}

fn query_image_path(handle: HANDLE) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `handle` is a live process handle with query access and `buf` is a
    // valid UTF-16 out buffer whose length is passed in `len`.
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
    (ok != 0 && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

fn process_image_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let path = query_image_path(handle);
        CloseHandle(handle);
        path
    }
}

#[link(name = "version")]
unsafe extern "system" {
    fn GetFileVersionInfoSizeW(path: *const u16, handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(
        path: *const u16,
        handle: u32,
        size: u32,
        data: *mut std::ffi::c_void,
    ) -> i32;
    fn VerQueryValueW(
        data: *const std::ffi::c_void,
        key: *const u16,
        value: *mut *mut std::ffi::c_void,
        len: *mut u32,
    ) -> i32;
}

/// Reads the PE `VERSIONINFO` `FileDescription` (then `ProductName`) for an
/// executable, trying its own translation table before the en-US fallbacks.
fn version_name(path: &str) -> Option<String> {
    let path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `path` is a NUL-terminated UTF-16 buffer that outlives the call.
    let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut()) };
    if size == 0 {
        return None;
    }
    // `u32` storage keeps the version block 4-byte aligned for `VerQueryValueW`.
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: `data` holds at least `size` bytes.
    if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let query = |key: &str| {
        let key: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
        let mut value = std::ptr::null_mut();
        let mut len = 0;
        // SAFETY: `data` is a valid version block; the returned pointer points into it.
        let ok =
            unsafe { VerQueryValueW(data.as_ptr().cast(), key.as_ptr(), &mut value, &mut len) };
        (ok != 0 && !value.is_null()).then_some((value.cast::<u16>(), len as usize))
    };
    let mut translations = Vec::new();
    if let Some((ptr, bytes)) = query(r"\VarFileInfo\Translation") {
        // SAFETY: the translation value is `bytes` long and lives inside `data`.
        for pair in unsafe { std::slice::from_raw_parts(ptr, bytes / 2) }
            .as_chunks::<2>()
            .0
        {
            translations.push((pair[0], pair[1]));
        }
    }
    translations.extend([(0x0409, 0x04b0), (0x0409, 0x04e4)]);
    select_version_name(|field| {
        translations.iter().find_map(|(lang, page)| {
            let key = format!(r"\StringFileInfo\{lang:04X}{page:04X}\{field}");
            let (ptr, len) = query(&key)?;
            // SAFETY: string values are `len` UTF-16 units inside `data`.
            let units = unsafe { std::slice::from_raw_parts(ptr, len) };
            let name = String::from_utf16_lossy(units)
                .trim_end_matches('\0')
                .trim()
                .to_owned();
            (!name.is_empty()).then_some(name)
        })
    })
}

/// `FileDescription` wins over `ProductName`; blank values are skipped.
fn select_version_name(mut lookup: impl FnMut(&str) -> Option<String>) -> Option<String> {
    ["FileDescription", "ProductName"]
        .into_iter()
        .find_map(|key| lookup(key).filter(|s| !s.trim().is_empty()))
}

/// Resolves a stable display name for a background app without hardcoded app
/// tables: prefers PE `VERSIONINFO` (`FileDescription` / `ProductName`) so
/// transient status tooltips (such as `"Steam - eşitleme"`) never overwrite the
/// app's identity, falls back to the cleaned tooltip when the executable has no
/// PE version strings (such as generic container hosts), and finally uses the
/// capitalized file stem.
fn resolve_stable_app_name(exe_path: &str, tooltip: Option<&str>) -> String {
    if let Some(version) = version_name_cached(exe_path) {
        return version;
    }
    if let Some(tip) = clean_tooltip_line(tooltip) {
        return tip;
    }
    stem_name(exe_path)
}

fn clean_tooltip_line(raw: Option<&str>) -> Option<String> {
    raw.and_then(|text| {
        text.split(['\r', '\n'])
            .map(|line| {
                line.trim_matches(|c: char| {
                    c.is_whitespace()
                        || matches!(c, '\u{202a}' | '\u{202c}' | '\u{200e}' | '\u{200f}')
                })
            })
            .find(|line| !line.is_empty())
            .map(str::to_owned)
    })
}

/// Upper bound of each executable name cache; far above the number of distinct
/// background apps a session normally sees.
const NAME_CACHE_CAPACITY: usize = 256;

/// Least-recently-used map keyed by lowercase executable path.
struct NameCache<V> {
    map: HashMap<String, V>,
    order: VecDeque<String>,
    capacity: usize,
}

impl<V: Clone> NameCache<V> {
    fn new(capacity: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            capacity,
        }
    }

    fn get(&mut self, key: &str) -> Option<V> {
        let value = self.map.get(key)?.clone();
        if let Some(index) = self.order.iter().position(|cached| cached == key)
            && let Some(touched) = self.order.remove(index)
        {
            self.order.push_back(touched);
        }
        Some(value)
    }

    fn insert(&mut self, key: String, value: V) {
        if self.map.insert(key.clone(), value).is_some() {
            return;
        }
        self.order.push_back(key);
        if self.order.len() > self.capacity
            && let Some(oldest) = self.order.pop_front()
        {
            self.map.remove(&oldest);
        }
    }

    fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.map.retain(|key, _| keep(key));
        self.order.retain(|key| keep(key));
    }
}

/// `None` is cached too: an executable without version strings is read once.
static VERSION_NAMES: LazyLock<Mutex<NameCache<Option<String>>>> =
    LazyLock::new(|| Mutex::new(NameCache::new(NAME_CACHE_CAPACITY)));
static NAMES: LazyLock<Mutex<NameCache<String>>> =
    LazyLock::new(|| Mutex::new(NameCache::new(NAME_CACHE_CAPACITY)));

/// Lowercase executable paths a fresh snapshot still refers to, including path pins.
fn active_name_keys<'a>(
    exe_paths: impl IntoIterator<Item = &'a str>,
    pins: &'a [String],
) -> HashSet<String> {
    exe_paths
        .into_iter()
        .chain(
            pins.iter()
                .map(|pin| pin.strip_prefix("path:").unwrap_or(pin)),
        )
        .map(str::to_lowercase)
        .collect()
}

fn prune_name_caches(snapshot: &TrayFlyoutSnapshot, pins: &[String]) {
    let active = active_name_keys(
        snapshot
            .apps
            .iter()
            .map(|app| app.exe_path.as_str())
            .chain(snapshot.rows.iter().map(|row| row.path.as_str())),
        pins,
    );
    VERSION_NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|key| active.contains(key));
    NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|key| active.contains(key));
}

fn version_name_cached(exe_path: &str) -> Option<String> {
    let key = exe_path.to_lowercase();
    // Bound first: the guard must not outlive the lookup.
    let cached = VERSION_NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key);
    if let Some(cached) = cached {
        return cached;
    }
    let resolved = version_name(exe_path);
    VERSION_NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, resolved.clone());
    resolved
}

/// Friendly app name for tray rows and pinned tray icons: the executable's PE
/// `FileDescription` / `ProductName`, cached per path, falling back to the
/// capitalized file stem.
pub(super) fn friendly_name(exe_path: &str) -> String {
    let key = exe_path.to_lowercase();
    let cached = NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key);
    if let Some(name) = cached {
        return name;
    }
    let name = version_name_cached(exe_path).unwrap_or_else(|| stem_name(exe_path));
    NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, name.clone());
    name
}

fn stem_name(exe_path: &str) -> String {
    let fallback = loc::t(loc::Key::TrayAppNameFallback);
    let stem = Path::new(exe_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| fallback.to_owned());
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => fallback.to_owned(),
    }
}

/// True for tool/helper windows and cloaked (hidden virtual-desktop) windows.
/// These are *never* background app rows: they are the invisible helper HWNDs
/// that the old enumeration mistook for tray icons.
fn is_utility_window(hwnd: HWND) -> bool {
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return true;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as usize;
        if style & (WS_EX_TOOLWINDOW as usize) != 0 {
            return true;
        }
        let mut cloaked = 0u32;
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        );
        hr != 0 || cloaked != 0
    }
}

fn exe_lower(path: &str) -> String {
    path.trim().to_lowercase()
}

fn file_lower(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_lowercase()
}

/// Pure: pick a window owned by `pid` from a snapshot. Hidden windows are
/// accepted here, tray-only apps frequently expose their menu-bearing HWND
/// without a visible top-level window.
fn hwnd_for_pid(windows: &[RunningWindow], pid: u32) -> usize {
    if pid == 0 {
        return 0;
    }
    windows
        .iter()
        .find(|win| win.pid == pid && win.hwnd != 0)
        .map_or(0, |win| win.hwnd)
}

#[repr(C)]
struct ProcessEntry32W {
    size: u32,
    usage: u32,
    process_id: u32,
    default_heap_id: usize,
    module_id: u32,
    threads: u32,
    parent_process_id: u32,
    base_priority: i32,
    flags: u32,
    exe_file: [u16; 260],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> HWND;
    fn Process32FirstW(snapshot: HWND, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: HWND, entry: *mut ProcessEntry32W) -> i32;
    fn ProcessIdToSessionId(process_id: u32, session_id: *mut u32) -> i32;
}

fn process_session_id(pid: u32) -> Option<u32> {
    if pid == 0 {
        return None;
    }
    let mut session = 0u32;
    // SAFETY: `session` is a valid out-parameter for the read-only session query.
    let ok = unsafe { ProcessIdToSessionId(pid, &mut session) };
    (ok != 0).then_some(session)
}

/// Returns `true` for known OpenTaskbar executables so they never appear in the
/// Background Apps list or become termination targets.
#[must_use]
fn is_own_process_name(exe_path: &str) -> bool {
    matches!(
        file_lower(exe_path).as_str(),
        "opentaskbar.exe"
            | "opentaskbar-x64.exe"
            | "opentaskbar-x86.exe"
            | "opentaskbar-arm64.exe"
            | "opentaskbar-app.exe"
            | "opentaskbarwatchdog.exe"
            | "opentaskbar-watchdog.exe"
            | "opentaskbarupdater.exe"
            | "opentaskbarupdater-old.exe"
            | "opentaskbar-netmonitor.exe"
    )
}

fn current_exe_lower() -> Option<&'static str> {
    static CURRENT_EXE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    CURRENT_EXE
        .get_or_init(|| {
            std::env::current_exe()
                .ok()
                .map(|path| exe_lower(&path.to_string_lossy()))
                .filter(|path| !path.is_empty())
        })
        .as_deref()
}

/// Walks the process parent map (bounded to guard against reused-PID cycles) to
/// detect helper or script processes spawned by `ancestor_pid`.
#[must_use]
fn is_descendant_of(pid: u32, ancestor_pid: u32, parent_by_pid: &HashMap<u32, u32>) -> bool {
    if pid == 0 || ancestor_pid == 0 || pid == ancestor_pid {
        return false;
    }
    let mut current = pid;
    for _ in 0..16 {
        let Some(&parent) = parent_by_pid.get(&current) else {
            return false;
        };
        if parent == 0 || parent == current {
            return false;
        }
        if parent == ancestor_pid {
            return true;
        }
        current = parent;
    }
    false
}

/// Returns `true` when `exe_path` belongs to OpenTaskbar itself (either a known
/// OpenTaskbar binary name or the currently running executable path).
#[must_use]
fn is_own_process(exe_path: &str) -> bool {
    is_own_process_name(exe_path)
        || current_exe_lower().is_some_and(|current| exe_lower(exe_path) == current)
}

#[must_use]
fn is_spawned_helper_host(exe_path: &str) -> bool {
    matches!(
        file_lower(exe_path).as_str(),
        "powershell.exe"
            | "pwsh.exe"
            | "conhost.exe"
            | "cmd.exe"
            | "wscript.exe"
            | "cscript.exe"
            | "mshta.exe"
            | "rundll32.exe"
    )
}

/// Returns `true` when a background-app candidate belongs to OpenTaskbar:
/// the current process, any of its spawned helper hosts, the current executable
/// path, or a known OpenTaskbar binary name.
#[must_use]
fn is_own_process_entry(
    pid: u32,
    exe_path: &str,
    self_pid: u32,
    self_exe_lower: Option<&str>,
    parent_by_pid: &HashMap<u32, u32>,
) -> bool {
    if pid != 0 && pid == self_pid {
        return true;
    }
    // Complement to #787: parentage only counts for rows without a
    // registered icon, and among those only script/console helper hosts
    // (custom-widget sidecars) are excluded, so a registry-only row for
    // an app launched from a pin still shows.
    if pid != 0
        && is_descendant_of(pid, self_pid, parent_by_pid)
        && is_spawned_helper_host(exe_path)
    {
        return true;
    }
    if self_exe_lower.is_some_and(|current| !current.is_empty() && exe_lower(exe_path) == current) {
        return true;
    }
    is_own_process_name(exe_path)
}

/// Whether a row of the panel is OpenTaskbar itself or one of its helpers. Every app started
/// from the dock is its child process as well, so parentage counts only for a row without a
/// notification icon that its process registered.
/// A confirmed icon that is registered by GUID has no known window.
fn is_own_background_app(
    app: &BackgroundApp,
    self_pid: u32,
    self_exe_lower: Option<&str>,
    parent_by_pid: &HashMap<u32, u32>,
) -> bool {
    let no_parents = HashMap::new();
    let parents = if app.tray_hwnd == 0 && app.tray_guid.is_none() {
        parent_by_pid
    } else {
        &no_parents
    };
    is_own_process_entry(app.pid, &app.exe_path, self_pid, self_exe_lower, parents)
}

#[must_use]
fn is_protected_system_process(pid: u32, exe_path: &str) -> bool {
    if pid == 0 || pid == 4 || pid == std::process::id() || is_own_process(exe_path) {
        return true;
    }
    if process_session_id(pid) == Some(0) {
        return true;
    }
    is_protected_process_name(exe_path)
}

/// Executables the session depends on, matched by file name.
pub(super) fn is_protected_process_name(exe_path: &str) -> bool {
    let file = file_lower(exe_path);
    const PROTECTED: &[&str] = &[
        "system",
        "registry",
        "smss.exe",
        "csrss.exe",
        "wininit.exe",
        "winlogon.exe",
        "lsass.exe",
        "services.exe",
        "svchost.exe",
        "dwm.exe",
        "explorer.exe",
        "fontdrvhost.exe",
        "sihost.exe",
        "taskhostw.exe",
        "ctfmon.exe",
        "runtimebroker.exe",
        "applicationframehost.exe",
        "shellexperiencehost.exe",
        "startmenuexperiencehost.exe",
        "searchhost.exe",
        "securityhealthservice.exe",
        "msmpeng.exe",
        "nissrv.exe",
    ];
    PROTECTED.iter().any(|name| file == *name)
}

/// Process snapshot built once per enumeration (`CreateToolhelp32Snapshot`),
/// replacing per-icon snapshot churn in `enumerate_background_apps`.
struct RunningProcessMap {
    /// Lowercased executable filename (`"discord.exe"`) -> live PIDs.
    by_file: HashMap<String, Vec<u32>>,
    /// Live `pid -> parent_pid` map from the same Toolhelp snapshot.
    parent_by_pid: HashMap<u32, u32>,
    /// Lazily resolved `pid -> Option<full_image_path_lower>` cache so `OpenProcess`
    /// only runs for processes matching a tray candidate filename.
    full_paths: HashMap<u32, Option<String>>,
}

impl RunningProcessMap {
    fn capture() -> Self {
        let mut by_file: HashMap<String, Vec<u32>> = HashMap::new();
        let mut parent_by_pid: HashMap<u32, u32> = HashMap::new();
        // SAFETY: TH32CS_SNAPPROCESS takes no process id and returns a snapshot handle.
        let snapshot = unsafe { CreateToolhelp32Snapshot(0x0000_0002, 0) };
        if snapshot != (-1isize) as HWND && !snapshot.is_null() {
            let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
            entry.size = size_of::<ProcessEntry32W>() as u32;
            // SAFETY: `entry` is initialized with its required size; snapshot outlives the loop.
            unsafe {
                if Process32FirstW(snapshot, &mut entry) != 0 {
                    loop {
                        if entry.process_id != 0 {
                            parent_by_pid.insert(entry.process_id, entry.parent_process_id);
                        }
                        let end = entry
                            .exe_file
                            .iter()
                            .position(|&unit| unit == 0)
                            .unwrap_or(entry.exe_file.len());
                        let name = file_lower(&String::from_utf16_lossy(&entry.exe_file[..end]));
                        if !name.is_empty() && entry.process_id != 0 {
                            by_file.entry(name).or_default().push(entry.process_id);
                        }
                        if Process32NextW(snapshot, &mut entry) == 0 {
                            break;
                        }
                    }
                }
                CloseHandle(snapshot);
            }
        }
        Self {
            by_file,
            parent_by_pid,
            full_paths: HashMap::new(),
        }
    }

    fn full_path_lower(&mut self, pid: u32) -> Option<&str> {
        self.full_paths
            .entry(pid)
            .or_insert_with(|| process_image_path(pid).map(|p| exe_lower(&p)))
            .as_deref()
    }

    /// Resolves a live PID for `exe_path`. Returns `(pid, exact_path_match)`.
    /// When all live PIDs for that filename report a *different* full executable path
    /// (for example a stale uninstalled `Discord\app-1.0.9100\Discord.exe` registry row
    /// while `app-1.0.9200\Discord.exe` is running), returns `(0, false)` so the stale
    /// ghost row is filtered out instead of stealing the live process's PID.
    fn resolve_live_pid(&mut self, exe_path: &str) -> (u32, bool) {
        let wanted_file = file_lower(exe_path);
        if wanted_file.is_empty() {
            return (0, false);
        }
        let Some(pids) = self.by_file.get(&wanted_file).cloned() else {
            return (0, false);
        };
        let wanted_full = exe_lower(exe_path);
        let mut fallback_unknown_path_pid = 0u32;
        let current_session = process_session_id(std::process::id());
        for pid in pids {
            // Only processes in the current interactive user session can own a
            // tray icon in this desktop; Session 0 services (such as
            // `OfficeClickToRun.exe` or `NVDisplay.Container.exe`) and
            // inaccessible SYSTEM processes are excluded.
            let pid_session = process_session_id(pid);
            if current_session.is_some() && pid_session != current_session {
                continue;
            }
            match self.full_path_lower(pid) {
                Some(live_full) if live_full == wanted_full => return (pid, true),
                Some(_) => {}
                None if fallback_unknown_path_pid == 0 => fallback_unknown_path_pid = pid,
                None => {}
            }
        }
        if fallback_unknown_path_pid != 0
            && (Path::new(exe_path).exists() || wanted_full.contains(r"\windowsapps\"))
        {
            (fallback_unknown_path_pid, false)
        } else {
            (0, false)
        }
    }
}

/// The one `(pid, window, icon uid)` among `candidates` the Shell has an icon for.
///
/// Some apps (MSI Afterburner, RTSS) register their window handle as the icon uid,
/// so the registry only knows the uid of an earlier run. When no window owns the
/// recorded uid, a window whose own handle is a registered uid is that same icon.
fn registered_tray_owner(
    candidates: &[(u32, usize)],
    recorded_uid: u32,
    icon_exists: impl Fn(usize, u32) -> bool,
) -> Option<(u32, usize, u32)> {
    let only_owner = |uid_of: &dyn Fn(usize) -> u32| {
        let mut owners = candidates
            .iter()
            .map(|&(pid, hwnd)| (pid, hwnd, uid_of(hwnd)))
            .filter(|&(_, hwnd, uid)| icon_exists(hwnd, uid));
        let owner = owners.next();
        (owner, owners.next().is_some())
    };
    match only_owner(&|_| recorded_uid) {
        (Some(owner), false) => Some(owner),
        (Some(_), true) => None,
        // Window handles are 32-bit values, also in 64-bit processes.
        (None, _) => match only_owner(&|hwnd| hwnd as u32) {
            (owner, false) => owner,
            (_, true) => None,
        },
    }
}

/// Registry entries describe notification preferences, including icons that
/// were removed by apps still running in the background. Check the exact
/// registration with the Shell before exposing a fallback as a live row.
fn confirm_registry_tray_owners(apps: &mut Vec<BackgroundApp>, processes: &mut RunningProcessMap) {
    let mut windows: HashMap<u32, Vec<usize>> = HashMap::new();
    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        let mut pid = 0;
        // SAFETY: the caller owns the map and EnumWindows invokes synchronously.
        unsafe {
            GetWindowThreadProcessId(hwnd, &raw mut pid);
            let windows = &mut *(lparam as *mut HashMap<u32, Vec<usize>>);
            windows.entry(pid).or_default().push(hwnd as usize);
        }
        1
    }
    // SAFETY: collect only reads the HWND's PID and writes to the local map.
    unsafe { EnumWindows(Some(collect), (&raw mut windows) as LPARAM) };
    let mut child: HWND = std::ptr::null_mut();
    loop {
        // SAFETY: enumerate message-only windows, which EnumWindows does not visit.
        child = unsafe { FindWindowExW(HWND_MESSAGE, child, std::ptr::null(), std::ptr::null()) };
        if child.is_null() {
            break;
        }
        // SAFETY: collect receives the same live map as above.
        unsafe { collect(child, (&raw mut windows) as LPARAM) };
    }
    let session = process_session_id(std::process::id());
    apps.retain_mut(|app| {
        if let Some(guid) = app.tray_guid.as_deref() {
            if app.pid == 0 {
                app.pid = processes.resolve_live_pid(&app.exe_path).0;
            }
            return app.pid != 0 && tray_host::notification_icon_exists(0, None, Some(guid));
        }
        let Some(uid) = app.tray_uid else {
            return false;
        };
        let Some(pids) = processes.by_file.get(&file_lower(&app.exe_path)).cloned() else {
            return false;
        };
        let wanted = exe_lower(&app.exe_path);
        let mut candidates = Vec::new();
        for pid in pids {
            if session.is_some() && process_session_id(pid) != session {
                continue;
            }
            if processes.full_path_lower(pid) != Some(wanted.as_str()) {
                continue;
            }
            candidates.extend(
                windows
                    .get(&pid)
                    .into_iter()
                    .flatten()
                    .map(|&hwnd| (pid, hwnd)),
            );
        }
        let Some((pid, hwnd, live_uid)) = registered_tray_owner(&candidates, uid, |hwnd, uid| {
            tray_host::notification_icon_exists(hwnd, Some(uid), None)
        }) else {
            return false;
        };
        app.tray_uid = Some(live_uid);
        if app.pid != pid {
            app.hwnd = 0;
        }
        app.pid = pid;
        app.tray_hwnd = hwnd;
        true
    });
}

/// Pure: fill an actionable `hwnd` for rows that still lack one, using only
/// the window snapshot. `preferred` is the result of `find_app_window(pid)`.
/// Rows whose process is unknown are left untouched.
fn apply_hwnd_fallback(apps: &mut [BackgroundApp], windows: &[RunningWindow], preferred: &[usize]) {
    for (app, preferred_hwnd) in apps.iter_mut().zip(preferred.iter().copied()) {
        if app.hwnd != 0 || app.pid == 0 {
            continue;
        }
        let hwnd = if preferred_hwnd != 0 {
            preferred_hwnd
        } else {
            hwnd_for_pid(windows, app.pid)
        };
        app.hwnd = hwnd;
    }
}

/// Attaches live PIDs from a single process snapshot and resolves actionable HWNDs
/// without creating per-item Toolhelp32 snapshots.
fn attach_hwnd_fallbacks_with_snapshot(
    apps: &mut [BackgroundApp],
    windows: &[RunningWindow],
    processes: &mut RunningProcessMap,
) {
    for app in apps.iter_mut() {
        if app.pid == 0 {
            let (pid, _) = processes.resolve_live_pid(&app.exe_path);
            app.pid = pid;
        }
    }
    let preferred = preferred_app_hwnds(apps);
    apply_hwnd_fallback(apps, windows, &preferred);
}

/// Pure-lookup wrapper: resolve every row that still lacks an HWND with one
/// shared enumeration instead of a full window walk per row. Entries that are
/// already resolved (or have no process) stay zero.
fn preferred_app_hwnds(apps: &[BackgroundApp]) -> Vec<usize> {
    let pids: Vec<u32> = apps
        .iter()
        .map(|app| if app.hwnd == 0 { app.pid } else { 0 })
        .collect();
    let resolved = tracker::find_app_windows(&pids);
    pids.iter()
        .zip(resolved)
        .map(|(&pid, hwnd)| if pid == 0 { 0 } else { hwnd })
        .collect()
}

/// Pure: removes stale non-running rows (`pid == 0`) and deduplicates identical
/// icon identities, while preserving legitimate multi-icon entries (distinct
/// `tray_guid` or `tray_uid`) from the same executable.
fn filter_and_deduplicate_live_apps(
    apps: Vec<BackgroundApp>,
    path_exists: impl Fn(&str) -> bool,
) -> Vec<BackgroundApp> {
    let mut out: Vec<BackgroundApp> = Vec::with_capacity(apps.len());
    let mut by_identity: HashMap<(String, Option<String>, Option<u32>), usize> = HashMap::new();
    let mut by_process: HashMap<(u32, String, Option<u32>, String), usize> = HashMap::new();

    let score = |app: &BackgroundApp| -> (u8, u8, u8, u8) {
        (
            u8::from(app.tray_hwnd != 0 && app.callback_message != 0),
            u8::from(path_exists(&app.exe_path)),
            u8::from(app.hwnd != 0),
            u8::from(app.key.is_some()),
        )
    };

    for app in apps {
        if app.pid == 0 {
            continue;
        }
        let exe_key = exe_lower(&app.exe_path);
        let guid_key = app.tray_guid.as_ref().map(|g| g.to_ascii_lowercase());
        let identity_key = (exe_key, guid_key, app.tray_uid);
        let process_key = (
            app.pid,
            file_lower(&app.exe_path),
            app.tray_uid,
            app.name.trim().to_lowercase(),
        );
        let existing_idx = by_identity
            .get(&identity_key)
            .copied()
            .or_else(|| by_process.get(&process_key).copied());
        if let Some(idx) = existing_idx {
            if score(&app) > score(&out[idx]) {
                out[idx] = app;
            }
        } else {
            let idx = out.len();
            by_identity.insert(identity_key, idx);
            by_process.insert(process_key, idx);
            out.push(app);
        }
    }
    out.sort_by_key(|app| app.name.to_lowercase());
    out
}

/// Returns `true` when the user opted into OpenTaskBar's custom tray context menu
/// Returns `true` when pinned background apps live only at the top of the
/// tray flyout (`extra["TrayPinsInFlyoutOnly"] == true`) instead of as icons
/// beside the tray button. Defaults to `false`.
#[must_use]
pub(crate) fn tray_pins_in_flyout_only(settings: &DockSettings) -> bool {
    extra_flag(settings, "TrayPinsInFlyoutOnly")
}

/// Boolean `extra` setting, accepting the legacy `"true"` string form.
fn extra_flag(settings: &DockSettings, key: &str) -> bool {
    settings
        .extra
        .get(key)
        .and_then(|v| {
            v.as_bool()
                .or_else(|| v.as_str().map(|s| s.eq_ignore_ascii_case("true")))
        })
        .unwrap_or(false)
}

/// Pure selection of Windows-promoted tray executables not already pinned.
#[must_use]
fn collect_promoted_pins(
    existing_pins: &[String],
    candidates: &[TrayIconInfo],
    mut is_live: impl FnMut(&str) -> bool,
) -> Vec<String> {
    let pinned_paths: Vec<&str> = existing_pins
        .iter()
        .filter_map(|pin| {
            candidates
                .iter()
                .find(|icon| tray_host::matches_pin(icon, pin))
                .map(|icon| icon.executable_path.as_str())
        })
        .collect();
    let mut added: Vec<String> = Vec::new();
    for icon in candidates {
        let trimmed = icon.executable_path.trim();
        if !icon.is_promoted || trimmed.is_empty() {
            continue;
        }
        let already_pinned = existing_pins
            .iter()
            .chain(added.iter())
            .any(|pin| tray_host::pin_key_matches_path(pin, trimmed))
            || pinned_paths
                .iter()
                .any(|path| path.eq_ignore_ascii_case(trimmed));
        if !already_pinned && is_live(trimmed) {
            added.push(trimmed.to_owned());
        }
    }
    added
}

/// Repeats the original promotion import once now that known folder paths resolve.
pub(crate) fn import_promoted_tray_icons(settings: &mut DockSettings) -> bool {
    let mut processes = None;
    apply_promoted_tray_import(settings, tray_host::enumerate_tray_icons, |path| {
        processes
            .get_or_insert_with(RunningProcessMap::capture)
            .resolve_live_pid(path)
            .0
            != 0
    })
}

fn apply_promoted_tray_import(
    settings: &mut DockSettings,
    registry_snapshot: impl FnOnce() -> Vec<TrayIconInfo>,
    is_live: impl FnMut(&str) -> bool,
) -> bool {
    let already_imported = settings
        .extra
        .get("TrayPromotedImportedV2")
        .and_then(|v| {
            v.as_bool()
                .or_else(|| v.as_str().map(|s| s.eq_ignore_ascii_case("true")))
        })
        .unwrap_or(false);
    if already_imported {
        return false;
    }
    let new_pins = collect_promoted_pins(
        &settings.user_pinned_background_apps,
        &registry_snapshot(),
        is_live,
    );
    settings.user_pinned_background_apps.extend(new_pins);
    for flag in ["TrayPromotedImported", "TrayPromotedImportedV2"] {
        settings
            .extra
            .insert(flag.to_owned(), serde_json::Value::Bool(true));
    }
    true
}

/// Pure merge of the registry tray-icon snapshot with live top-level windows.
///
/// The registry is the primary source: icons are listed even when their process
/// has no eligible window (so they remain pinnable). Live windows only supply a
/// valid `hwnd`/`pid` for Open / Close actions.
pub(crate) fn merge_background_apps(
    registry: Vec<TrayIconInfo>,
    windows: Vec<RunningWindow>,
) -> Vec<BackgroundApp> {
    let mut by_path: HashMap<String, &RunningWindow> = HashMap::new();
    for win in &windows {
        let path = win.exe_path.trim();
        if path.is_empty() || tray_host::is_helper_executable(path) {
            continue;
        }
        by_path.entry(exe_lower(path)).or_insert(win);
    }

    let mut apps = Vec::new();
    for icon in registry {
        let path = icon.executable_path.trim();
        if path.is_empty() {
            continue;
        }
        let lower = exe_lower(path);
        let win = by_path.get(&lower).copied();
        let (hwnd, pid) = win.map_or((0, 0), |win| (win.hwnd, win.pid));
        let row = BackgroundApp {
            // Defer disk PE `VERSIONINFO` reads until after non-running
            // historical rows (`pid == 0`) are filtered out; keep the cleaned
            // tooltip/name here so `merge_background_apps` stays pure and fast.
            name: if icon.name.trim().is_empty() {
                stem_name(path)
            } else {
                icon.name.clone()
            },
            tooltip: clean_tooltip_line(Some(&icon.name)),
            exe_path: path.to_owned(),
            hwnd,
            pid,
            key: Some(icon.key),
            tray_hwnd: 0,
            tray_uid: icon.uid,
            tray_guid: icon.guid,
            callback_message: 0,
            tray_version: None,
            registry_icon: icon.snapshot,
        };
        apps.push(row);
    }

    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// Pure construction of `BackgroundApp` rows from live `Shell_NotifyIcon`
/// observations merged with eligible top-level windows.
///
/// - Preserves legitimate multiple tray icons from the same executable when
///   they carry distinct GUIDs or `(hwnd, uid)` pairs.
/// - Drops hidden (`NIS_HIDDEN`) icons and known helper executables.
/// - Keeps permanent display name (`resolve_name`) independent of transient
///   tooltip text.
pub(crate) fn build_background_apps_from_live(
    live: Vec<LiveTrayIcon>,
    windows: &[RunningWindow],
    resolve_name: impl Fn(&str, Option<&str>) -> String,
) -> Vec<BackgroundApp> {
    let mut by_pid: HashMap<u32, usize> = HashMap::new();
    let mut by_path: HashMap<String, usize> = HashMap::new();
    for win in windows {
        let path = win.exe_path.trim();
        if path.is_empty() || tray_host::is_helper_executable(path) {
            continue;
        }
        if win.pid != 0 {
            by_pid.entry(win.pid).or_insert(win.hwnd);
        }
        by_path.entry(exe_lower(path)).or_insert(win.hwnd);
    }

    let mut apps = Vec::with_capacity(live.len());
    let mut seen_keys = std::collections::HashSet::new();
    for icon in live {
        if icon.hidden || icon.hwnd == 0 || icon.pid == 0 {
            continue;
        }
        let path = icon.exe_path.trim();
        if path.is_empty() || tray_host::is_helper_executable(path) {
            continue;
        }
        if !seen_keys.insert(icon.identity_key()) {
            continue;
        }
        let tooltip = clean_tooltip_line(Some(&icon.tooltip));
        let hwnd = by_pid
            .get(&icon.pid)
            .copied()
            .or_else(|| by_path.get(&exe_lower(path)).copied())
            .unwrap_or(0);
        let pin_key = icon.pin_key();
        apps.push(BackgroundApp {
            name: resolve_name(path, tooltip.as_deref()),
            tooltip,
            exe_path: path.to_owned(),
            hwnd,
            pid: icon.pid,
            key: (!pin_key.is_empty()).then_some(pin_key),
            tray_hwnd: icon.hwnd,
            tray_uid: Some(icon.uid),
            tray_guid: icon.guid,
            callback_message: icon.callback_message,
            tray_version: icon.version,
            registry_icon: None,
        });
    }
    apps.sort_by_key(|app| {
        (
            app.name.to_lowercase(),
            app.key.clone(),
            app.tray_hwnd,
            app.tray_uid,
        )
    });
    apps
}

/// Pure merge of live `Shell_NotifyIcon` observations with interactive
/// `NotifyIconSettings` fallback rows.
///
/// Live icons are authoritative (they carry exact `tray_hwnd`, `tray_uid`,
/// `callback_message`, and `tray_version`). Any interactive registry app that
/// did not re-register after `TaskbarCreated` (for example an elevated app or
/// an app that ignores `TaskbarCreated`) is preserved instead of being dropped,
/// while avoiding duplicates by GUID, `(exe_path, uid)`, or `exe_path`.
pub(crate) fn merge_live_and_registry_apps(
    live_apps: Vec<BackgroundApp>,
    registry_apps: Vec<BackgroundApp>,
) -> Vec<BackgroundApp> {
    if live_apps.is_empty() {
        return registry_apps;
    }
    let mut out = live_apps;
    for reg in registry_apps {
        let reg_exe = exe_lower(&reg.exe_path);
        let reg_guid = reg.tray_guid.as_deref().map(str::to_ascii_lowercase);
        let already_live = out.iter().any(|live| {
            let same_guid = reg_guid.is_some()
                && live.tray_guid.as_deref().map(str::to_ascii_lowercase) == reg_guid;
            let same_exe = !reg_exe.is_empty() && exe_lower(&live.exe_path) == reg_exe;
            let same_exe_and_uid = same_exe
                && match (live.tray_uid, reg.tray_uid) {
                    (Some(a), Some(b)) => a == b,
                    _ => true,
                };
            same_guid || same_exe_and_uid
        });
        if !already_live {
            out.push(reg);
        }
    }
    out.sort_by_key(|app| app.name.to_lowercase());
    out
}

/// Lists background apps after removing OpenTaskbar's own processes and descendants.
pub fn enumerate_background_apps() -> Vec<BackgroundApp> {
    enumerate_background_apps_with_artwork(true)
}

/// Identity-only listing for callers that never read tray artwork (periodic pin
/// validation): skips decoding every registry icon snapshot.
fn enumerate_background_apps_identity_only() -> Vec<BackgroundApp> {
    enumerate_background_apps_with_artwork(false)
}

fn enumerate_background_apps_with_artwork(with_artwork: bool) -> Vec<BackgroundApp> {
    let mut processes = RunningProcessMap::capture();
    let self_pid = std::process::id();
    let self_exe = current_exe_lower();
    let apps: Vec<BackgroundApp> =
        enumerate_background_apps_unfiltered(&mut processes, with_artwork)
            .into_iter()
            .filter(|app| !is_own_background_app(app, self_pid, self_exe, &processes.parent_by_pid))
            .collect();
    dedupe_background_rows(apps)
}

/// Final duplicate removal across live and registry rows.
///
/// Candidates are ordered by descending score first (with live rows strictly
/// ahead of registry-only rows) so the first accepted row in each duplicate
/// group is always the winner and discarded rows never mutate index maps or
/// overwrite a winner's tooltip.
fn dedupe_background_rows(apps: Vec<BackgroundApp>) -> Vec<BackgroundApp> {
    let is_live = |app: &BackgroundApp| app.tray_hwnd != 0 && app.callback_message != 0;
    let has_tooltip = |app: &BackgroundApp| {
        app.tooltip
            .as_deref()
            .is_some_and(|tooltip| !tooltip.trim().is_empty())
    };
    let score = |app: &BackgroundApp| {
        (
            u8::from(is_live(app)),
            u8::from(app.tray_hwnd != 0),
            u8::from(app.callback_message != 0),
            u8::from(app.hwnd != 0),
            u8::from(app.tray_guid.is_some()),
            u8::from(has_tooltip(app)),
            u8::from(app.tray_version.is_some()),
            u8::from(app.key.is_some()),
        )
    };

    let mut ranked: Vec<_> = apps
        .into_iter()
        .enumerate()
        .map(|(order, app)| (score(&app), order, app))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut out: Vec<BackgroundApp> = Vec::with_capacity(ranked.len());
    let mut live_seen: std::collections::HashSet<(String, usize, Option<u32>, Option<String>)> =
        std::collections::HashSet::new();
    let mut guid_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut exe_tooltip_seen: std::collections::HashSet<(String, String)> =
        std::collections::HashSet::new();
    let mut name_rows: HashMap<String, Vec<String>> = HashMap::new();
    let mut label_pairs_seen: std::collections::HashSet<(String, String)> =
        std::collections::HashSet::new();
    let mut empty_registry_seen: std::collections::HashSet<(String, u32)> =
        std::collections::HashSet::new();

    for (_, _, app) in ranked {
        let live = is_live(&app);
        let exe = exe_lower(&app.exe_path);
        let name = app.name.trim().to_lowercase();
        let tooltip = app
            .tooltip
            .as_deref()
            .map(|t| t.trim().to_lowercase())
            .unwrap_or_default();
        let guid = app
            .tray_guid
            .as_deref()
            .map(|g| g.trim().to_ascii_lowercase())
            .filter(|g| !g.is_empty());

        if live {
            let identity = (exe.clone(), app.tray_hwnd, app.tray_uid, guid.clone());
            if !live_seen.insert(identity) {
                continue;
            }
        }

        let is_duplicate = guid.as_deref().is_some_and(|g| guid_seen.contains(g))
            || (!tooltip.is_empty() && exe_tooltip_seen.contains(&(exe.clone(), tooltip.clone())))
            || (!name.is_empty()
                && name_rows.get(&name).is_some_and(|kept_tooltips| {
                    kept_tooltips.iter().any(|kept_tooltip| {
                        kept_tooltip.is_empty() || tooltip.is_empty() || *kept_tooltip == tooltip
                    })
                }))
            || (!name.is_empty()
                && !tooltip.is_empty()
                && label_pairs_seen.contains(&(tooltip.clone(), name.clone())))
            || (!live
                && name.is_empty()
                && tooltip.is_empty()
                && empty_registry_seen.contains(&(exe.clone(), app.pid)));

        if is_duplicate {
            continue;
        }

        if let Some(g) = guid {
            guid_seen.insert(g);
        }
        if !tooltip.is_empty() {
            exe_tooltip_seen.insert((exe.clone(), tooltip.clone()));
        }
        if !name.is_empty() {
            name_rows
                .entry(name.clone())
                .or_default()
                .push(tooltip.clone());
        }
        if !name.is_empty() && !tooltip.is_empty() {
            label_pairs_seen.insert((name, tooltip));
        } else if !live && name.is_empty() && tooltip.is_empty() {
            empty_registry_seen.insert((exe, app.pid));
        }
        out.push(app);
    }

    out.sort_by_key(|app| app.name.to_lowercase());
    out
}

fn enumerate_background_apps_unfiltered(
    processes: &mut RunningProcessMap,
    with_artwork: bool,
) -> Vec<BackgroundApp> {
    let windows: Vec<RunningWindow> = tracker::enumerate_windows();
    // Only eligible windows may become app rows, but the unfiltered snapshot is
    // kept for HWND fallback: a tray-only app's menu may live on a hidden HWND.
    let app_windows: Vec<RunningWindow> = windows
        .iter()
        .filter(|win| !is_utility_window(win.hwnd as HWND))
        .cloned()
        .collect();

    let live = live_tray::snapshot();
    let observed = live_tray::observed_pin_keys();
    let registry_icons = || {
        let icons = if with_artwork {
            tray_host::enumerate_tray_icons_with_artwork()
        } else {
            tray_host::enumerate_tray_icons()
        };
        icons
            .into_iter()
            .filter(|icon| {
                !observed.contains(&icon.key)
                    && !observed.contains(&tray_host::pin_key(
                        None,
                        Some(&icon.executable_path),
                        icon.uid,
                    ))
            })
            .collect()
    };
    let live_apps = if live.is_empty() {
        Vec::new()
    } else {
        let mut apps = build_background_apps_from_live(live, &app_windows, resolve_stable_app_name);
        let preferred = preferred_app_hwnds(&apps);
        apply_hwnd_fallback(&mut apps, &windows, &preferred);
        apps
    };

    // When the event-driven `live_tray` spy is running and has observed active
    // icons, it is the authoritative source of currently registered tray icons
    // (preventing historical `NotifyIconSettings` entries for browsers, shells,
    // or non-tray background processes from appearing as phantom tray icons).
    // Merge the full interactive-session registry snapshot so running apps that
    // missed `TaskbarCreated` remain visible even when Windows has not promoted them.
    if !live_apps.is_empty() {
        let registry_icons: Vec<_> = registry_icons();
        if registry_icons.is_empty() {
            return live_apps;
        }
        let mut reg_apps = merge_background_apps(registry_icons, app_windows);
        confirm_registry_tray_owners(&mut reg_apps, processes);
        attach_hwnd_fallbacks_with_snapshot(&mut reg_apps, &windows, processes);
        let mut reg_apps =
            filter_and_deduplicate_live_apps(reg_apps, |path| Path::new(path).exists());
        for app in &mut reg_apps {
            app.name = resolve_stable_app_name(&app.exe_path, app.tooltip.as_deref());
        }
        return merge_live_and_registry_apps(live_apps, reg_apps);
    }

    let mut registry_apps = merge_background_apps(registry_icons(), app_windows);
    confirm_registry_tray_owners(&mut registry_apps, processes);
    attach_hwnd_fallbacks_with_snapshot(&mut registry_apps, &windows, processes);
    let mut registry_apps =
        filter_and_deduplicate_live_apps(registry_apps, |path| Path::new(path).exists());
    for app in &mut registry_apps {
        app.name = resolve_stable_app_name(&app.exe_path, app.tooltip.as_deref());
    }
    registry_apps.sort_by_key(|app| app.name.to_lowercase());
    registry_apps
}

/// Title Qt (5 and 6) gives the hidden top-level window that receives its tray
/// icon callbacks (`qwindowssystemtrayicon.cpp`).
const QT_TRAY_WINDOW_TITLE: &str = "QTrayIconMessageWindow";
/// Qt's `MYWM_NOTIFYICON` tray callback message.
const QT_TRAY_CALLBACK_MESSAGE: u32 = WM_APP + 101;

static TRAY_ACTIVATION_GENERATION: AtomicUsize = AtomicUsize::new(0);

struct WindowActivation {
    generation: usize,
    owner: usize,
    hwnd: usize,
    pid: u32,
    path: String,
    result: mpsc::SyncSender<bool>,
}

static PENDING_WINDOW_ACTIVATION: Mutex<Option<WindowActivation>> = Mutex::new(None);

fn try_window_activation(
    owner: usize,
    hwnd: usize,
    pid: u32,
    path: &str,
    generation: usize,
) -> bool {
    if !verified_window(hwnd, pid, path) || !activation_is_current(generation) {
        return false;
    }
    let mut pending = PENDING_WINDOW_ACTIVATION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !activation_is_current(generation) {
        return false;
    }
    let mut owner_pid = 0;
    // SAFETY: validate the destination before posting a process-private message.
    unsafe { GetWindowThreadProcessId(owner as HWND, &mut owner_pid) };
    if owner_pid != std::process::id() {
        return false;
    }
    let (result, receiver) = mpsc::sync_channel(1);
    *pending = Some(WindowActivation {
        generation,
        owner,
        hwnd,
        pid,
        path: path.to_owned(),
        result,
    });
    // SAFETY: Only an integer generation is posted, never a borrowed pointer.
    let posted =
        unsafe { PostMessageW(owner as HWND, super::WM_APP_TRAY_ACTIVATE, generation, 0) != 0 };
    if !posted {
        *pending = None;
        return false;
    }
    drop(pending);

    // Only the worker waits. A successful message post does not establish
    // that the dock was able to activate the foreign window.
    if let Ok(activated) = receiver.recv_timeout(std::time::Duration::from_secs(2)) {
        return activated;
    }
    let mut pending = PENDING_WINDOW_ACTIVATION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if pending
        .as_ref()
        .is_some_and(|request| request.generation == generation && request.owner == owner)
    {
        *pending = None;
    }
    drop(pending);
    // If the dock completed the request just as the wait expired, honor its
    // result before attempting another activation route.
    receiver.try_recv().unwrap_or(false)
}

pub(super) fn finish_window_activation(owner: usize, generation: usize) {
    let mut pending = PENDING_WINDOW_ACTIVATION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if pending
        .as_ref()
        .is_none_or(|request| request.generation != generation || request.owner != owner)
    {
        return;
    }
    // Serialize completion with timeout cancellation so a worker cannot
    // start a fallback while the dock is still activating this window.
    if let Some(request) = pending.take() {
        let activated =
            restore_app_window(request.hwnd, request.pid, &request.path, request.generation);
        let _ = request.result.send(activated);
    }
}

fn next_activation_generation() -> usize {
    TRAY_ACTIVATION_GENERATION
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1)
}

fn activation_is_current(generation: usize) -> bool {
    TRAY_ACTIVATION_GENERATION.load(Ordering::Acquire) == generation
}

fn tray_cursor_position() -> POINT {
    let mut point = POINT::default();
    // SAFETY: point is a valid cursor position out parameter.
    unsafe { GetCursorPos(&mut point) };
    point
}

/// Discovery and cross-process activation can both block. Run them outside
/// the dock's window procedure, and discard superseded requests.
fn dispatch_tray_activation(
    generation: usize,
    keyboard_point: Option<POINT>,
    action: impl FnOnce(usize, POINT) + Send + 'static,
) {
    if !activation_is_current(generation) {
        return;
    }
    let point = keyboard_point.unwrap_or_else(tray_cursor_position);
    if let Err(error) = std::thread::Builder::new()
        .name("opentaskbar-tray-activation".into())
        .spawn(move || action(generation, point))
    {
        opentaskbar_core::log::warn(format!("Tray activation worker failed to start: {error}"));
        show_action_error(0, loc::t(loc::Key::ErrorOpenBackgroundApp));
    }
}

fn verified_window(hwnd: usize, pid: u32, path: &str) -> bool {
    if hwnd == 0 || pid == 0 {
        return false;
    }
    let mut owner = 0;
    // SAFETY: Windows validates the handle before returning its PID.
    unsafe { GetWindowThreadProcessId(hwnd as HWND, &mut owner) };
    owner == pid && process_image_path(pid).is_some_and(|image| image.eq_ignore_ascii_case(path))
}

fn restore_app_window(hwnd: usize, pid: u32, path: &str, generation: usize) -> bool {
    if !verified_window(hwnd, pid, path) || !activation_is_current(generation) {
        return false;
    }
    let hwnd = hwnd as HWND;
    // SAFETY: the handle was revalidated against the expected process. Async
    // restoration does not wait for a foreign app's window procedure.
    unsafe {
        let show = if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        request_window_foreground(
            IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0,
            GetForegroundWindow() == hwnd,
            || ShowWindowAsync(hwnd, show) != 0,
            || SetForegroundWindow(hwnd) != 0,
        )
    }
}

fn request_window_foreground(
    needs_show: bool,
    already_foreground: bool,
    show: impl FnOnce() -> bool,
    set_foreground: impl FnOnce() -> bool,
) -> bool {
    if needs_show {
        // ShowWindowAsync only acknowledges that restoration was requested.
        show();
    } else if already_foreground {
        return true;
    }
    set_foreground()
}

/// Resolve the originating dock's display before the menu owner can change.
fn owner_monitor(owner: usize) -> Option<opentaskbar_platform::monitors::MonitorInfo> {
    if owner == 0 {
        return None;
    }
    // SAFETY: the owner is a dock HWND captured while its menu was open.
    let monitor = unsafe { MonitorFromWindow(owner as HWND, MONITOR_DEFAULTTONULL) };
    if monitor.is_null() {
        return None;
    }
    crate::platform::win32::enumerate_display_monitors()
        .into_iter()
        .find(|display| display.handle == monitor as usize)
}

fn launch_app_from_owner(owner: usize, path: String) {
    if let Some(monitor) = owner_monitor(owner) {
        pins::launch_app_on_monitor(path, None, false, owner, monitor);
    } else {
        pins::launch_app(path, None, false);
    }
}

fn activate_or_relaunch(
    owner: usize,
    app: &BackgroundApp,
    generation: usize,
    double_click: Option<bool>,
    source_flyout: Option<flyout::LiveUpdateHandle>,
) {
    if let Some(double_click) = double_click
        && let Some(icon) = gesture_icon(app, &live_tray::snapshot())
        && post_primary_at_cursor(&icon, double_click)
    {
        return;
    }
    if app.pid != 0 {
        // SAFETY: the row's current process was identified by tray discovery.
        unsafe { AllowSetForegroundWindow(app.pid) };
    }
    let app = app.clone();
    dispatch_tray_activation(generation, None, move |generation, point| {
        activate_background_app(owner, app, generation, point, double_click, source_flyout);
    });
}

fn activate_background_app(
    owner: usize,
    mut app: BackgroundApp,
    generation: usize,
    point: POINT,
    double_click: Option<bool>,
    source_flyout: Option<flyout::LiveUpdateHandle>,
) {
    if !activation_is_current(generation) {
        return;
    }
    // The snapshot's visible HWND is the fast path. Recheck the owner/path
    // before restoring, since windows and PIDs can be recycled.
    let cached_window = (app.hwnd != 0 && unsafe { IsWindowVisible(app.hwnd as HWND) } != 0)
        .then_some((app.hwnd, app.pid));
    if double_click.is_none()
        && let Some((window, pid)) = cached_window
        && try_window_activation(owner, window, pid, &app.exe_path, generation)
    {
        return;
    }

    // A tray executable can have several processes (for example WeChat).
    // Resolve all exact matches in this session instead of assuming that the
    // first Toolhelp entry owns its actionable window or notification icon.
    let session = process_session_id(std::process::id());
    let verified_pid = app.pid != 0
        && (session.is_none() || process_session_id(app.pid) == session)
        && process_image_path(app.pid).is_some_and(|path| path.eq_ignore_ascii_case(&app.exe_path));
    let mut processes = RunningProcessMap::capture();
    let (resolved_pid, exact) = processes.resolve_live_pid(&app.exe_path);
    if !verified_pid && resolved_pid == 0 && !processes.by_file.is_empty() {
        if double_click.is_none() && activation_is_current(generation) {
            launch_app_from_owner(owner, app.exe_path);
        }
        return;
    }
    if !verified_pid && !exact {
        if double_click.is_none() && activation_is_current(generation) {
            show_action_error(0, loc::t(loc::Key::ErrorOpenBackgroundApp));
        }
        return;
    }
    let candidates = processes
        .by_file
        .get(&file_lower(&app.exe_path))
        .cloned()
        .unwrap_or_default();
    let wanted = exe_lower(&app.exe_path);
    let mut pids: Vec<u32> = candidates
        .into_iter()
        .filter(|&pid| session.is_none() || process_session_id(pid) == session)
        .filter(|&pid| processes.full_path_lower(pid) == Some(wanted.as_str()))
        .collect();
    if verified_pid && !pids.contains(&app.pid) {
        pids.push(app.pid);
    }
    if let Some(index) = pids.iter().position(|&pid| pid == app.pid) {
        pids.swap(0, index);
    }
    app.pid = pids.first().copied().unwrap_or(resolved_pid);

    let mut hidden_window = None;
    let activate_visible_window = |hidden_window: &mut Option<(usize, u32)>| {
        for &pid in &pids {
            let Some(window) = tracker::find_app_window(pid) else {
                continue;
            };
            // SAFETY: the window was just found for this verified process.
            if unsafe { IsWindowVisible(window as HWND) } != 0 {
                if (double_click.is_some() || cached_window != Some((window, pid)))
                    && try_window_activation(owner, window, pid, &app.exe_path, generation)
                {
                    return true;
                }
            } else if hidden_window.is_none() {
                *hidden_window = Some((window, pid));
            }
        }
        false
    };
    if double_click.is_none() && activate_visible_window(&mut hidden_window) {
        return;
    }
    // Open intent with only a hidden frame window (tray-resident apps such
    // as WinAuth): restore it directly instead of posting tray clicks the
    // app may ignore and then waiting on the slow Explorer forward / exe
    // relaunch fallback. find_app_window only returns titled frame windows
    // with a system menu as the hidden fallback, so this does not surface
    // helper windows. Gesture clicks (double_click.is_some()) keep the
    // tray-notification route so toggle-style apps still toggle.
    if double_click.is_none()
        && let Some((window, pid)) = hidden_window
        && try_window_activation(owner, window, pid, &app.exe_path, generation)
    {
        // Give the app a moment to actually show; if it re-hides itself
        // (some apps intercept the show), fall through to the tray route.
        std::thread::sleep(std::time::Duration::from_millis(120));
        if !activation_is_current(generation)
            || source_flyout
                .as_ref()
                .is_some_and(flyout::LiveUpdateHandle::is_closed)
        {
            return;
        }
        if unsafe { IsWindowVisible(window as HWND) } != 0 {
            return;
        }
    }
    // The process is verified running with the matching image path. Normally,
    // activation must reuse that instance (#425/#428).
    if !activation_is_current(generation) {
        return;
    }

    let target = ExplorerTrayTarget {
        tooltip: app.tooltip.as_deref(),
        name: &app.name,
        exe_path: &app.exe_path,
        pid: app.pid,
        hwnd: app.tray_hwnd,
        uid: app.tray_uid,
        guid: app.tray_guid.as_deref(),
    };
    let icons = live_tray::snapshot();
    let icon = gesture_icon(&app, &icons)
        .or_else(|| {
            let mut by_path = app.clone();
            by_path.pid = 0;
            matching_live_tray_icon(&by_path, &icons).cloned()
        })
        .filter(|icon| {
            !icon.hidden
                && icon.exe_path.eq_ignore_ascii_case(&app.exe_path)
                && pids.contains(&icon.pid)
        });
    let use_double_click = double_click.unwrap_or(false);
    let multiple_icons = icons
        .iter()
        .filter(|icon| !icon.hidden && icon.exe_path.eq_ignore_ascii_case(&app.exe_path))
        .take(2)
        .count()
        > 1;
    if icon.is_some_and(|icon| {
        activation_is_current(generation)
            && live_tray::post_tray_primary_activation(&icon, point, use_double_click)
                == TrayContextMenuResult::Posted
    }) {
        return;
    }
    if !multiple_icons && activation_is_current(generation) {
        let forward = || {
            let session = source_flyout.clone();
            let is_current = move || {
                activation_is_current(generation)
                    && session.as_ref().is_none_or(|handle| !handle.is_closed())
            };
            if use_double_click {
                explorer_tray::forward_explorer_tray_double_click(&target, point, is_current)
                    .is_forwarded()
            } else {
                explorer_tray::forward_explorer_tray_primary_activation(&target, point, is_current)
                    .is_forwarded()
            }
        };
        let forwarded = if use_double_click && let Some(session) = &source_flyout {
            session.with_native_tray_layer(forward)
        } else {
            forward()
        };
        if forwarded {
            return;
        }
    }
    if double_click.is_some() {
        let gesture_is_current = || {
            activation_is_current(generation)
                && source_flyout
                    .as_ref()
                    .is_none_or(|handle| !handle.is_closed())
        };
        if !gesture_is_current() {
            return;
        }
        // Explorer can lack a clickable native icon while the Windows taskbar
        // is hidden. Try visible windows first, then any hidden frame window
        // owned by the tray process, without spawning a second instance.
        if !multiple_icons && activate_visible_window(&mut hidden_window) {
            return;
        }
        if let Some((window, pid)) = hidden_window
            && try_window_activation(owner, window, pid, &app.exe_path, generation)
        {
            return;
        }
        if gesture_is_current() {
            show_action_error(0, loc::t(loc::Key::ErrorOpenBackgroundApp));
        }
        return;
    }
    if let Some((window, pid)) = hidden_window
        && try_window_activation(owner, window, pid, &app.exe_path, generation)
    {
        return;
    }
    // A verified running app may refuse or take time to restore. Starting a
    // second instance is not a valid recovery from that failure.
    if activation_is_current(generation) {
        show_action_error(0, loc::t(loc::Key::ErrorOpenBackgroundApp));
    }
}

/// Normalizes an executable path for exact case-insensitive matching without
/// touching the filesystem.
fn normalized_exe_path(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"');
    let lower = trimmed.replace('/', "\\").to_lowercase();
    if let Some(rest) = lower
        .strip_prefix(r"\\?\unc\")
        .or_else(|| lower.strip_prefix(r"\??\unc\"))
    {
        format!(r"\\{rest}")
    } else if let Some(rest) = lower
        .strip_prefix(r"\\?\")
        .or_else(|| lower.strip_prefix(r"\??\"))
    {
        rest.to_owned()
    } else {
        lower
    }
}

#[derive(Debug, PartialEq, Eq)]
enum LiveTrayWakeMatch<'a> {
    None,
    Unique(&'a LiveTrayIcon),
    Ambiguous,
}

fn classify_tray_wake_live_icon<'a>(
    icons: &'a [LiveTrayIcon],
    target_exe: &str,
) -> LiveTrayWakeMatch<'a> {
    let wanted = normalized_exe_path(target_exe);
    if wanted.is_empty() {
        return LiveTrayWakeMatch::None;
    }
    let mut matches = icons.iter().filter(|icon| {
        icon.pid != 0 && !icon.hidden && normalized_exe_path(&icon.exe_path) == wanted
    });
    match (matches.next(), matches.next()) {
        (Some(icon), None) => LiveTrayWakeMatch::Unique(icon),
        (Some(_), Some(_)) => LiveTrayWakeMatch::Ambiguous,
        (None, _) => LiveTrayWakeMatch::None,
    }
}

fn select_tray_wake_enumerated_app(
    apps: Vec<BackgroundApp>,
    target_exe: &str,
) -> Option<BackgroundApp> {
    let wanted = normalized_exe_path(target_exe);
    if wanted.is_empty() {
        return None;
    }
    let mut matches = apps
        .into_iter()
        .filter(|app| app.pid != 0 && normalized_exe_path(&app.exe_path) == wanted);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn has_running_process_exact(target_exe: &str) -> bool {
    let wanted_file = file_lower(target_exe);
    let wanted_full = normalized_exe_path(target_exe);
    if wanted_file.is_empty() || wanted_full.is_empty() {
        return false;
    }
    let mut processes = RunningProcessMap::capture();
    let Some(pids) = processes.by_file.get(&wanted_file).cloned() else {
        return false;
    };
    let current_session = process_session_id(std::process::id());
    pids.into_iter().any(|pid| {
        if current_session.is_some() && process_session_id(pid) != current_session {
            return false;
        }
        processes
            .full_path_lower(pid)
            .is_some_and(|image| normalized_exe_path(image) == wanted_full)
    })
}

/// Dock app-pin click for an app with no visible window: if the exact
/// executable is already running with a tray icon, wake that instance
/// through the tray activation route instead of executing the exe again
/// (which some apps treat as a fresh start). Returns `false` when the pin
/// cannot be tray-woken or the worker fails to spawn, so the caller launches
/// normally.
pub(super) fn try_wake_tray_resident(owner: usize, launch_path: &str) -> bool {
    if !pins::can_attempt_tray_wake(launch_path) {
        return false;
    }
    let launch_path = launch_path.trim().to_owned();
    let point = tray_cursor_position();
    if let Err(error) = std::thread::Builder::new()
        .name("opentaskbar-pin-wake".into())
        .spawn(move || {
            // Resolve `.lnk` shortcuts off the UI thread so slow, offline, or
            // network shortcuts never stall the dock window procedure.
            let Some(path) = pins::tray_wake_target_exe(&launch_path) else {
                launch_app_from_owner(owner, launch_path);
                return;
            };
            // Fast path: a single visible live-observed tray icon for the exact
            // normalized path needs no process scan or registry/window enumeration.
            let icons = live_tray::snapshot();
            let ambiguous_live = match classify_tray_wake_live_icon(&icons, &path) {
                LiveTrayWakeMatch::Unique(icon) => {
                    let app = BackgroundApp {
                        name: friendly_name(&icon.exe_path),
                        tooltip: Some(icon.tooltip.clone()),
                        exe_path: icon.exe_path.clone(),
                        hwnd: 0,
                        pid: icon.pid,
                        key: None,
                        tray_hwnd: icon.hwnd,
                        tray_uid: Some(icon.uid),
                        tray_guid: icon.guid.clone(),
                        callback_message: icon.callback_message,
                        tray_version: icon.version,
                        registry_icon: None,
                    };
                    // Open intent (None) restores a hidden frame window directly
                    // before falling back to tray posts, and still launches if the
                    // process exited after the snapshot.
                    let generation = next_activation_generation();
                    activate_background_app(owner, app, generation, point, None, None);
                    return;
                }
                LiveTrayWakeMatch::Ambiguous => true,
                LiveTrayWakeMatch::None => false,
            };
            // Avoid full registry/window enumeration when no exact process is
            // running or when the executable already has multiple visible icons.
            if !ambiguous_live
                && has_running_process_exact(&path)
                && let Some(app) = select_tray_wake_enumerated_app(
                    enumerate_background_apps_identity_only(),
                    &path,
                )
            {
                let generation = next_activation_generation();
                activate_background_app(owner, app, generation, point, None, None);
                return;
            }
            // Cold launch executes the original pin (shortcut included) so its
            // working directory and launch semantics are kept. Never gate this
            // on the shared tray-activation generation: clicking another pin
            // must not silently drop this pin's launch.
            launch_app_from_owner(owner, launch_path);
        })
    {
        opentaskbar_core::log::warn(format!("Pin tray-wake worker failed to start: {error}"));
        return false;
    }
    true
}

pub(super) fn open_pinned_app(owner_hwnd: usize, pin_key: &str) {
    open_pinned_app_for_generation(owner_hwnd, pin_key, next_activation_generation());
}

fn open_pinned_app_for_generation(owner_hwnd: usize, pin_key: &str, generation: usize) {
    if !activation_is_current(generation) {
        return;
    }
    if pin_key.trim().is_empty() {
        show_action_error(owner_hwnd, loc::t(loc::Key::ErrorOpenBackgroundApp));
        return;
    }
    let pin_key = pin_key.to_owned();
    dispatch_tray_activation(generation, None, move |generation, point| {
        open_pinned_app_worker(owner_hwnd, &pin_key, generation, point, None);
    });
}

fn post_primary_at_cursor(icon: &LiveTrayIcon, double_click: bool) -> bool {
    live_tray::post_tray_primary_activation(icon, tray_cursor_position(), double_click)
        == TrayContextMenuResult::Posted
}

fn activate_pinned_with(
    pin_key: &str,
    keyboard_point: Option<POINT>,
    post_live: impl FnOnce() -> bool,
    worker: impl FnOnce(&str, usize, POINT) + Send + 'static,
) {
    // Even a successful live post supersedes pending window restores.
    let generation = next_activation_generation();
    if post_live() {
        return;
    }
    let pin_key = pin_key.to_owned();
    dispatch_tray_activation(generation, keyboard_point, move |generation, point| {
        worker(&pin_key, generation, point);
    });
}

pub(super) fn click_pinned_app(owner: usize, pin_key: &str, double_click: bool) {
    activate_pinned_with(
        pin_key,
        None,
        || {
            live_pin_icon(&live_tray::snapshot(), pin_key)
                .is_some_and(|icon| post_primary_at_cursor(icon, double_click))
        },
        move |pin, generation, point| {
            open_pinned_app_worker(owner, pin, generation, point, Some(double_click));
        },
    );
}

fn open_pinned_app_worker(
    owner: usize,
    pin_key: &str,
    generation: usize,
    point: POINT,
    double_click: Option<bool>,
) {
    if let Some(app) =
        match_pinned_app(&enumerate_background_apps_identity_only(), pin_key).cloned()
    {
        activate_background_app(owner, app, generation, point, double_click, None);
        return;
    }
    if double_click.is_some() {
        return;
    }
    let path = tray_host::resolve_pin_path(pin_key).unwrap_or_else(|| pin_key.trim().to_owned());
    activate_background_app(
        owner,
        BackgroundApp {
            name: friendly_name(&path),
            exe_path: path,
            ..Default::default()
        },
        generation,
        point,
        None,
        None,
    );
}

pub(super) fn keyboard_activate_pinned_app(owner: usize, pin: &str, point: POINT) {
    activate_pinned_with(
        pin,
        Some(point),
        || {
            live_pin_icon(&live_tray::snapshot(), pin).is_some_and(|icon| {
                live_tray::post_tray_keyboard_activation(icon, point)
                    == TrayContextMenuResult::Posted
                    || live_tray::post_tray_primary_activation(icon, point, false)
                        == TrayContextMenuResult::Posted
            })
        },
        move |pin, generation, point| {
            open_pinned_app_worker(owner, pin, generation, point, Some(false));
        },
    );
}

/// Middle-click belongs to the registered notification icon.
pub(super) fn middle_click_pinned_app(pin_key: &str) {
    if let Some(icon) = live_pin_icon(&live_tray::snapshot(), pin_key) {
        let mut point = POINT::default();
        // SAFETY: point is a valid output parameter.
        unsafe { GetCursorPos(&mut point) };
        let _ = live_tray::post_tray_middle_click(icon, point);
    }
}

/// Pure match of a dock-pinned tray key (path or `guid:` registry key) against
/// the live background-app snapshot.
#[must_use]
pub(crate) fn live_pin_icon<'a>(icons: &'a [LiveTrayIcon], pin: &str) -> Option<&'a LiveTrayIcon> {
    let mut matches = icons.iter().filter(|icon| {
        tray_host::pin_keys_equal(pin, &icon.pin_key())
            || tray_host::pin_key_matches_path(pin, &icon.exe_path)
            || tray_host::pin_keys_equal(
                pin,
                &tray_host::pin_key(None, Some(&icon.exe_path), Some(icon.uid)),
            )
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(crate) fn fallback_active_pins(pins: &[String]) -> Vec<String> {
    if pins.is_empty() {
        return Vec::new();
    }
    let apps = enumerate_background_apps_identity_only();
    pins.iter()
        .filter(|pin| match_pinned_app(&apps, pin).is_some())
        .cloned()
        .collect()
}

/// Marks icon surfaces that hold live notification-area artwork.
pub(crate) const LIVE_PIN_KEY_PREFIX: &str = "tray-live:";

pub(crate) fn live_pin_surface_key(pin: &str) -> String {
    let mut key = String::new();
    live_pin_surface_key_into(pin, &mut key);
    key
}

/// Same key, written into an existing buffer so per-frame callers can keep it
/// across frames instead of formatting (and allocating) a new `String` each time.
pub(crate) fn live_pin_surface_key_into(pin: &str, out: &mut String) {
    out.clear();
    out.reserve(LIVE_PIN_KEY_PREFIX.len() + pin.len());
    out.push_str(LIVE_PIN_KEY_PREFIX);
    out.push_str(pin);
}

fn match_pinned_app<'a>(apps: &'a [BackgroundApp], pin_key: &str) -> Option<&'a BackgroundApp> {
    let mut matches = apps.iter().filter(|app| {
        tray_host::pin_key_matches_path(pin_key, &app.exe_path)
            || app.tray_uid.is_some_and(|uid| {
                tray_host::pin_keys_equal(
                    pin_key,
                    &tray_host::pin_key(None, Some(&app.exe_path), Some(uid)),
                )
            })
            || app
                .key
                .as_deref()
                .is_some_and(|key| tray_host::pin_keys_equal(pin_key, key))
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// Placement for native Win32/external menus anchored to a pinned dock tray icon.
#[derive(Clone, Copy)]
struct PinnedMenuPlacement {
    point: POINT,
    #[allow(dead_code)]
    align_bottom: bool,
    #[allow(dead_code)]
    align_right: bool,
}

/// Resolves the screen point and alignment for a pinned tray icon's native menu:
/// bottom dock menus anchor to the pill's top edge with `TPM_BOTTOMALIGN`, and
/// right-edge dock menus anchor to the pill's left edge with `TPM_RIGHTALIGN`.
#[must_use]
fn pinned_menu_anchor_point(
    click_point: POINT,
    anchor: Option<menu::MenuAnchor>,
) -> PinnedMenuPlacement {
    let Some(menu::MenuAnchor {
        visible_rect,
        edge: Some(edge),
    }) = anchor
    else {
        return PinnedMenuPlacement {
            point: click_point,
            align_bottom: false,
            align_right: false,
        };
    };
    match edge {
        menu::MenuEdge::Bottom => PinnedMenuPlacement {
            point: POINT {
                x: click_point.x,
                y: visible_rect.top,
            },
            align_bottom: true,
            align_right: false,
        },
        menu::MenuEdge::Top => PinnedMenuPlacement {
            point: POINT {
                x: click_point.x,
                y: visible_rect.bottom,
            },
            align_bottom: false,
            align_right: false,
        },
        menu::MenuEdge::Left => PinnedMenuPlacement {
            point: POINT {
                x: visible_rect.right,
                y: click_point.y,
            },
            align_bottom: false,
            align_right: false,
        },
        menu::MenuEdge::Right => PinnedMenuPlacement {
            point: POINT {
                x: visible_rect.left,
                y: click_point.y,
            },
            align_bottom: false,
            align_right: true,
        },
    }
}

/// Packs physical screen coordinates into a `NOTIFYICON_VERSION_4` `wParam`
/// (`MAKEWPARAM(x, y)`) so Qt tray callbacks position their menu at the icon.
#[must_use]
fn pack_point_wparam(point: POINT) -> usize {
    let x = usize::from(point.x as i16 as u16);
    let y = usize::from(point.y as i16 as u16);
    (y << 16) | x
}

/// Posts a right-click directly through the real `Shell_NotifyIcon` callback
/// captured by `live_tray` (exact `hWnd`, `uID`, `uCallbackMessage`, and
/// protocol `version`). Works universally for Steam, NVIDIA, Wallpaper Engine,
/// Tailscale, Discord, OBS, Microsoft 365, and all standard Win32/v4 tray apps.
fn post_live_tray_context_menu(app: &BackgroundApp, click_point: POINT) -> TrayContextMenuResult {
    if app.tray_hwnd == 0 || app.callback_message == 0 {
        return TrayContextMenuResult::Unavailable;
    }
    let live = LiveTrayIcon {
        hwnd: app.tray_hwnd,
        uid: app.tray_uid.unwrap_or(0),
        guid: app.tray_guid.clone(),
        callback_message: app.callback_message,
        version: app.tray_version,
        tooltip: app.tooltip.clone().unwrap_or_default(),
        image: None,
        hidden: false,
        pid: app.pid,
        exe_path: app.exe_path.clone(),
    };
    live_tray::post_tray_context_menu(&live, click_point)
}

/// Icon rebuilt from the row's own stored registration (`tray_hwnd`,
/// `tray_uid`, `callback_message`). Used when the live snapshot cannot be
/// matched to the row (registration predates the spy, or the icon was hydrated
/// into the row before the gesture). `pid` stays pinned to `app.pid` so
/// `live_tray::is_live_window_valid` verifies the HWND still belongs to the
/// same process instead of matching a recycled handle. `version` is kept
/// verbatim (`Option<u32>`) so legacy v0/v3 apps never receive v4 payloads and
/// unobserved versions stay `None`. `live_tray::snapshot()` omits `NIS_HIDDEN`
/// entries, so `hidden` cannot be verified from that snapshot alone; `false`
/// here represents only the stored registration and not overflow membership.
fn stored_tray_icon(app: &BackgroundApp) -> Option<LiveTrayIcon> {
    if app.pid == 0 || app.tray_hwnd == 0 || app.callback_message == 0 {
        return None;
    }
    Some(LiveTrayIcon {
        hwnd: app.tray_hwnd,
        uid: app.tray_uid.unwrap_or(0),
        guid: app.tray_guid.clone(),
        callback_message: app.callback_message,
        version: app.tray_version,
        tooltip: app.tooltip.clone().unwrap_or_default(),
        image: None,
        hidden: false,
        pid: app.pid,
        exe_path: app.exe_path.clone(),
    })
}

/// Only consult the previous Dock instance for a missing or incomplete callback.
fn gesture_icon(app: &BackgroundApp, icons: &[LiveTrayIcon]) -> Option<LiveTrayIcon> {
    let live = matching_live_tray_icon(app, icons);
    if let Some(icon) = live
        && icon.callback_message != 0
        && icon.version.is_some()
    {
        return Some(icon.clone());
    }
    live_tray::recovered_callback(
        app.pid,
        &app.exe_path,
        app.tray_hwnd,
        app.tray_uid,
        app.tray_guid.as_deref(),
    )
    .filter(|saved| {
        live.is_none_or(|icon| {
            icon.hwnd == saved.hwnd
                && icon.uid == saved.uid
                && icon.pid == saved.pid
                && icon.guid == saved.guid
                && (icon.callback_message == 0 || icon.callback_message == saved.callback_message)
                && (icon.version.is_none() || icon.version == saved.version)
        })
    })
    .or_else(|| live.cloned())
    .or_else(|| stored_tray_icon(app))
}

/// Matches a flyout row to a live notification icon without selecting an
/// arbitrary icon when an app owns multiple icons in one process.
fn matching_live_tray_icon<'a>(
    app: &BackgroundApp,
    icons: &'a [LiveTrayIcon],
) -> Option<&'a LiveTrayIcon> {
    let belongs_to_app = |icon: &LiveTrayIcon| {
        let pid_matches = app.pid != 0 && icon.pid == app.pid;
        let path_matches =
            !app.exe_path.is_empty() && icon.exe_path.eq_ignore_ascii_case(&app.exe_path);
        match (app.pid != 0, !app.exe_path.is_empty()) {
            (true, true) => pid_matches && path_matches,
            (true, false) => pid_matches,
            (false, true) => path_matches,
            (false, false) => false,
        }
    };
    let guid = app
        .tray_guid
        .as_deref()
        .or_else(|| app.key.as_deref().and_then(|key| key.strip_prefix("guid:")));
    if let Some(guid) = guid
        && let Some(icon) = icons.iter().find(|icon| {
            icon.guid
                .as_deref()
                .is_some_and(|candidate| candidate.eq_ignore_ascii_case(guid))
        })
    {
        return Some(icon);
    }
    if guid.is_some() {
        return None;
    }

    if app.tray_hwnd != 0 {
        let same_owner: Vec<_> = icons
            .iter()
            .filter(|icon| icon.hwnd == app.tray_hwnd && belongs_to_app(icon))
            .collect();
        if let Some(uid) = app.tray_uid
            && let Some(icon) = same_owner.iter().find(|icon| icon.uid == uid)
        {
            return Some(*icon);
        }
        if app.tray_uid.is_none() && same_owner.len() == 1 {
            return same_owner.first().copied();
        }
    }

    let process_matches: Vec<_> = icons.iter().filter(|icon| belongs_to_app(icon)).collect();

    if let Some(uid) = app.tray_uid {
        let same_uid: Vec<_> = process_matches
            .iter()
            .filter(|icon| icon.uid == uid)
            .collect();
        return (same_uid.len() == 1).then(|| *same_uid[0]);
    }

    (process_matches.len() == 1).then(|| process_matches[0])
}

/// Forwards the right-click to the app's button in Explorer's real
/// notification area through UI Automation, so the app opens its own tray menu.
/// This is the Store build's tray menu route (no `Shell_TrayWnd` observer) and
/// a community-build fallback when `live_tray` holds no registration for `app`.
/// Callers move the app's popup menu next to the Dock click afterwards.
fn forward_explorer_tray_menu(app: &BackgroundApp) -> bool {
    explorer_tray::forward_explorer_tray_context_menu(&ExplorerTrayTarget {
        tooltip: app.tooltip.as_deref(),
        name: &app.name,
        exe_path: &app.exe_path,
        pid: app.pid,
        hwnd: app.tray_hwnd,
        uid: app.tray_uid,
        guid: app.tray_guid.as_deref(),
    })
    .is_forwarded()
}

/// Opens the app's own menu for a right-clicked flyout icon and keeps the flyout
/// open behind it. `false` when the app offers no menu we can reach.
fn forward_native_menu(live_app: &BackgroundApp, click_point: POINT) -> bool {
    // 1) Real Windows notification-icon right-click protocol (exact owner
    // HWND, uID, uCallbackMessage, and version). Refresh the cached
    // tray handles first: restarted apps can keep the same PID/path while
    // replacing their owner HWND.
    let icons = live_tray::snapshot();
    let hydrated = gesture_icon(live_app, &icons).map(|icon| {
        let mut updated = live_app.clone();
        updated.tray_hwnd = icon.hwnd;
        updated.tray_uid = Some(icon.uid);
        updated.tray_guid.clone_from(&icon.guid);
        updated.callback_message = icon.callback_message;
        updated.tray_version = icon.version;
        updated
    });
    if let Some(app) = hydrated.as_ref() {
        match post_live_tray_context_menu(app, click_point) {
            TrayContextMenuResult::Posted => {
                flyout::hold_external_context_menu();
                return true;
            }
            TrayContextMenuResult::AccessDenied | TrayContextMenuResult::Unavailable => {}
        }
    }
    let app = hydrated.as_ref().unwrap_or(live_app);
    // 2) The app's button in Explorer's own tray via UI Automation (the
    // Store route; a community fallback when `live_tray` missed the icon).
    if forward_explorer_tray_menu(app) {
        flyout::hold_external_context_menu();
        place_external_menu_at(app.pid, click_point, Vec::new());
        return true;
    }
    // 3) Framework fallbacks for apps whose `NIM_ADD` pre-dated the spy
    // and that ignored the startup `TaskbarCreated` broadcast.
    if let Some(existing_popup_hwnds) = post_walk_tray_context_menu(app.pid) {
        flyout::hold_external_context_menu();
        place_external_menu_at(app.pid, click_point, existing_popup_hwnds);
        return true;
    }
    let posted = (app.pid != 0 && post_qt_tray_context_menu(app.pid, click_point))
        || post_electron_tray_menu(&app.exe_path);
    if posted {
        flyout::hold_external_context_menu();
    }
    posted
}

/// Builds the consistent fallback context menu for a flyout row when the app
/// exposes no native tray/window context menu or native delivery is blocked
/// (for example by UIPI for an elevated process).
#[must_use]
fn build_row_fallback_entries(
    has_window: bool,
    can_terminate: bool,
    pinned: bool,
) -> Vec<MenuEntry> {
    let pin_key = if pinned {
        loc::Key::UnpinTrayIcon
    } else {
        loc::Key::PinApplication
    };
    let [open_label, pin_label] = loc::t([loc::Key::Open, pin_key]);
    let mut entries = vec![MenuEntry::item(1, MenuIcon::Play, open_label)];
    if has_window {
        entries.push(MenuEntry::item(
            3,
            MenuIcon::Close,
            loc::t(loc::Key::CloseWindow),
        ));
    }
    if can_terminate {
        entries.push(MenuEntry::destructive(
            4,
            MenuIcon::Close,
            loc::t(loc::Key::Terminate),
        ));
    }
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::item(2, MenuIcon::Pin, pin_label));
    entries
}

/// Persistent pin identity, preferring the icon GUID or executable plus UID.
#[must_use]
fn canonical_row_pin_spec(app: Option<&BackgroundApp>, fallback_path: &str) -> String {
    if let Some(app) = app {
        if let Some(key) = app.key.as_deref()
            && (key.starts_with("guid:") || key.contains('|'))
        {
            return key.to_owned();
        }
        if !app.exe_path.trim().is_empty() {
            return app.exe_path.clone();
        }
    }
    fallback_path.to_owned()
}

/// Fallback menu for a pinned background icon on the dock when the app exposes
/// no Jump List, Win32 window menu, or Walk/Qt/Electron tray callback.
#[must_use]
fn build_pinned_fallback_entries(has_window: bool, can_terminate: bool) -> Vec<MenuEntry> {
    build_row_fallback_entries(has_window, can_terminate, true)
}

pub(super) fn show_pinned_app_menu(
    owner_hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    pin_key: &str,
    click_point: POINT,
    anchor: Option<menu::MenuAnchor>,
) -> bool {
    let apps = enumerate_background_apps();
    let app = match_pinned_app(&apps, pin_key).cloned();
    let exe_path = app
        .as_ref()
        .map(|app| app.exe_path.clone())
        .or_else(|| tray_host::resolve_pin_path(pin_key))
        .unwrap_or_else(|| pin_key.trim().to_owned());
    let mut live_hwnd = app.as_ref().map_or(0, |app| app.hwnd);
    let mut pid = app.as_ref().map_or(0, |app| app.pid);
    let mut hwnd_pid = if live_hwnd != 0 { pid } else { 0 };
    if (live_hwnd == 0 || pid == 0) && !exe_path.is_empty() {
        if let Some(win) = tracker::enumerate_windows()
            .into_iter()
            .find(|win| win.exe_path.eq_ignore_ascii_case(&exe_path))
        {
            if live_hwnd == 0 {
                live_hwnd = win.hwnd;
                hwnd_pid = win.pid;
            }
            if pid == 0 {
                pid = win.pid;
            }
        }
        if pid == 0 {
            let (resolved_pid, _) = RunningProcessMap::capture().resolve_live_pid(&exe_path);
            pid = resolved_pid;
        }
        if live_hwnd == 0 && pid != 0 {
            live_hwnd = tracker::find_app_window(pid).unwrap_or(0);
            if live_hwnd != 0 {
                hwnd_pid = pid;
            }
        }
    }

    let placement = pinned_menu_anchor_point(click_point, anchor);

    // 1) Real Windows notification-icon right-click protocol (exact owner HWND,
    // uID, uCallbackMessage, and version), then the app's button in Explorer's
    // own tray via UI Automation (the Store route; a community fallback when
    // `live_tray` missed the icon).
    if let Some(ref live_app) = app {
        if post_live_tray_context_menu(live_app, placement.point) == TrayContextMenuResult::Posted {
            return false;
        }
        if forward_explorer_tray_menu(live_app) {
            place_external_menu_at(live_app.pid, placement.point, Vec::new());
            return false;
        }
    }

    // 3) External framework tray menus (Walk/Tailscale, Qt/OBS, Electron/Chromium).
    if let Some(existing_popup_hwnds) = post_walk_tray_context_menu(pid) {
        place_external_menu_at(pid, placement.point, existing_popup_hwnds);
        return false;
    }
    if pid != 0 && post_qt_tray_context_menu(pid, placement.point) {
        return false;
    }
    if !exe_path.is_empty() && post_electron_tray_menu(&exe_path) {
        return false;
    }

    // 4) Fallback dock menu so every pinned background icon stays actionable
    // (Open / Close / Terminate / Unpin) even when the app exposes no native menu.
    let can_terminate = !is_protected_system_process(pid, &exe_path) && !exe_path.is_empty();
    let entries = build_pinned_fallback_entries(live_hwnd != 0, can_terminate);
    match menu::show_popup_menu_with_anchor(
        owner_hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    ) {
        Some(1) => open_pinned_app(owner_hwnd, pin_key),
        Some(2) => return true,
        Some(3) if live_hwnd != 0 && !close_window_if_matching(live_hwnd, hwnd_pid, &exe_path) => {
            show_action_error(owner_hwnd, loc::t(loc::Key::ErrorAppGracefulClose));
        }
        Some(4)
            if can_terminate
                && !terminate_pid(pid, &exe_path, app.as_ref().map_or(0, |a| a.tray_hwnd)) =>
        {
            show_action_error(owner_hwnd, loc::t(loc::Key::ErrorAppTerminateFailed));
        }
        _ => {}
    }
    false
}

/// Posts a right-click to a Qt app's tray callback so the app shows its own
/// context menu. Returns false when no Qt tray window belongs to `pid`.
fn post_qt_tray_context_menu(pid: u32, click_point: POINT) -> bool {
    if pid == 0 {
        return false;
    }
    let title: Vec<u16> = QT_TRAY_WINDOW_TITLE.encode_utf16().chain(Some(0)).collect();
    for parent in [std::ptr::null_mut(), HWND_MESSAGE] {
        let mut after: HWND = std::ptr::null_mut();
        loop {
            // SAFETY: `title` is NUL-terminated; `parent` is null (top-level) or HWND_MESSAGE.
            after = unsafe { FindWindowExW(parent, after, std::ptr::null(), title.as_ptr()) };
            if after.is_null() {
                break;
            }
            let mut owner_pid = 0;
            // SAFETY: `after` was just returned by `FindWindowExW`.
            unsafe { GetWindowThreadProcessId(after, &mut owner_pid) };
            if owner_pid != pid {
                continue;
            }
            // SAFETY: grant foreground activation so Qt's QMenu stays open, and pass
            // screen coordinates in `wParam` per `NOTIFYICON_VERSION_4`.
            return unsafe {
                AllowSetForegroundWindow(pid);
                PostMessageW(
                    after,
                    QT_TRAY_CALLBACK_MESSAGE,
                    pack_point_wparam(click_point),
                    WM_CONTEXTMENU as isize,
                ) != 0
            };
        }
    }
    false
}

/// Electron/Chromium tray callback message and the first icon id the host
/// assigns (`kNotifyIconMessage`, `kBaseIconId + 1` in Electron's source).
const ELECTRON_TRAY_MESSAGE: u32 = WM_APP + 1;
const ELECTRON_FIRST_ICON_ID: usize = 3;
/// `WM_RBUTTONDOWN`: Electron's host treats it as a single right click and pops
/// the app's own context menu.
const WM_RBUTTONDOWN_CODE: u32 = 0x0204;

/// Posts a right-click to an Electron/Chromium app's tray host so the app shows
/// its own native context menu, exactly like clicking its Explorer tray icon.
/// The host is a hidden window whose class ends in `NotifyIconHostWindow`
/// (`Electron_NotifyIconHostWindow`, `OwlElectron_…` in forks).
fn post_electron_tray_menu(exe_path: &str) -> bool {
    fn is_matching_host(hwnd: HWND, exe_path: &str) -> Option<u32> {
        let mut class = [0u16; 128];
        // SAFETY: `hwnd` is a candidate window returned by Win32 enumeration.
        let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
        if len <= 0 {
            return None;
        }
        let class = String::from_utf16_lossy(&class[..len as usize]).to_ascii_lowercase();
        if !class.contains("notifyiconhostwindow") {
            return None;
        }
        let mut pid = 0;
        // SAFETY: read-only PID query on a live window handle.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == 0
            || process_image_path(pid).is_none_or(|path| !path.eq_ignore_ascii_case(exe_path))
        {
            return None;
        }
        Some(pid)
    }

    struct Search<'a> {
        exe_path: &'a str,
        hwnd: HWND,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: EnumWindows invokes this synchronously while Search is alive.
        unsafe {
            let search = &mut *(lparam as *mut Search);
            if let Some(pid) = is_matching_host(hwnd, search.exe_path) {
                // Let the app's own SetForegroundWindow succeed before its menu opens.
                AllowSetForegroundWindow(pid);
                search.hwnd = hwnd;
                return 0;
            }
            1
        }
    }
    let mut search = Search {
        exe_path,
        hwnd: std::ptr::null_mut(),
    };
    // SAFETY: the callback only reads window/PID data and writes to `search`.
    unsafe { EnumWindows(Some(visit), (&raw mut search) as LPARAM) };
    // Some Chromium/Electron forks host their hidden notify window under HWND_MESSAGE,
    // which `EnumWindows` skips; fall back to scanning message-only windows.
    if search.hwnd.is_null() {
        let mut child: HWND = std::ptr::null_mut();
        loop {
            // SAFETY: walking HWND_MESSAGE children with null class/title filters.
            child =
                unsafe { FindWindowExW(HWND_MESSAGE, child, std::ptr::null(), std::ptr::null()) };
            if child.is_null() {
                break;
            }
            if let Some(pid) = is_matching_host(child, exe_path) {
                // SAFETY: granting foreground to the verified owner process.
                unsafe { AllowSetForegroundWindow(pid) };
                search.hwnd = child;
                break;
            }
        }
    }
    if search.hwnd.is_null() {
        return false;
    }
    // SAFETY: posting to the app's verified tray host window.
    unsafe {
        PostMessageW(
            search.hwnd,
            ELECTRON_TRAY_MESSAGE,
            ELECTRON_FIRST_ICON_ID,
            WM_RBUTTONDOWN_CODE as isize,
        ) != 0
    }
}

/// `lxn/walk` (Go) tray callback messages. Older walk uses `WM_APP` on the form
/// that owns the icon; the newer sink-window variant (used by Tailscale) uses
/// `WM_USER + 3` on its dedicated `WalkNotifyIconSink` window.
const WALK_LEGACY_TRAY_MESSAGE: u32 = WM_APP;
const WALK_SINK_TRAY_MESSAGE: u32 = WM_USER + 3;

/// Posts `WM_CONTEXTMENU` to a walk (Go) app's tray owner so the app shows its
/// own tray menu. Covers both the dedicated `WalkNotifyIconSink` window and the
/// older form that stores its `*NotifyIcon` in `GWLP_USERDATA` (ordinary walk
/// windows leave it zero, so only the real owner is messaged, sending the
/// message elsewhere would dereference a null NotifyIcon).
fn post_walk_tray_context_menu(pid: u32) -> Option<Vec<usize>> {
    if pid == 0 {
        return None;
    }
    struct Search {
        pid: u32,
        targets: Vec<(HWND, u32)>,
        existing_popup_hwnds: Vec<usize>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: EnumWindows invokes this synchronously while Search is alive;
        // only window/PID/class/user-data reads happen here.
        unsafe {
            let search = &mut *(lparam as *mut Search);
            let mut owner_pid = 0;
            GetWindowThreadProcessId(hwnd, &mut owner_pid);
            if owner_pid != search.pid {
                return 1;
            }
            let mut class = [0u16; 128];
            let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if len <= 0 {
                return 1;
            }
            let class = String::from_utf16_lossy(&class[..len as usize]);
            if class == "#32768" {
                search.existing_popup_hwnds.push(hwnd as usize);
                return 1;
            }
            let message = if class.contains("WalkNotifyIconSink") {
                WALK_SINK_TRAY_MESSAGE
            } else if (class.contains("Walk_MainWindow_Class")
                || class.contains("Walk_Dialog_Class"))
                && GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0
            {
                WALK_LEGACY_TRAY_MESSAGE
            } else {
                return 1;
            };
            search.targets.push((hwnd, message));
            1
        }
    }
    let mut search = Search {
        pid,
        targets: Vec::new(),
        existing_popup_hwnds: Vec::new(),
    };
    // SAFETY: the callback only reads window data and writes to `search`.
    unsafe { EnumWindows(Some(visit), (&raw mut search) as LPARAM) };
    for (target, message) in search.targets {
        let mut current_pid = 0;
        unsafe { GetWindowThreadProcessId(target, &mut current_pid) };
        if current_pid != pid {
            continue;
        }
        // Walk shows its menu with `SetForegroundWindow` first; grant the target
        // the right to raise it before posting.
        unsafe { AllowSetForegroundWindow(pid) };
        if unsafe { PostMessageW(target, message, 0, WM_CONTEXTMENU as isize) } != 0 {
            return Some(search.existing_popup_hwnds);
        }
    }
    None
}

/// Best-effort reposition of a just-opened external tray menu. Tailscale-style
/// tray apps anchor their menu to the real tray icon, which OpenTaskBar has
/// replaced and hidden, so it would otherwise pop up at the hidden tray corner.
/// Move the shell popup so its bottom-left sits at the row that was clicked.
fn place_external_menu_at(pid: u32, point: POINT, existing_popup_hwnds: Vec<usize>) {
    let should_spawn = {
        let mut state = EXTERNAL_MENU_PLACEMENT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        queue_external_menu_placement(
            &mut state,
            ExternalMenuPlacementRequest {
                pid,
                point,
                existing_popup_hwnds,
            },
        )
    };
    if !should_spawn {
        return;
    }
    if let Err(error) = std::thread::Builder::new()
        .name("opentaskbar-tray-menu-placement".to_owned())
        .spawn(external_menu_placement_worker)
    {
        {
            let mut state = EXTERNAL_MENU_PLACEMENT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.worker_running = false;
            state.pending = None;
        }
        opentaskbar_core::log::warn(format!(
            "Could not start external tray menu placement: {error}"
        ));
    }
}

fn try_place_external_menu_at(request: &ExternalMenuPlacementRequest) -> bool {
    let class: Vec<u16> = "#32768".encode_utf16().chain(Some(0)).collect();
    let mut after = std::ptr::null_mut();
    loop {
        // SAFETY: enumerate top-level shell popup-menu windows by class.
        let menu = unsafe {
            FindWindowExW(
                std::ptr::null_mut(),
                after,
                class.as_ptr(),
                std::ptr::null(),
            )
        };
        if menu.is_null() {
            return false;
        }
        after = menu;
        let mut owner_pid = 0;
        // SAFETY: the HWND came from FindWindowExW and PID is a valid out parameter.
        unsafe { GetWindowThreadProcessId(menu, &mut owner_pid) };
        // SAFETY: `menu` is a live top-level HWND returned by FindWindowExW.
        if unsafe { IsWindowVisible(menu) } == 0
            || !should_place_external_popup(
                menu as usize,
                owner_pid,
                request.pid,
                &request.existing_popup_hwnds,
            )
        {
            continue;
        }
        let mut rc = RECT::default();
        // SAFETY: `rc` is a valid out parameter for the menu's live window.
        if unsafe { GetWindowRect(menu, &mut rc) } == 0 {
            return false;
        }
        let width = rc.right - rc.left;
        let height = rc.bottom - rc.top;
        let monitor =
            crate::platform::win32::monitor_for_point_px(request.point.x, request.point.y);
        let x = request.point.x.min(monitor.right - width).max(monitor.left);
        let y = (request.point.y - height).max(monitor.top);
        // SAFETY: moving the newly created target process popup keeps its size and z-order.
        return unsafe {
            SetWindowPos(
                menu,
                std::ptr::null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            ) != 0
        };
    }
}

/// Re-verifies `hwnd` still belongs to `expected_pid` and `expected_exe` before
/// posting `WM_CLOSE`, preventing a stale HWND from closing an unrelated window
/// after a modal menu returns.
fn close_window_if_matching(hwnd: usize, expected_pid: u32, expected_exe: &str) -> bool {
    if hwnd == 0 || expected_pid == 0 {
        return false;
    }
    let hwnd = hwnd as HWND;
    let mut pid = 0;
    // SAFETY: `GetWindowThreadProcessId` validates the handle and writes into `pid`.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let same_process = pid == expected_pid
        && (expected_exe.is_empty()
            || process_image_path(pid).is_some_and(|path| path.eq_ignore_ascii_case(expected_exe)));
    // SAFETY: `hwnd` was just verified to belong to `expected_pid` / `expected_exe`.
    same_process && unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } != 0
}

pub(super) fn show_action_error(owner_hwnd: usize, message: &str) {
    let message: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = "OpenTaskbar".encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            owner_hwnd as HWND,
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING,
        )
    };
}

/// Opens `pid` for verification, waiting and termination after confirming it is
/// not a protected system process, still matches `expected_exe`, and (when
/// `tray_hwnd` is known) still owns that tray window. The returned handle pins
/// this process instance: Windows cannot recycle the PID while the handle is
/// open, so later waits and terminate calls cannot be redirected to an
/// unrelated process. The image path is re-checked through the handle itself.
fn open_verified_process(pid: u32, expected_exe: &str, tray_hwnd: usize) -> Option<HANDLE> {
    if pid == 0
        || is_protected_system_process(pid, expected_exe)
        || process_image_path(pid).is_none_or(|path| !path.eq_ignore_ascii_case(expected_exe))
    {
        return None;
    }
    if tray_hwnd != 0 {
        let mut owner_pid = 0u32;
        // SAFETY: `GetWindowThreadProcessId` validates the window handle safely.
        unsafe { GetWindowThreadProcessId(tray_hwnd as HWND, &mut owner_pid) };
        if owner_pid != pid {
            return None;
        }
    }
    // SAFETY: the access mask is a valid combination of process rights.
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE,
            0,
            pid,
        )
    };
    if handle.is_null() {
        return None;
    }
    if query_image_path(handle).is_none_or(|path| !path.eq_ignore_ascii_case(expected_exe)) {
        // SAFETY: `handle` was just opened by this function and is not used again.
        unsafe { CloseHandle(handle) };
        return None;
    }
    Some(handle)
}

/// Force-terminates `pid` after verifying its identity (see
/// [`open_verified_process`]). Used by the dock's pinned-app menu, which has no
/// flyout to report progress to. Returns `false` when there is no safe target or
/// the terminate request failed.
fn terminate_pid(pid: u32, expected_exe: &str, tray_hwnd: usize) -> bool {
    let Some(handle) = open_verified_process(pid, expected_exe, tray_hwnd) else {
        return false;
    };
    // SAFETY: the handle was verified to belong to the expected process.
    let terminated = unsafe { TerminateProcess(handle, 1) } != 0;
    // SAFETY: `handle` is owned by this function.
    unsafe { CloseHandle(handle) };
    terminated
}

/// How long a polite `WM_CLOSE` gets before the process is force-terminated.
const STOP_GRACEFUL_WAIT_MS: u32 = 1500;
/// How long the force-terminate request waits for the process to actually exit.
const STOP_FORCE_WAIT_MS: u32 = 3000;
/// Settling window before checking whether a supervisor relaunched the app.
const STOP_RESTART_GRACE_MS: u64 = 750;

/// Final state of one stop request. `Restarted` is deliberately distinct from
/// `Stopped`: Docker (and other supervisors) can relaunch a terminated child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopOutcome {
    Stopped,
    Restarted(u32),
    StillRunning,
    Failed,
}

/// Stop feedback shared between the flyout's update loop and its worker.
#[derive(Default)]
struct StopStatus {
    /// App name while a stop worker is acting on it.
    running: Option<String>,
    /// Last completed outcome, kept until the next stop request.
    last: Option<(String, StopOutcome)>,
}

struct StopRequest {
    pid: u32,
    exe_path: String,
    /// Top-level window used for the polite close attempt; `0` when unknown.
    hwnd: usize,
    tray_hwnd: usize,
    name: String,
    status: Arc<Mutex<StopStatus>>,
    update: flyout::LiveUpdateHandle,
}

/// Only one stop worker runs at a time; a second request is rejected instead of
/// queueing duplicate terminations.
static STOP_WORKER_BUSY: AtomicBool = AtomicBool::new(false);

/// Releases the single stop-worker slot even if the worker unwinds.
struct StopWorkerSlot;

impl Drop for StopWorkerSlot {
    fn drop(&mut self) {
        STOP_WORKER_BUSY.store(false, Ordering::Release);
    }
}

/// Live PIDs of `exe_path` in the current session, resolved through full image
/// paths so a same-named executable elsewhere is never mistaken for a restart.
fn running_pids_for_executable(exe_path: &str) -> HashSet<u32> {
    let mut processes = RunningProcessMap::capture();
    let wanted_file = file_lower(exe_path);
    let wanted_full = exe_lower(exe_path);
    let session = process_session_id(std::process::id());
    let candidates = processes
        .by_file
        .get(&wanted_file)
        .cloned()
        .unwrap_or_default();
    candidates
        .into_iter()
        .filter(|pid| session.is_none() || process_session_id(*pid) == session)
        .filter(|pid| processes.full_path_lower(*pid) == Some(wanted_full.as_str()))
        .collect()
}

/// Graceful close, bounded wait, force terminate, bounded wait, then a restart
/// check. Runs on the stop worker, never on the UI thread.
fn terminate_app_process(request: &StopRequest) -> StopOutcome {
    let Some(handle) = open_verified_process(request.pid, &request.exe_path, request.tray_hwnd)
    else {
        return StopOutcome::Failed;
    };
    // Record the executable's live PIDs before acting so a pre-existing helper
    // instance is not later misreported as a restart.
    let before = running_pids_for_executable(&request.exe_path);
    if request.hwnd != 0 {
        close_window_if_matching(request.hwnd, request.pid, &request.exe_path);
    }
    // SAFETY: `handle` has SYNCHRONIZE access and is owned by this function.
    let exited = unsafe { WaitForSingleObject(handle, STOP_GRACEFUL_WAIT_MS) } == WAIT_OBJECT_0;
    let terminated = if exited {
        true
    } else {
        // The handle pins the verified process instance, so this decision
        // cannot hit a recycled PID.
        // SAFETY: the handle has PROCESS_TERMINATE access to the verified process.
        let requested = (unsafe { TerminateProcess(handle, 1) }) != 0;
        if !requested {
            opentaskbar_core::log::warn(format!(
                "Tray stop could not terminate pid {}; waiting for it to exit",
                request.pid
            ));
        }
        // Even a refused request can race with a polite close that is still
        // completing, so always give the process the force window to exit.
        // SAFETY: the handle has SYNCHRONIZE access and is still open.
        (unsafe { WaitForSingleObject(handle, STOP_FORCE_WAIT_MS) }) == WAIT_OBJECT_0
    };
    // SAFETY: `handle` is owned by this function and no longer used.
    unsafe { CloseHandle(handle) };
    if !terminated {
        return StopOutcome::StillRunning;
    }
    // A supervisor can relaunch the app immediately after its child exits;
    // give it a moment so the report matches what the user will see.
    std::thread::sleep(std::time::Duration::from_millis(STOP_RESTART_GRACE_MS));
    let restarted = running_pids_for_executable(&request.exe_path)
        .into_iter()
        .filter(|pid| !before.contains(pid))
        .find(|pid| *pid != request.pid);
    match restarted {
        Some(pid) => StopOutcome::Restarted(pid),
        None => StopOutcome::Stopped,
    }
}

fn request_app_stop(request: StopRequest) -> bool {
    if STOP_WORKER_BUSY.swap(true, Ordering::AcqRel) {
        return false;
    }
    let update = request.update.clone();
    let status = request.status.clone();
    let name = request.name.clone();
    let spawned = std::thread::Builder::new()
        .name("opentaskbar-tray-stop".to_owned())
        .spawn(move || {
            let _slot = StopWorkerSlot;
            let outcome = terminate_app_process(&request);
            let mut status = status
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            status.running = None;
            status.last = Some((name, outcome));
            drop(status);
            update.notify();
        });
    if let Err(error) = spawned {
        STOP_WORKER_BUSY.store(false, Ordering::Release);
        opentaskbar_core::log::warn(format!("Tray stop worker failed to start: {error}"));
        return false;
    }
    true
}

/// Starts an asynchronous, identity-verified stop for `app` and records its
/// progress in `status`. Returns `false` when another stop is already running.
fn begin_stop(
    app: &BackgroundApp,
    hwnd: usize,
    name: String,
    status: &Arc<Mutex<StopStatus>>,
    update: &flyout::LiveUpdateHandle,
) -> bool {
    {
        let mut status = status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if status.running.is_some() {
            return false;
        }
        status.running = Some(name.clone());
        status.last = None;
    }
    let request = StopRequest {
        pid: app.pid,
        exe_path: app.exe_path.clone(),
        hwnd,
        tray_hwnd: app.tray_hwnd,
        name: name.clone(),
        status: status.clone(),
        update: update.clone(),
    };
    if request_app_stop(request) {
        return true;
    }
    let mut status = status
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    status.running = None;
    status.last = Some((name, StopOutcome::Failed));
    false
}

fn stop_status_note(status: &StopStatus) -> Option<String> {
    if let Some(name) = status.running.as_deref() {
        return Some(loc::t(loc::Key::TrayStopping.arg(name)));
    }
    status.last.as_ref().map(|(name, outcome)| match outcome {
        StopOutcome::Stopped => loc::t(loc::Key::TrayStopSucceeded.arg(name)),
        StopOutcome::Restarted(pid) => {
            loc::t(loc::Key::TrayStopRestarted.args(&[name, &pid.to_string()]))
        }
        StopOutcome::StillRunning | StopOutcome::Failed => {
            loc::t(loc::Key::ErrorAppTerminateFailed).to_owned()
        }
    })
}

/// Builds the current flyout spec from discovery state and stop feedback.
/// Locks are always taken in the order state -> status.
fn build_live_tray_spec(
    state: &Mutex<TrayDiscoveryState>,
    stop_status: &Mutex<StopStatus>,
    is_dark: bool,
) -> FlyoutSpec {
    let state = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let snapshot = match &*state {
        TrayDiscoveryState::Ready(snapshot) => Some(snapshot),
        _ => None,
    };
    let mut spec = build_tray_flyout_spec(snapshot, &state, is_dark);
    drop(state);
    let status = stop_status
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(note) = stop_status_note(&status) {
        spec.blocks.push(FlyoutBlock::Note(Cow::Owned(note)));
    }
    spec
}

/// Moves pinned rows to the front of the background-app menu. The sort is
/// stable, so pinned and unpinned rows each keep their relative order.
fn sort_pinned_tray_rows_to_front(rows: &mut [TrayFlyoutRow], pinned_paths: &[String]) {
    rows.sort_by_key(|row| {
        !pinned_paths.iter().any(|pin| {
            tray_host::pin_key_matches_path(pin, &row.path)
                || row
                    .key
                    .as_deref()
                    .is_some_and(|key| tray_host::pin_keys_equal(pin, key))
        })
    });
}

fn build_tray_flyout_rows(
    apps: &[BackgroundApp],
    pinned_paths: &[String],
    pins_in_flyout_only: bool,
) -> Vec<TrayFlyoutRow> {
    let mut rows: Vec<TrayFlyoutRow> = apps
        .iter()
        .map(|app| TrayFlyoutRow {
            path: app.exe_path.clone(),
            app: Some(app.clone()),
            key: app.key.clone(),
        })
        .collect();
    if pins_in_flyout_only {
        sort_pinned_tray_rows_to_front(&mut rows, pinned_paths);
    }
    rows
}

/// The row's current artwork: the live notification icon when one matches,
/// then the registry snapshot, then the executable's icon.
fn has_visible_pixels(image: &opentaskbar_platform::icon_cache::RawIcon) -> bool {
    image.width > 0
        && image.height > 0
        && image.pixels.as_chunks::<4>().0.iter().any(|px| px[3] > 8)
}

fn row_icon(
    row: &TrayFlyoutRow,
    live_icons: &[LiveTrayIcon],
    snapshot: &TrayFlyoutSnapshot,
) -> Option<FlyoutIcon> {
    row.app
        .as_ref()
        .and_then(|app| matching_live_tray_icon(app, live_icons))
        .and_then(|icon| icon.image.as_ref())
        .filter(|image| has_visible_pixels(image))
        .or_else(|| {
            row.app
                .as_ref()
                .and_then(|app| app.registry_icon.as_ref())
                .filter(|image| has_visible_pixels(image))
        })
        .map(|image| FlyoutIcon {
            width: image.width,
            height: image.height,
            bgra: image.pixels.clone(),
        })
        .or_else(|| snapshot.icons.get(&row.path).cloned())
}

/// Largest per-pixel channel difference before a pixel counts as coloured. Leaves room for
/// rounding and slight neutral tinting.
const MAX_GREY_CHROMA: u8 = 8;
/// Largest channel difference within a glyph of a single grey tone. Leaves room for
/// resampling noise.
const MAX_TONE_SPREAD: u8 = 32;
/// Pixels with less alpha show too little of their colour to count.
const MIN_TONE_ALPHA: u8 = 32;
/// A glyph with less contrast than this is hard to find on the panel.
const MIN_GLYPH_CONTRAST: f64 = 2.0;

/// The grey tone all visible pixels share. `None` for artwork with colours or several tones,
/// such as a logo with a status badge.
fn single_grey_tone(bgra: &[u8]) -> Option<u8> {
    let mut darkest = u8::MAX;
    let mut lightest = u8::MIN;
    for &[b, g, r, alpha] in bgra.as_chunks::<4>().0 {
        if alpha < MIN_TONE_ALPHA {
            continue;
        }
        let low = b.min(g).min(r);
        let high = b.max(g).max(r);
        if high - low > MAX_GREY_CHROMA {
            return None;
        }
        darkest = darkest.min(low);
        lightest = lightest.max(high);
    }
    let spread = lightest.checked_sub(darkest)?;
    (spread <= MAX_TONE_SPREAD).then(|| darkest.midpoint(lightest))
}

/// Repaints a glyph of a single grey tone in the text colour when it would vanish into the
/// panel, such as a black logo on a dark one. Other artwork stays as the app drew it.
fn readable_icon(icon: FlyoutIcon, is_dark: bool) -> FlyoutIcon {
    // A contrast theme sets the colours of the panel whatever the app theme is.
    let (ink, panel) = crate::platform::win32::forced_window_colors().unwrap_or_else(|| {
        let palette = crate::design::active_palette(is_dark);
        (palette.text_primary, palette.surface)
    });
    readable_on(icon, ink, panel)
}

fn readable_on(icon: FlyoutIcon, ink: Rgb, panel: Rgb) -> FlyoutIcon {
    let vanishes = single_grey_tone(&icon.bgra).is_some_and(|tone| {
        Rgba::from_rgb(tone, tone, tone).contrast_ratio(Rgba::from_rgb(panel.0, panel.1, panel.2))
            < MIN_GLYPH_CONTRAST
    });
    if !vanishes {
        return icon;
    }
    let mut bgra = icon.bgra.to_vec();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel[..3].copy_from_slice(&[ink.2, ink.1, ink.0]);
    }
    FlyoutIcon {
        bgra: bgra.into(),
        ..icon
    }
}

fn row_title(row: &TrayFlyoutRow) -> String {
    row.app
        .as_ref()
        .map_or_else(|| friendly_name(&row.path), |app| app.name.clone())
}

fn tray_grid_cells(
    snapshot: &TrayFlyoutSnapshot,
    live_icons: &[LiveTrayIcon],
    is_dark: bool,
) -> Vec<TrayIconCell> {
    let titles: Vec<String> = snapshot.rows.iter().map(row_title).collect();
    snapshot
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let title = &titles[index];
            // Several icons of one app share its name; their own tooltip text
            // is what tells them apart.
            let shared = titles.iter().filter(|other| *other == title).count() > 1;
            let tooltip = row.app.as_ref().filter(|_| shared).and_then(|app| {
                let live = matching_live_tray_icon(app, live_icons)
                    .and_then(|icon| clean_tooltip_line(Some(&icon.tooltip)));
                live.or_else(|| app.tooltip.clone())
            });
            TrayIconCell {
                id: APP_ICON_ID_BASE + index as u32,
                identity: Some(row.gesture_identity()),
                name: tooltip.unwrap_or_else(|| title.clone()),
                icon: row_icon(row, live_icons, snapshot).map(|icon| readable_icon(icon, is_dark)),
            }
        })
        .collect()
}

fn tray_note(snapshot: Option<&TrayFlyoutSnapshot>, state: &TrayDiscoveryState) -> FlyoutBlock {
    FlyoutBlock::Note(Cow::Borrowed(loc::t(match state {
        _ if snapshot.is_some() => loc::Key::TrayEmpty,
        TrayDiscoveryState::Loading => loc::Key::QuickLoading,
        TrayDiscoveryState::Failed => loc::Key::SystemDataUnavailable,
        TrayDiscoveryState::Ready(_) => loc::Key::TrayEmpty,
    })))
}

/// Tooltip of the dock button: the panel name and how to reach our own icon menu,
/// which an app with a native menu otherwise hides.
pub(super) fn button_tooltip() -> String {
    let [name, hint] = loc::t([loc::Key::TrayApps, loc::Key::TrayMenuHint]);
    format!("{name}\n{hint}")
}

/// One icon per background app, side by side; a note stands in while there is
/// nothing to show.
fn build_tray_flyout_spec(
    snapshot: Option<&TrayFlyoutSnapshot>,
    state: &TrayDiscoveryState,
    is_dark: bool,
) -> FlyoutSpec {
    let content =
        match snapshot {
            Some(snapshot) if !snapshot.rows.is_empty() => FlyoutBlock::TrayIconGrid(
                tray_grid_cells(snapshot, &live_tray::cached_snapshot(), is_dark),
            ),
            _ => tray_note(snapshot, state),
        };
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 336.0,
        blocks: vec![content],
    }
}

/// Opens our shared `DockFlyout` for Background Apps with icons, scroll overflow, and right-click menu.
/// Live updates also refresh the dock through the caller's existing mutable borrow.
/// Returns any mutations still pending when the popup closes.
pub(super) enum TrayDockUpdate {
    Pins(Vec<(String, bool)>),
    OwnerMessage {
        message: u32,
        wparam: usize,
        lparam: isize,
    },
}

pub(super) fn open_background_apps_flyout(
    owner_hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    anchor_center_x_px: i32,
    anchor_bottom_y_px: i32,
    edge: flyout::FlyoutEdge,
    on_dock_update: &mut dyn FnMut(TrayDockUpdate),
) -> Vec<(String, bool)> {
    let pinned_paths = Arc::new(Mutex::new(settings.user_pinned_background_apps.clone()));
    let pins_in_flyout_only = tray_pins_in_flyout_only(settings);
    let initial_pins = pinned_paths
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let cached = cached_tray_snapshot(&initial_pins, pins_in_flyout_only);
    let live_rows = Arc::new(Mutex::new(
        cached
            .as_ref()
            .map_or_else(Vec::new, |snap| snap.rows.clone()),
    ));
    let initial_spec =
        build_tray_flyout_spec(cached.as_ref(), &TrayDiscoveryState::Loading, is_dark);
    let initial_state = cached.map_or(TrayDiscoveryState::Loading, TrayDiscoveryState::Ready);
    let state = Arc::new(Mutex::new(initial_state));
    let stop_status: Arc<Mutex<StopStatus>> = Arc::new(Mutex::new(StopStatus::default()));
    let update = flyout::LiveUpdateHandle::new();
    flyout::set_next_live_update_handle(Some(update.clone()));
    if !request_tray_snapshot(TraySnapshotRequest {
        pinned_paths: initial_pins,
        pins_in_flyout_only,
        state: state.clone(),
        update: update.clone(),
    }) {
        let mut guard = state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(*guard, TrayDiscoveryState::Loading) {
            *guard = TrayDiscoveryState::Failed;
        }
        drop(guard);
        update.notify();
    }
    let pinned_spec_for =
        |pins: &[String], rows: &[TrayFlyoutRow], index: usize, path: &str| -> Option<String> {
            let key = rows.get(index).and_then(|row| row.key.as_deref());
            pins.iter()
                .find(|pin| {
                    tray_host::pin_key_matches_path(pin, path)
                        || key.is_some_and(|key| tray_host::pin_keys_equal(pin, key))
                })
                .cloned()
        };
    let toggle_pin_in_place = |pins: &mut Vec<String>,
                               changes: &mut Vec<(String, bool)>,
                               rows: &[TrayFlyoutRow],
                               index: usize,
                               app: Option<&BackgroundApp>,
                               path: &str| {
        let existing = pinned_spec_for(pins, rows, index, path);
        let was_pinned = existing.is_some();
        let pin_spec = existing.unwrap_or_else(|| canonical_row_pin_spec(app, path));
        if was_pinned {
            pins.retain(|p| {
                !tray_host::pin_keys_equal(p, &pin_spec)
                    && !tray_host::pin_key_matches_path(p, path)
            });
        } else if !pins.iter().any(|p| {
            tray_host::pin_keys_equal(p, &pin_spec) || tray_host::pin_key_matches_path(p, path)
        }) {
            pins.push(pin_spec.clone());
        }
        changes.push((pin_spec, !was_pinned));
        update.notify();
    };

    let pin_changes: Arc<Mutex<Vec<(String, bool)>>> = Arc::new(Mutex::new(Vec::new()));
    let rc_pins = pinned_paths.clone();
    let rc_changes = pin_changes.clone();
    let rc_update = update.clone();
    let mut handle_right_click = |id: u32| -> bool {
        let Some(index) = app_icon_index(id) else {
            return false;
        };
        let rows = live_rows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some(row) = rows.get(index) else {
            return false;
        };
        // A row inside the flyout is not on the dock pill: the native menu is
        // cursor-anchored next to the row that was right-clicked. Capture the
        // click point synchronously (the cursor has not moved yet while this
        // WM_RBUTTONUP handler runs) so the menu cannot drift afterwards.
        let (x, y) = flyout::secondary_anchor_point();
        let click_point = POINT { x, y };

        let exe_path = row
            .app
            .as_ref()
            .map_or(row.path.as_str(), |app| app.exe_path.as_str());
        let live_app = row.app.as_ref();
        let live_hwnd = live_app.map_or(0, |app| app.hwnd);
        let pinned = {
            let pins = rc_pins
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            pinned_spec_for(&pins, &rows, index, exe_path).is_some()
        };

        // Ctrl asks for our own menu: the only place to pin or stop an app whose
        // icon answers with a native menu.
        // SAFETY: GetKeyState has no preconditions.
        let own_menu = unsafe { GetKeyState(i32::from(VK_CONTROL)) } < 0;
        if !own_menu && live_app.is_some_and(|app| forward_native_menu(app, click_point)) {
            return false;
        }

        // Our own menu, also when the app exposes no native tray or window
        // context menu (or native delivery was blocked by UIPI).
        let pid = live_app.as_ref().map_or(0, |a| a.pid);
        let can_terminate = !is_protected_system_process(pid, exe_path) && !exe_path.is_empty();
        let fallback_entries = build_row_fallback_entries(live_hwnd != 0, can_terminate, pinned);
        let chosen = menu::with_explicit_menu_origin(click_point, None, || {
            menu::show_popup_menu_with_anchor(
                owner_hwnd,
                is_dark,
                &fallback_entries,
                BorderStyle::from_menu_settings(is_dark, settings),
                None,
            )
        });
        match chosen {
            Some(1) => {
                if let Some(app) = live_app.as_ref() {
                    activate_or_relaunch(owner_hwnd, app, next_activation_generation(), None, None);
                } else {
                    open_pinned_app(owner_hwnd, exe_path);
                }
            }
            Some(2) => {
                let mut pins = rc_pins
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut changes = rc_changes
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                toggle_pin_in_place(&mut pins, &mut changes, &rows, index, live_app, exe_path);
                drop(changes);
                drop(pins);
                rc_update.notify();
                return false;
            }
            Some(3) if live_hwnd != 0 && !close_window_if_matching(live_hwnd, pid, exe_path) => {
                show_action_error(owner_hwnd, loc::t(loc::Key::ErrorAppGracefulClose));
            }
            Some(4) if can_terminate => {
                if let Some(app) = live_app {
                    begin_stop(app, app.hwnd, row_title(row), &stop_status, &rc_update);
                }
            }
            _ => {}
        }
        false
    };

    // `FlyoutOptions::tray()` arms the #32768 retention hook so the target
    // application's native context menu can stay open over this flyout.
    let live_state = state.clone();
    let live_rows_for_update = live_rows.clone();
    let live_pinned_paths = pinned_paths.clone();
    let live_pin_changes = pin_changes.clone();
    let mut observed_icons: std::collections::HashSet<_> = live_tray::cached_snapshot()
        .iter()
        .map(LiveTrayIcon::identity_key)
        .collect();
    let mut observed_stop: Option<(String, StopOutcome)> = None;
    let mut handle_live_update = |ev| match ev {
        flyout::LiveEvent::Click(id) | flyout::LiveEvent::DoubleClick(id) => {
            let double_click = matches!(ev, flyout::LiveEvent::DoubleClick(_));
            let row = app_icon_index(id).and_then(|index| {
                live_rows_for_update
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(index)
                    .cloned()
            });
            let Some(row) = row else {
                return flyout::LiveOutcome::KeepOpen;
            };
            // A non-running pin receives one launch request on the first
            // release, even if the user immediately clicks it again.
            if row.app.is_none() && double_click {
                return flyout::LiveOutcome::KeepOpen;
            }
            // Invalidate any earlier activation of this or another tray
            // row before attempting the new request.
            let generation = next_activation_generation();
            // SAFETY: keep the foreground permission provided by the
            // user's click for the activation worker.
            unsafe { AllowSetForegroundWindow(std::process::id()) };
            // Forward either gesture immediately and keep the notification
            // overflow available until the user actually dismisses it.
            if let Some(app) = row.app.as_ref() {
                activate_or_relaunch(
                    owner_hwnd,
                    app,
                    generation,
                    Some(double_click),
                    Some(update.clone()),
                );
            }
            flyout::LiveOutcome::KeepOpen
        }
        flyout::LiveEvent::TrayOwnerMessage {
            message,
            wparam,
            lparam,
        } => {
            on_dock_update(TrayDockUpdate::OwnerMessage {
                message,
                wparam,
                lparam,
            });
            flyout::LiveOutcome::KeepOpen
        }
        flyout::LiveEvent::Update => {
            let changes = std::mem::take(
                &mut *live_pin_changes
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            on_dock_update(TrayDockUpdate::Pins(changes));
            let current_icons: std::collections::HashSet<_> = live_tray::cached_snapshot()
                .iter()
                .map(LiveTrayIcon::identity_key)
                .collect();
            let stop_changed = stop_status
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .last
                != observed_stop;
            if current_icons != observed_icons || stop_changed {
                observed_icons = current_icons;
                if stop_changed {
                    observed_stop.clone_from(
                        &stop_status
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .last,
                    );
                }
                let pins = live_pinned_paths
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                request_tray_snapshot(TraySnapshotRequest {
                    pinned_paths: pins,
                    pins_in_flyout_only,
                    state: live_state.clone(),
                    update: update.clone(),
                });
            }
            {
                let state = live_state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let TrayDiscoveryState::Ready(snapshot) = &*state {
                    live_rows_for_update
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clone_from(&snapshot.rows);
                }
            }
            flyout::LiveOutcome::Update(build_live_tray_spec(&live_state, &stop_status, is_dark))
        }
        _ => flyout::LiveOutcome::Close,
    };
    let action = flyout::show_flyout_interactive_live_with_options(
        "tray",
        owner_hwnd,
        is_dark,
        anchor_center_x_px,
        anchor_bottom_y_px,
        initial_spec,
        Some(&mut handle_right_click),
        BorderStyle::from_menu_settings(is_dark, settings),
        FlyoutOptions::tray().with_edge(edge),
        &mut handle_live_update,
    );
    if let Some(FlyoutAction::Primary(id)) = action
        && let Some(index) = app_icon_index(id)
    {
        let row = live_rows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(index)
            .cloned();
        if let Some(row) = row {
            let generation = next_activation_generation();
            if let Some(app) = row.app.as_ref() {
                activate_or_relaunch(owner_hwnd, app, generation, Some(false), None);
            } else {
                open_pinned_app_for_generation(owner_hwnd, &row.path, generation);
            }
        }
    }
    pin_changes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod name_cache_tests {
    use super::{NAME_CACHE_CAPACITY, NameCache, active_name_keys};

    #[test]
    fn name_cache_evicts_at_capacity_and_touches_on_read() {
        assert_eq!(NAME_CACHE_CAPACITY, 256);
        let mut cache = NameCache::new(2);
        cache.insert("a".to_owned(), 1);
        cache.insert("b".to_owned(), 2);
        assert_eq!(cache.get("a"), Some(1));
        cache.insert("c".to_owned(), 3);
        assert_eq!(cache.get("b"), None, "the least recently read key leaves");
        assert_eq!(cache.get("a"), Some(1));
        assert_eq!(cache.get("c"), Some(3));
        cache.insert("c".to_owned(), 4);
        assert_eq!(cache.map.len(), 2);
        assert_eq!(cache.order.len(), 2);
    }

    #[test]
    fn version_name_cache_keeps_negative_results() {
        let mut cache: NameCache<Option<String>> = NameCache::new(4);
        cache.insert("plain.exe".to_owned(), None);
        assert_eq!(cache.get("plain.exe"), Some(None));
    }

    #[test]
    fn tray_snapshot_refresh_prunes_stale_exe_names() {
        let mut cache = NameCache::new(8);
        for key in [r"c:\live.exe", r"c:\pinned.exe", r"c:\gone.exe"] {
            cache.insert(key.to_owned(), 0);
        }
        let active = active_name_keys([r"C:\Live.exe"], &[r"path:c:\pinned.exe".to_owned()]);
        cache.retain(|key| active.contains(key));
        assert!(cache.get(r"c:\live.exe").is_some());
        assert!(cache.get(r"c:\pinned.exe").is_some());
        assert!(cache.get(r"c:\gone.exe").is_none());
        assert_eq!(cache.order.len(), 2);
    }
}

#[cfg(test)]
mod tray_fix_tests {
    use super::{
        BackgroundApp, LiveTrayIcon, LiveTrayWakeMatch, TrayFlyoutRow, TrayIconInfo,
        apply_promoted_tray_import, classify_tray_wake_live_icon, collect_promoted_pins,
        filter_and_deduplicate_live_apps, matching_live_tray_icon, select_tray_wake_enumerated_app,
        sort_pinned_tray_rows_to_front, tray_pins_in_flyout_only,
    };
    use opentaskbar_core::settings::DockSettings;

    static ACTIVATION_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn deferred_open_cannot_supersede_a_newer_activation() {
        let _lock = ACTIVATION_TEST_LOCK.lock().unwrap();
        let deferred = super::next_activation_generation();
        let newer = super::next_activation_generation();
        assert!(!super::activation_is_current(deferred));
        let (sender, receiver) = std::sync::mpsc::channel();
        super::dispatch_tray_activation(deferred, None, move |_, _| {
            let _ = sender.send(());
        });
        assert_eq!(
            receiver.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        );
        assert!(super::activation_is_current(newer));
    }

    #[test]
    fn keyboard_activation_keeps_focus_coordinates_and_supersedes_a_worker() {
        let _lock = ACTIVATION_TEST_LOCK.lock().unwrap();
        let focus = super::POINT { x: -840, y: 985 };
        let (sender, receiver) = std::sync::mpsc::channel();
        super::activate_pinned_with(
            "pin",
            Some(focus),
            || false,
            move |pin, id, point| {
                assert_eq!(pin, "pin");
                sender.send((id, point.x, point.y)).unwrap();
            },
        );
        let (worker, x, y) = receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        assert_eq!((x, y), (-840, 985));
        assert!(super::activation_is_current(worker));
        let (sender, receiver) = std::sync::mpsc::channel();
        super::activate_pinned_with(
            "pin",
            Some(focus),
            || {
                assert!(!super::activation_is_current(worker));
                true
            },
            move |_, _, _| {
                let _ = sender.send(());
            },
        );
        assert_eq!(
            receiver.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        );
    }

    #[test]
    fn accepted_restore_does_not_complete_failed_foreground_activation() {
        assert!(!super::request_window_foreground(
            true,
            false,
            || true,
            || false
        ));
        assert!(!super::request_window_foreground(
            true,
            false,
            || false,
            || false
        ));
        assert!(super::request_window_foreground(
            true,
            false,
            || true,
            || true
        ));
        assert!(super::request_window_foreground(
            false,
            false,
            || panic!("visible window"),
            || true
        ));
        assert!(!super::request_window_foreground(
            false,
            false,
            || panic!("visible window"),
            || false
        ));
    }

    #[test]
    fn stored_tray_icon_preserves_version_and_requires_pid_and_hwnd() {
        let base = BackgroundApp {
            exe_path: r"C:\Apps\Tray.exe".into(),
            pid: 4242,
            tray_hwnd: 0x1234,
            tray_uid: Some(7),
            tray_guid: Some("tray-guid".into()),
            callback_message: 0x8001,
            tooltip: Some("Tray".into()),
            ..Default::default()
        };
        for version in [None, Some(0), Some(3), Some(4)] {
            let mut app = base.clone();
            app.tray_version = version;
            let icon = super::stored_tray_icon(&app).expect("valid stored tray row");
            assert_eq!(icon.version, version);
            assert_eq!(icon.pid, 4242);
            assert_eq!(icon.hwnd, 0x1234);
            assert_eq!(icon.uid, 7);
            assert_eq!(icon.callback_message, 0x8001);
            assert!(!icon.hidden);
        }

        let mut missing_pid = base.clone();
        missing_pid.pid = 0;
        assert!(super::stored_tray_icon(&missing_pid).is_none());

        let mut missing_hwnd = base.clone();
        missing_hwnd.tray_hwnd = 0;
        assert!(super::stored_tray_icon(&missing_hwnd).is_none());

        let mut missing_callback = base;
        missing_callback.callback_message = 0;
        assert!(super::stored_tray_icon(&missing_callback).is_none());
    }

    #[test]
    fn visible_foreground_window_already_satisfies_activation() {
        assert!(super::request_window_foreground(
            false,
            true,
            || panic!("visible window"),
            || panic!("already in the foreground")
        ));
    }

    #[test]
    fn live_tray_hydration_prefers_guid_and_disambiguates_same_process_icons() {
        let app = BackgroundApp {
            exe_path: r"C:\Apps\Shared.exe".into(),
            pid: 4242,
            tray_hwnd: 100,
            tray_uid: Some(2),
            tray_guid: Some("target-guid".into()),
            ..Default::default()
        };
        let icons = vec![
            LiveTrayIcon {
                hwnd: 100,
                uid: 1,
                guid: Some("other-guid".into()),
                callback_message: 0x8001,
                version: Some(4),
                tooltip: "Other".into(),
                image: None,
                hidden: false,
                pid: 4242,
                exe_path: app.exe_path.clone(),
            },
            LiveTrayIcon {
                hwnd: 200,
                uid: 2,
                guid: Some("target-guid".into()),
                callback_message: 0x8002,
                version: Some(4),
                tooltip: "Target".into(),
                image: None,
                hidden: false,
                pid: 4242,
                exe_path: app.exe_path.clone(),
            },
        ];

        let matched = matching_live_tray_icon(&app, &icons).expect("GUID match");
        assert_eq!(matched.hwnd, 200);
        assert_eq!(matched.uid, 2);
    }

    #[test]
    fn live_tray_hydration_rejects_ambiguous_process_match() {
        let app = BackgroundApp {
            exe_path: r"C:\Apps\Shared.exe".into(),
            pid: 4242,
            ..Default::default()
        };
        let exe_path = app.exe_path.clone();
        let icon = |uid| LiveTrayIcon {
            hwnd: 100,
            uid,
            guid: None,
            callback_message: 0x8001,
            version: Some(4),
            tooltip: String::new(),
            image: None,
            hidden: false,
            pid: 4242,
            exe_path: exe_path.clone(),
        };

        assert!(matching_live_tray_icon(&app, &[icon(1), icon(2)]).is_none());
        let with_uid = BackgroundApp {
            tray_uid: Some(2),
            ..app
        };
        assert_eq!(
            matching_live_tray_icon(&with_uid, &[icon(1), icon(2)]).map(|icon| icon.uid),
            Some(2)
        );
    }

    #[test]
    fn filter_and_deduplicate_drops_ghosts_and_prefers_valid_discord_entry() {
        let apps = vec![
            BackgroundApp {
                name: "GhostApp".into(),
                exe_path: r"C:\Apps\Ghost.exe".into(),
                hwnd: 0,
                pid: 0,
                key: Some("guid:1".into()),
                ..Default::default()
            },
            BackgroundApp {
                name: "Discord".into(),
                exe_path: r"C:\Users\Me\Discord\app-1.0.9100\Discord.exe".into(),
                hwnd: 0,
                pid: 4242,
                key: Some("guid:2".into()),
                ..Default::default()
            },
            BackgroundApp {
                name: "Discord".into(),
                exe_path: r"C:\Users\Me\Discord\app-1.0.9200\Discord.exe".into(),
                hwnd: 777,
                pid: 4242,
                key: Some("guid:3".into()),
                ..Default::default()
            },
        ];
        let live = filter_and_deduplicate_live_apps(apps, |path| path.contains("app-1.0.9200"));
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].name, "Discord");
        assert!(live[0].exe_path.contains("app-1.0.9200"));
        assert_eq!(live[0].hwnd, 777);
    }

    #[test]
    fn filter_and_deduplicate_preserves_distinct_icons_from_same_executable() {
        let apps = vec![
            BackgroundApp {
                name: "Sensor Monitor".into(),
                exe_path: r"C:\Apps\Sensors.exe".into(),
                hwnd: 100,
                pid: 9001,
                key: Some("path:c:\\apps\\sensors.exe".into()),
                tray_uid: Some(1),
                ..Default::default()
            },
            BackgroundApp {
                name: "Sensor Monitor".into(),
                exe_path: r"C:\Apps\Sensors.exe".into(),
                hwnd: 100,
                pid: 9001,
                key: Some("path:c:\\apps\\sensors.exe".into()),
                tray_uid: Some(2),
                ..Default::default()
            },
        ];
        let live = filter_and_deduplicate_live_apps(apps, |_| true);
        assert_eq!(
            live.len(),
            2,
            "legitimate multi-icon apps with distinct UIDs must not be collapsed"
        );
    }

    #[test]
    fn tray_pins_in_flyout_only_defaults_false_and_parses_bool_or_string() {
        let mut settings = DockSettings::default();
        assert!(!tray_pins_in_flyout_only(&settings));
        settings
            .extra
            .insert("TrayPinsInFlyoutOnly".into(), serde_json::json!(true));
        assert!(tray_pins_in_flyout_only(&settings));
        settings
            .extra
            .insert("TrayPinsInFlyoutOnly".into(), serde_json::json!("false"));
        assert!(!tray_pins_in_flyout_only(&settings));
        settings
            .extra
            .insert("TrayPinsInFlyoutOnly".into(), serde_json::json!("true"));
        assert!(tray_pins_in_flyout_only(&settings));
    }

    #[test]
    fn flyout_sort_leads_with_pinned_rows_and_keeps_each_group_order() {
        // One pin by raw path, one by registry key; both must lead the menu.
        let pinned = vec![
            r"C:\Apps\Beta.exe".to_owned(),
            "guid:6d809377-6af0-444b-8957-a3773f02200e".to_owned(),
        ];
        let mut rows = vec![
            TrayFlyoutRow {
                path: r"C:\Apps\Alpha.exe".to_owned(),
                app: None,
                key: None,
            },
            TrayFlyoutRow {
                path: r"C:\Apps\Beta.exe".to_owned(),
                app: None,
                key: Some(pinned[0].clone()),
            },
            TrayFlyoutRow {
                path: r"C:\Apps\Gamma.exe".to_owned(),
                app: None,
                key: None,
            },
            TrayFlyoutRow {
                path: r"C:\Apps\Delta.exe".to_owned(),
                app: None,
                key: Some(pinned[1].clone()),
            },
        ];
        sort_pinned_tray_rows_to_front(&mut rows, &pinned);
        let paths: Vec<&str> = rows.iter().map(|row| row.path.as_str()).collect();
        // Stable sort: Beta (path pin) and Delta (key pin) lead in their
        // original relative order; Alpha and Gamma follow unchanged.
        assert_eq!(
            paths,
            [
                r"C:\Apps\Beta.exe",
                r"C:\Apps\Delta.exe",
                r"C:\Apps\Alpha.exe",
                r"C:\Apps\Gamma.exe"
            ]
        );
    }

    fn tray_icon(path: &str, key: &str, is_promoted: bool) -> TrayIconInfo {
        TrayIconInfo {
            key: key.to_owned(),
            name: String::new(),
            executable_path: path.to_owned(),
            guid: None,
            uid: None,
            is_promoted,
            snapshot: None,
        }
    }

    #[test]
    fn collect_promoted_pins_adds_only_new_promoted_entries() {
        let guid_pin = "guid:6d809377-6af0-444b-8957-a3773f02200e";
        let existing = vec![r"C:\Apps\Steam.exe".to_owned(), guid_pin.to_owned()];
        let candidates = vec![
            tray_icon(r"C:\Apps\Steam.exe", "", true),
            tray_icon(r"C:\Apps\Discord.exe", "", true),
            tray_icon(r"C:\Apps\Hidden.exe", "", false),
            tray_icon(r"C:\Apps\discord.exe", "", true),
            tray_icon(r"C:\Apps\Pinned.exe", guid_pin, false),
            tray_icon(r"C:\Apps\Pinned.exe", "", true),
        ];
        let added = collect_promoted_pins(&existing, &candidates, |_| true);
        assert_eq!(added, vec![r"C:\Apps\Discord.exe"]);
    }

    #[test]
    fn promoted_import_retries_after_v1_then_respects_unpin() {
        const PATH: &str = r"C:\Program Files\TrayApp\TrayApp.exe";
        let mut settings = DockSettings::default();
        settings
            .extra
            .insert("TrayPromotedImported".into(), serde_json::json!(true));

        assert!(apply_promoted_tray_import(
            &mut settings,
            || vec![tray_icon(PATH, "", true)],
            |_| true
        ));
        assert_eq!(settings.user_pinned_background_apps, [PATH]);
        assert_eq!(settings.extra["TrayPromotedImported"], true);
        assert_eq!(settings.extra["TrayPromotedImportedV2"], true);

        settings.user_pinned_background_apps.clear();
        assert!(!apply_promoted_tray_import(
            &mut settings,
            || vec![tray_icon(PATH, "", true)],
            |_| true
        ));
        assert_eq!(
            settings.user_pinned_background_apps,
            [] as [std::string::String; 0]
        );
    }

    fn live_wake_icon(exe_path: &str, pid: u32, uid: u32, hidden: bool) -> LiveTrayIcon {
        LiveTrayIcon {
            hwnd: 100,
            uid,
            guid: None,
            callback_message: 0x8001,
            version: Some(4),
            tooltip: String::new(),
            image: None,
            hidden,
            pid,
            exe_path: exe_path.to_owned(),
        }
    }

    #[test]
    fn tray_wake_live_match_requires_exact_visible_unique_path() {
        let target = r"C:\Apps\WinAuth\app.exe";
        let other_dir = [live_wake_icon(r"C:\Other\app.exe", 10, 1, false)];
        assert_eq!(
            classify_tray_wake_live_icon(&other_dir, target),
            LiveTrayWakeMatch::None
        );

        let hidden = [live_wake_icon(target, 10, 1, true)];
        assert_eq!(
            classify_tray_wake_live_icon(&hidden, target),
            LiveTrayWakeMatch::None
        );

        let normalized = [live_wake_icon(r"\\?\c:/apps/winauth/app.exe", 10, 1, false)];
        assert!(matches!(
            classify_tray_wake_live_icon(&normalized, target),
            LiveTrayWakeMatch::Unique(icon) if icon.uid == 1
        ));

        let mixed_visibility = [
            live_wake_icon(target, 10, 1, true),
            live_wake_icon(target, 10, 2, false),
        ];
        assert!(matches!(
            classify_tray_wake_live_icon(&mixed_visibility, target),
            LiveTrayWakeMatch::Unique(icon) if icon.uid == 2
        ));

        let multiple_visible = [
            live_wake_icon(target, 10, 1, false),
            live_wake_icon(target, 10, 2, false),
        ];
        assert_eq!(
            classify_tray_wake_live_icon(&multiple_visible, target),
            LiveTrayWakeMatch::Ambiguous
        );
    }

    #[test]
    fn tray_wake_enumerated_match_requires_unique_exact_running_path() {
        let target = r"C:\Apps\Notes\notes.exe";
        let row = |exe_path: &str, pid: u32, uid: u32| BackgroundApp {
            exe_path: exe_path.to_owned(),
            pid,
            tray_uid: Some(uid),
            ..Default::default()
        };

        assert!(
            select_tray_wake_enumerated_app(vec![row(r"C:\Other\notes.exe", 10, 1)], target)
                .is_none()
        );
        assert!(select_tray_wake_enumerated_app(vec![row(target, 0, 1)], target).is_none());
        assert_eq!(
            select_tray_wake_enumerated_app(vec![row(r"c:/apps/notes/notes.exe", 42, 7)], target,)
                .map(|app| app.pid),
            Some(42)
        );
        assert!(
            select_tray_wake_enumerated_app(vec![row(target, 42, 1), row(target, 42, 2)], target,)
                .is_none()
        );
    }
}
