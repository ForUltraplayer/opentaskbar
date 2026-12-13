//! Win32 bridge for OpenTaskBar dock windows:
//! - Window styles & Win11 DWM chrome stripping (borderless transparent popups)
//! - Multi-monitor enumeration with signed physical coordinates & per-monitor DPI (Issue #95)
//! - System dark/light theme detection via Windows Personalize registry key (Issue #88)
//! - Native context menus (Dock, Per-App, Task View), file drop extraction, and key modifiers
// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(
    clippy::undocumented_unsafe_blocks,
    clippy::borrow_as_ptr,
    clippy::ref_as_ptr,
    clippy::ptr_cast_constness,
    clippy::inline_always,
    clippy::large_stack_arrays,
    clippy::unchecked_time_subtraction
)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::unwrap_used)]
// Mirrors the reference Win32 helper signatures.
#![allow(clippy::fn_params_excessive_bools)]

use super::win32_helpers::set_window_long_ptr;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE,
    DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW,
    HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
};
use windows_sys::Win32::System::IO::CancelSynchronousIo;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, VK_CONTROL, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, EnumWindows, GA_ROOTOWNER, GW_OWNER, GWL_EXSTYLE,
    GWL_STYLE, GetAncestor, GetCaretBlinkTime, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    HTCAPTION, HWND_TOPMOST, IsIconic, IsWindowVisible, IsZoomed, MF_DISABLED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, PostMessageW, SC_MOVE, SM_CMONITORS, SM_CXSCREEN, SM_CYSCREEN,
    SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, SystemParametersInfoW,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTALIGN, TPM_RIGHTBUTTON, TPM_TOPALIGN,
    TrackPopupMenuEx, WM_SYSCOMMAND, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_THICKFRAME,
};
use windows_sys::core::BOOL;

const DWMWCP_DONOTROUND: u32 = 1;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
const MONITORINFOF_PRIMARY: u32 = 1;

pub fn client_area_animations_enabled() -> bool {
    let mut enabled: BOOL = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the supplied pointer.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut BOOL).cast(),
            0,
        )
    };
    enabled != 0
}

/// Full caret-blink cycle from the Windows accessibility setting, or `None` when the
/// user disabled caret blinking (`GetCaretBlinkTime` returns 0 / INFINITE).
pub fn caret_blink_period() -> Option<std::time::Duration> {
    // SAFETY: GetCaretBlinkTime has no arguments and only reads the current user profile.
    let half_period_ms = unsafe { GetCaretBlinkTime() };
    if half_period_ms == 0 || half_period_ms == u32::MAX {
        None
    } else {
        Some(std::time::Duration::from_millis(
            u64::from(half_period_ms) * 2,
        ))
    }
}

/// Whether the system Forced Colors (High Contrast) mode is active. Atmospheric chip
/// styling, island skies and flyout washes step aside for the system palette while it
/// is on. `SystemParametersInfoW` is a cheap in-process read, so no caching is needed.
pub fn forced_colors_enabled() -> bool {
    let mut hc: HIGHCONTRASTW = unsafe { std::mem::zeroed() };
    hc.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
    // SAFETY: SPI_GETHIGHCONTRAST writes the supplied HIGHCONTRASTW struct.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        )
    };
    hc.dwFlags & HCF_HIGHCONTRASTON != 0
}

/// Opaque text/background pair selected by the current Windows contrast theme.
pub fn forced_window_colors() -> Option<(crate::design::Rgb, crate::design::Rgb)> {
    use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor};
    if !forced_colors_enabled() {
        return None;
    }
    let rgb = |index| {
        // SAFETY: both callers supply valid system color indices, with no pointer arguments.
        let [r, g, b, _] = unsafe { GetSysColor(index) }.to_le_bytes();
        (r, g, b)
    };
    Some((rgb(COLOR_WINDOWTEXT), rgb(COLOR_WINDOW)))
}

const MENU_SEARCH: u32 = 999;
const MENU_FOCUS_MODE: u32 = 998;
const MENU_SETTINGS: u32 = 1000;
const MENU_TASKMGR: u32 = 1001;
const MENU_EXPLORER: u32 = 1002;
const MENU_TERMINAL: u32 = 1003;
const MENU_TERMINAL_ADMIN: u32 = 1004;
const MENU_RUN: u32 = 1005;
const MENU_SHOW_DESKTOP: u32 = 1006;
const MENU_RESTORE: u32 = 1007;
const MENU_EXIT: u32 = 1008;
const MENU_DEV_MGMT: u32 = 1009;
const MENU_DISK_MGMT: u32 = 1010;
const MENU_COMP_MGMT: u32 = 1011;
const MENU_EVENT_VWR: u32 = 1012;
const MENU_NET_CONN: u32 = 1013;
const MENU_LOCK_PC: u32 = 1014;
const MENU_SIGN_OUT: u32 = 1015;
const MENU_RESTART_PC: u32 = 1016;
const MENU_SHUTDOWN_PC: u32 = 1017;
const MENU_SLEEP_PC: u32 = 1018;
const MENU_NOTIFICATION_CENTER: u32 = 1019;
const MENU_CONTROL_CENTER: u32 = 1020;
const MENU_SCHEDULE_SHUTDOWN_PC: u32 = 1021;
const MENU_TRAY_OVERFLOW: u32 = 1022;

const MENU_PROFILE_APPLY_BASE: u32 = 6000;
const MENU_PROFILE_APPLY_MAX: u32 = 6199;
const MENU_PROFILE_SAVE_NEW: u32 = 6201;
const MENU_STACK_ADD_DOWNLOADS: u32 = 6301;
const MENU_STACK_ADD_DESKTOP: u32 = 6302;
const MENU_STACK_ADD_DOCUMENTS: u32 = 6303;
pub const MENU_STACK_ADD_CUSTOM: u32 = 6304;
const MENU_STACK_REMOVE_BASE: u32 = 6400;
const MENU_STACK_REMOVE_MAX: u32 = 6499;

const APP_MENU_NEW_WINDOW: u32 = 2002;
const APP_MENU_ADMIN: u32 = 2003;
const APP_MENU_TOGGLE_PIN: u32 = 2004;
const APP_MENU_CLOSE: u32 = 2005;
const APP_MENU_TERMINATE: u32 = 2006;
const APP_MENU_CREATE_GROUP: u32 = 2007;
const APP_MENU_RENAME_GROUP: u32 = 2008;
const APP_MENU_MINIMIZE: u32 = 2009;
const APP_MENU_RESTORE: u32 = 2010;
const JUMPLIST_ID_BASE: u32 = 2300;
const JUMPLIST_ID_MAX: u32 = 2399;
/// The clicked app's own `GetMenu` / `GetSystemMenu` commands are remapped into
/// this range so they cannot collide with dock/jumplist ids.
const APP_NATIVE_MENU_ID_BASE: u32 = 2400;
const APP_NATIVE_MENU_ID_MAX: u32 = 2599;
/// One Jump List icon worker at a time across menus. Rapid open/close cannot keep
/// spawning threads when a shell icon lookup is temporarily blocked.
static JUMPLIST_ICON_WORKER_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
const JUMPLIST_CACHE_CAPACITY: usize = 8;
const JUMPLIST_READ_TIMEOUT: Duration = Duration::from_secs(3);
/// Maximum time a first-click menu waits for an in-flight Jump List worker
/// before falling back, preventing a cold-cache miss from showing the fallback
/// menu on the first right-click while still keeping the UI responsive.
const JUMPLIST_SYNC_WAIT_BUDGET: Duration = Duration::from_millis(600);
const JUMPLIST_RESPONSE_MAX_BYTES: usize = 1024 * 1024;
static JUMPLIST_PIPE_THREADS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

struct JumpListCacheEntry {
    list: std::sync::Arc<CachedJumpList>,
    expires_at: Instant,
    last_used: Instant,
    taskbar_generation: usize,
}

struct CachedJumpList {
    list: crate::platform::jumplist::ApplicationJumpList,
}

impl Drop for CachedJumpList {
    fn drop(&mut self) {
        crate::platform::jumplist::release_session(self.list.session_id);
    }
}

struct JumpListReadRequest {
    key: String,
    window_hwnd: usize,
    shortcut_path: String,
    taskbar_generation: usize,
}

static JUMPLIST_CACHE: OnceLock<Mutex<HashMap<String, JumpListCacheEntry>>> = OnceLock::new();
static JUMPLIST_READ_PENDING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static JUMPLIST_READY: OnceLock<Condvar> = OnceLock::new();
static JUMPLIST_READ_BROKER: OnceLock<Mutex<Option<SyncSender<JumpListReadRequest>>>> =
    OnceLock::new();

fn jump_list_cache() -> &'static Mutex<HashMap<String, JumpListCacheEntry>> {
    JUMPLIST_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn jump_list_pending() -> &'static Mutex<HashSet<String>> {
    JUMPLIST_READ_PENDING.get_or_init(|| Mutex::new(HashSet::new()))
}

fn jump_list_ready() -> &'static Condvar {
    JUMPLIST_READY.get_or_init(Condvar::new)
}

fn jump_list_key(window_hwnd: usize, shortcut_path: &str, taskbar_generation: usize) -> String {
    format!(
        "{taskbar_generation}:{window_hwnd:016x}:{}",
        shortcut_path.trim().to_lowercase()
    )
}

fn cached_jump_list(key: &str) -> Option<std::sync::Arc<CachedJumpList>> {
    let now = Instant::now();
    let mut cache = jump_list_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    invalidate_stale_jump_lists(&mut cache, crate::platform::live_tray::taskbar_generation());
    prune_expired_jump_lists(&mut cache, now);
    cache.get_mut(key).map(|entry| {
        entry.last_used = now;
        entry.list.clone()
    })
}

fn reserve_jump_list_cache_slot(key: &str) {
    let now = Instant::now();
    let mut cache = jump_list_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    invalidate_stale_jump_lists(&mut cache, crate::platform::live_tray::taskbar_generation());
    prune_expired_jump_lists(&mut cache, now);
    if cache
        .get(key)
        .is_some_and(|entry| std::sync::Arc::strong_count(&entry.list) == 1)
        && let Some(entry) = cache.remove(key)
    {
        drop(entry);
    }
    while cache.len() >= JUMPLIST_CACHE_CAPACITY {
        let oldest = cache
            .iter()
            .filter(|(_, entry)| std::sync::Arc::strong_count(&entry.list) == 1)
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| key.clone());
        let Some(oldest) = oldest else {
            break;
        };
        if let Some(entry) = cache.remove(&oldest) {
            drop(entry);
        }
    }
}

fn prune_expired_jump_lists(cache: &mut HashMap<String, JumpListCacheEntry>, now: Instant) {
    cache.retain(|_, entry| entry.expires_at > now);
}

fn invalidate_stale_jump_lists(
    cache: &mut HashMap<String, JumpListCacheEntry>,
    taskbar_generation: usize,
) {
    cache.retain(|_, entry| entry.taskbar_generation == taskbar_generation);
}

fn cache_jump_list(
    key: String,
    taskbar_generation: usize,
    list: crate::platform::jumplist::ApplicationJumpList,
) {
    let now = Instant::now();
    let lifetime = match list.status {
        crate::platform::jumplist::JumpListStatus::Ready
        | crate::platform::jumplist::JumpListStatus::Empty => Duration::from_secs(30),
        crate::platform::jumplist::JumpListStatus::IdentityUnavailable
        | crate::platform::jumplist::JumpListStatus::Unsupported
        | crate::platform::jumplist::JumpListStatus::Unavailable => Duration::from_secs(5),
    };
    let mut cache = jump_list_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    invalidate_stale_jump_lists(&mut cache, taskbar_generation);
    prune_expired_jump_lists(&mut cache, now);
    if let Some(previous) = cache.insert(
        key,
        JumpListCacheEntry {
            list: std::sync::Arc::new(CachedJumpList { list }),
            expires_at: now + lifetime,
            last_used: now,
            taskbar_generation,
        },
    ) {
        drop(previous);
    }
}

fn spawn_jump_list_broker() -> Option<SyncSender<JumpListReadRequest>> {
    let (tx, rx) = mpsc::sync_channel::<JumpListReadRequest>(1);
    std::thread::Builder::new()
        .name("opentaskbar-jumplist-broker".into())
        .spawn(move || {
            while let Ok(request) = rx.recv() {
                let _pending = JumpListPendingGuard(request.key.clone());
                let Some(response) = run_jump_list_worker(&request) else {
                    continue;
                };
                if crate::platform::live_tray::taskbar_generation() != request.taskbar_generation {
                    continue;
                }
                if !crate::platform::jumplist::worker_result_is_valid(&response) {
                    continue;
                }
                let mut list = crate::platform::jumplist::adopt_worker_result(&response);
                while list.is_none() {
                    let before = jump_list_cache()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .len();
                    reserve_jump_list_cache_slot(&request.key);
                    let after = jump_list_cache()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .len();
                    if after >= before {
                        break;
                    }
                    list = crate::platform::jumplist::adopt_worker_result(&response);
                }
                if let Some(list) = list {
                    reserve_jump_list_cache_slot(&request.key);
                    cache_jump_list(request.key.clone(), request.taskbar_generation, list);
                }
            }
        })
        .ok()
        .map(|_| tx)
}

fn submit_jump_list_request(request: JumpListReadRequest) -> bool {
    let state = JUMPLIST_READ_BROKER.get_or_init(|| Mutex::new(None));
    let mut broker = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut request = request;
    for _ in 0..2 {
        if broker.is_none() {
            *broker = spawn_jump_list_broker();
        }
        let Some(sender) = broker.as_ref() else {
            return false;
        };
        match sender.try_send(request) {
            Ok(()) => return true,
            Err(mpsc::TrySendError::Full(_)) => return false,
            Err(mpsc::TrySendError::Disconnected(returned)) => {
                request = returned;
                *broker = None;
            }
        }
    }
    false
}

struct JumpListPendingGuard(String);

impl Drop for JumpListPendingGuard {
    fn drop(&mut self) {
        jump_list_pending()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
        jump_list_ready().notify_all();
    }
}

fn request_jump_list(
    key: String,
    window_hwnd: usize,
    shortcut_path: &str,
    taskbar_generation: usize,
) {
    if shortcut_path.trim().is_empty() || cached_jump_list(&key).is_some() {
        return;
    }
    {
        let mut pending = jump_list_pending()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !pending.insert(key.clone()) {
            return;
        }
    }
    if !submit_jump_list_request(JumpListReadRequest {
        key: key.clone(),
        window_hwnd,
        shortcut_path: shortcut_path.to_owned(),
        taskbar_generation,
    }) {
        jump_list_pending()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&key);
        jump_list_ready().notify_all();
    }
}

fn wait_for_pending_jump_list(key: &str, budget: Duration) {
    if budget.is_zero() {
        return;
    }
    let deadline = Instant::now() + budget;
    let mut pending = jump_list_pending()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while pending.contains(key) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let (guard, timeout) = jump_list_ready()
            .wait_timeout(pending, remaining)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending = guard;
        if timeout.timed_out() {
            break;
        }
    }
    drop(pending);
}

fn resolve_jump_list_bounded(
    key: &str,
    window_hwnd: usize,
    shortcut_path: &str,
    taskbar_generation: usize,
    budget: Duration,
) -> Option<std::sync::Arc<CachedJumpList>> {
    if let Some(list) = cached_jump_list(key) {
        return Some(list);
    }
    if shortcut_path.trim().is_empty() {
        return None;
    }
    request_jump_list(
        key.to_owned(),
        window_hwnd,
        shortcut_path,
        taskbar_generation,
    );
    wait_for_pending_jump_list(key, budget);
    cached_jump_list(key)
}

struct KillOnCloseJob(windows_sys::Win32::Foundation::HANDLE);

impl Drop for KillOnCloseJob {
    fn drop(&mut self) {
        // SAFETY: this job handle was returned by CreateJobObjectW and is owned here.
        unsafe { CloseHandle(self.0) };
    }
}

fn attach_kill_on_close_job(child: &Child) -> Option<KillOnCloseJob> {
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return None;
    }
    let job = KillOnCloseJob(job);
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let set = unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set == 0 {
        return None;
    }
    let assigned = unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle().cast()) };
    (assigned != 0).then_some(job)
}

fn stop_child(child: &mut Child, job: KillOnCloseJob) {
    // SAFETY: the job owns this one internal helper process; terminating it does
    // not affect the application or any external process.
    let terminated = unsafe { TerminateJobObject(job.0, 1) } != 0;
    let exited = wait_for_child_exit(child, Duration::from_millis(500));
    // Closing the kill-on-close job terminates any remaining worker descendants,
    // which closes their inherited anonymous-pipe handles before pipe threads stop.
    drop(job);
    if !exited && !wait_for_child_exit(child, Duration::from_millis(500)) {
        opentaskbar_core::log::warn(format!(
            "Jump List helper did not exit after job termination (TerminateJobObject={terminated})"
        ));
    }
}

fn wait_for_child_exit(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Err(_) => return false,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => return false,
        }
    }
}

fn finish_pipe_thread(thread: std::thread::JoinHandle<()>) {
    if thread.is_finished() {
        let _ = thread.join();
        return;
    }
    // SAFETY: the handle is a live Windows thread handle owned by JoinHandle.
    let cancelled = unsafe { CancelSynchronousIo(thread.as_raw_handle().cast()) } != 0;
    let deadline = Instant::now() + Duration::from_millis(250);
    while !thread.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    if thread.is_finished() {
        let _ = thread.join();
    } else {
        opentaskbar_core::log::warn(format!(
            "Jump List pipe worker did not stop after cancellation (CancelSynchronousIo={cancelled})"
        ));
        drop(thread);
    }
}

struct JumpListPipeThreadGuard;

impl Drop for JumpListPipeThreadGuard {
    fn drop(&mut self) {
        JUMPLIST_PIPE_THREADS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

fn run_jump_list_worker(request: &JumpListReadRequest) -> Option<Vec<u8>> {
    let deadline = Instant::now() + JUMPLIST_READ_TIMEOUT;
    let exe = std::env::current_exe().ok()?;
    run_jump_list_worker_at(&exe, request, deadline)
}

fn run_jump_list_worker_at(
    exe: &std::path::Path,
    request: &JumpListReadRequest,
    deadline: Instant,
) -> Option<Vec<u8>> {
    use std::os::windows::process::CommandExt;

    let mut child = Command::new(exe)
        .arg(crate::platform::jumplist::WORKER_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
        .ok()?;
    // The worker blocks reading stdin before dispatching shell work, so it
    // cannot create shell descendants before this job assignment completes.
    let Some(job) = attach_kill_on_close_job(&child) else {
        let killed = child.kill().is_ok();
        let reaped = wait_for_child_exit(&mut child, Duration::from_millis(500));
        if !reaped {
            opentaskbar_core::log::warn(format!(
                "Jump List helper could not be assigned to a kill-on-close job (direct kill={killed})"
            ));
        }
        return None;
    };
    let input = if let Ok(input) = serde_json::to_vec(&serde_json::json!({
        "window_hwnd": request.window_hwnd,
        "shortcut_path": request.shortcut_path,
        "language": loc::language(),
    })) {
        input
    } else {
        stop_child(&mut child, job);
        return None;
    };
    let Some(mut stdin) = child.stdin.take() else {
        stop_child(&mut child, job);
        return None;
    };
    let Some(stdout) = child.stdout.take() else {
        stop_child(&mut child, job);
        return None;
    };
    if JUMPLIST_PIPE_THREADS
        .compare_exchange(
            0,
            2,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_err()
    {
        stop_child(&mut child, job);
        return None;
    }
    let (stdout_tx, stdout_rx) = mpsc::sync_channel(1);
    let reader = std::thread::Builder::new()
        .name("opentaskbar-jumplist-reader".into())
        .spawn(move || {
            let _guard = JumpListPipeThreadGuard;
            let mut bytes = Vec::new();
            let result = stdout
                .take((JUMPLIST_RESPONSE_MAX_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            let _ = stdout_tx.send(result);
        });
    let Ok(reader) = reader else {
        JUMPLIST_PIPE_THREADS.store(0, std::sync::atomic::Ordering::Release);
        stop_child(&mut child, job);
        return None;
    };
    let (stdin_tx, stdin_rx) = mpsc::sync_channel(1);
    let writer = std::thread::Builder::new()
        .name("opentaskbar-jumplist-writer".into())
        .spawn(move || {
            let _guard = JumpListPipeThreadGuard;
            let result = stdin.write_all(&input).and_then(|()| stdin.flush());
            drop(stdin);
            let _ = stdin_tx.send(result);
        });
    let Ok(writer) = writer else {
        JUMPLIST_PIPE_THREADS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        stop_child(&mut child, job);
        finish_pipe_thread(reader);
        return None;
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    let response = match stdout_rx.recv_timeout(remaining) {
        Ok(Ok(bytes)) if bytes.len() <= JUMPLIST_RESPONSE_MAX_BYTES => Some(bytes),
        _ => None,
    };
    let mut job = Some(job);
    if response.is_none()
        && let Some(job) = job.take()
    {
        stop_child(&mut child, job);
    }
    let mut succeeded = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                succeeded = status.success();
                break;
            }
            Err(_) => {
                if let Some(job) = job.take() {
                    stop_child(&mut child, job);
                }
                break;
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                if let Some(job) = job.take() {
                    stop_child(&mut child, job);
                }
                break;
            }
        }
    }
    drop(job);
    finish_pipe_thread(writer);
    let writer_ok = matches!(stdin_rx.try_recv(), Ok(Ok(())));
    finish_pipe_thread(reader);
    response.filter(|_| succeeded && writer_ok)
}

pub(crate) fn run_jump_list_worker_for_test(
    exe: &std::path::Path,
    window_hwnd: usize,
    shortcut_path: &str,
) -> Option<Vec<u8>> {
    run_jump_list_worker_at(
        exe,
        &JumpListReadRequest {
            key: String::new(),
            window_hwnd,
            shortcut_path: shortcut_path.to_owned(),
            taskbar_generation: 0,
        },
        Instant::now() + JUMPLIST_READ_TIMEOUT,
    )
}

struct JumpListIconWorkerGuard;

impl Drop for JumpListIconWorkerGuard {
    fn drop(&mut self) {
        JUMPLIST_ICON_WORKER_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
    }
}

thread_local! {
    static APP_NATIVE_MENU_COMMANDS: RefCell<HashMap<u32, u32>> = RefCell::new(HashMap::new());
}

const TV_MENU_PREV: u32 = 3001;
const TV_MENU_NEXT: u32 = 3002;
const TV_MENU_NEW: u32 = 3003;
const TV_MENU_VIEW: u32 = 3004;

const BIN_MENU_OPEN: u32 = 4001;
const BIN_MENU_EMPTY: u32 = 4002;

const STACK_MENU_OPEN: u32 = 4101;
const STACK_MENU_ADD: u32 = 4102;
const STACK_MENU_MANAGE: u32 = 4103;
const STACK_MENU_REMOVE: u32 = 4104;
const STACK_MENU_CONTENTS: u32 = 4105;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecycleBinAction {
    None,
    Open,
    Empty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderStackAction {
    OpenInExplorer,
    ShowContents,
    AddFolder,
    RemoveFromDock,
    ManageInSettings,
    None,
}

const MENU_WIDGET_SETTINGS: u32 = 5000;
const MENU_WIDGET_SECONDARY: u32 = 5001;
const MENU_WIDGET_REMOVE: u32 = 5002;
const MENU_ISLAND_ALL: u32 = 5100;
const MENU_ISLAND_TASKBAR: u32 = 5101;
const MENU_ISLAND_MOVE_EARLIER: u32 = 5102;
const MENU_ISLAND_MOVE_LATER: u32 = 5103;
const MENU_ISLAND_TOGGLE_DETAILS: u32 = 5104;
const MENU_ISLAND_TOGGLE_PIN: u32 = 5105;
const MENU_ISLAND_DISPLAY_BASE: u32 = 5200;
const MENU_ISLAND_DISPLAY_MAX: u32 = 5299;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetContextAction {
    None,
    OpenSettings,
    Secondary,
    Remove,
    PlaceAllDisplays,
    PlaceOnDisplay(usize),
    MoveToTaskbar,
    MoveEarlier,
    MoveLater,
    ToggleIslandDetails,
    ToggleIslandPin,
    Dock(ContextAction),
}

fn widget_settings_menu_label(widget_id: &str) -> String {
    if let Some(desc) = crate::widgets::registry::widget_descriptor(widget_id) {
        let localized = loc::t(desc.name_key);
        let widget_label = if localized.is_empty() || localized == desc.name_key {
            desc.name
        } else {
            localized.as_str()
        };
        format!("{widget_label} — {}", loc::t("Settings"))
    } else {
        format!("{} — {}", loc::t("Widgets"), loc::t("Settings"))
    }
}

#[allow(clippy::too_many_arguments)]
fn widget_menu_entries(
    widget_id: &str,
    secondary_label: Option<&str>,
    monitors: &[MonitorInfo],
    island_expanded: Option<bool>,
    can_move_earlier: bool,
    can_move_later: bool,
    settings: &DockSettings,
) -> Vec<MenuEntry> {
    let in_island = island_expanded.is_some();
    let current_target = settings
        .dynamic_island_placements
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(widget_id))
        .map(|(_, v)| v.as_str());

    let mut placement_items = Vec::new();
    if !monitors.is_empty() {
        let all_checked = current_target.is_some_and(|t| {
            t.eq_ignore_ascii_case(opentaskbar_core::settings::DYNAMIC_ISLAND_ALL_DISPLAYS)
        });
        let all_label = if all_checked {
            format!("✓ {}", loc::t("DynamicIslandAllDisplays"))
        } else {
            loc::t("DynamicIslandAllDisplays")
        };
        placement_items.push(MenuEntry::item(
            MENU_ISLAND_ALL,
            MenuIcon::Monitor,
            all_label,
        ));
        placement_items.push(MenuEntry::Separator);
        for (idx, mon) in monitors.iter().enumerate().take(100) {
            let checked = current_target.is_some_and(|t| t.eq_ignore_ascii_case(mon.settings_id()));
            let label = if checked {
                format!("✓ {}", mon.display_label())
            } else {
                mon.display_label()
            };
            placement_items.push(MenuEntry::item(
                MENU_ISLAND_DISPLAY_BASE + idx as u32,
                MenuIcon::Monitor,
                label,
            ));
        }
    }
    if current_target.is_some() {
        if !placement_items.is_empty() {
            placement_items.push(MenuEntry::Separator);
        }
        placement_items.push(MenuEntry::item(
            MENU_ISLAND_TASKBAR,
            MenuIcon::Layers,
            loc::t("DynamicIslandMoveToTaskbar"),
        ));
    }

    let mut entries = vec![MenuEntry::item(
        MENU_WIDGET_SETTINGS,
        MenuIcon::Settings,
        widget_settings_menu_label(widget_id),
    )];
    if let Some(expanded) = island_expanded {
        entries.push(MenuEntry::item(
            MENU_ISLAND_TOGGLE_DETAILS,
            MenuIcon::Layers,
            loc::t(if expanded {
                "DynamicIslandCollapse"
            } else {
                "DynamicIslandExpand"
            }),
        ));
        let pin_label = loc::t("DynamicIslandPin");
        entries.push(MenuEntry::item(
            MENU_ISLAND_TOGGLE_PIN,
            MenuIcon::Pin,
            if settings.dynamic_island_pinned() {
                format!("✓ {pin_label}")
            } else {
                pin_label
            },
        ));
    }
    if !placement_items.is_empty() {
        entries.push(MenuEntry::submenu(
            MenuIcon::Monitor,
            loc::t("DynamicIslandShowOn"),
            placement_items,
        ));
    }
    if in_island && (can_move_earlier || can_move_later) {
        if can_move_earlier {
            entries.push(MenuEntry::item(
                MENU_ISLAND_MOVE_EARLIER,
                MenuIcon::ChevronLeft,
                loc::t("DynamicIslandMoveEarlier"),
            ));
        }
        if can_move_later {
            entries.push(MenuEntry::item(
                MENU_ISLAND_MOVE_LATER,
                MenuIcon::ChevronRight,
                loc::t("DynamicIslandMoveLater"),
            ));
        }
    }
    if let Some(label) = secondary_label {
        entries.push(MenuEntry::item(
            MENU_WIDGET_SECONDARY,
            MenuIcon::Refresh,
            label,
        ));
    }
    entries.push(MenuEntry::destructive(
        MENU_WIDGET_REMOVE,
        MenuIcon::Trash,
        loc::t("RemoveWidget"),
    ));
    if !in_island {
        // Widget menus keep only the dock-wide Quit action; the dock
        // workspace items (Profiles, Focus mode, Quick settings, Restore,
        // ...) belong to the dock's own context menu.
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::destructive(
            MENU_EXIT,
            MenuIcon::Power,
            loc::t("Exit"),
        ));
    }
    entries
}

fn map_widget_context_action(id: u32) -> WidgetContextAction {
    match id {
        MENU_WIDGET_SETTINGS => WidgetContextAction::OpenSettings,
        MENU_WIDGET_SECONDARY => WidgetContextAction::Secondary,
        MENU_WIDGET_REMOVE => WidgetContextAction::Remove,
        MENU_ISLAND_ALL => WidgetContextAction::PlaceAllDisplays,
        MENU_ISLAND_TASKBAR => WidgetContextAction::MoveToTaskbar,
        MENU_ISLAND_MOVE_EARLIER => WidgetContextAction::MoveEarlier,
        MENU_ISLAND_MOVE_LATER => WidgetContextAction::MoveLater,
        MENU_ISLAND_TOGGLE_DETAILS => WidgetContextAction::ToggleIslandDetails,
        MENU_ISLAND_TOGGLE_PIN => WidgetContextAction::ToggleIslandPin,
        id @ MENU_ISLAND_DISPLAY_BASE..=MENU_ISLAND_DISPLAY_MAX => {
            WidgetContextAction::PlaceOnDisplay((id - MENU_ISLAND_DISPLAY_BASE) as usize)
        }
        id => match map_context_action(id) {
            ContextAction::None => WidgetContextAction::None,
            act => WidgetContextAction::Dock(act),
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show_widget_context_menu(
    hwnd: usize,
    is_dark: bool,
    widget_id: &str,
    secondary_label: Option<&str>,
    monitors: &[MonitorInfo],
    island_expanded: Option<bool>,
    can_move_earlier: bool,
    can_move_later: bool,
    settings: &DockSettings,
    anchor: Option<crate::ui::menu::MenuAnchor>,
) -> WidgetContextAction {
    let entries = widget_menu_entries(
        widget_id,
        secondary_label,
        monitors,
        island_expanded,
        can_move_earlier,
        can_move_later,
        settings,
    );
    let chosen = menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0);
    map_widget_context_action(chosen)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextAction {
    None,
    Search,
    ApplyProfile(usize),
    SaveNewProfile,
    AddStack(&'static str),
    AddCustomFolderStack,
    RemoveStack(usize),
    ToggleFocusMode,
    Settings,
    TaskManager,
    FileExplorer,
    Terminal,
    TerminalAdmin,
    RunDialog,
    Notifications,
    ControlCenter,
    /// Opens (or closes) the Windows notification-area overflow of hidden icons.
    TrayOverflow,
    DeviceManager,
    DiskManagement,
    ComputerManagement,
    EventViewer,
    NetworkConnections,
    LockWorkstation,
    SignOut,
    RestartComputer,
    ShutDownComputer,
    ScheduleShutdown,
    SleepComputer,
    ShowDesktop,
    RestoreTaskbar,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppContextAction {
    None,
    Open,
    NewWindow,
    RunAsAdmin,
    TogglePin,
    ToggleGroup(usize),
    CreateGroup,
    RenameGroup,
    Minimize,
    Restore,
    Close,
    Terminate,
    /// Invoke a command from the clicked application's own menu on its window.
    NativeAppCommand(usize, u32),
    Dock(ContextAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskViewAction {
    None,
    PreviousDesktop,
    NextDesktop,
    NewDesktop,
    TaskView,
}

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

use crate::platform::win32_helpers::wide;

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
    if status.0 != 0 {
        return names;
    }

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
    let stable_ids = stable_monitor_ids();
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

fn stable_monitor_ids() -> std::collections::HashMap<String, String> {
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
        ForegroundProbe::Window(resolved as usize)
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

/// Pure fullscreen eligibility check: skips cloaked windows (other virtual desktops /
/// hidden UWP shells) and excludes normal captioned or maximized resizable windows
/// (`WS_CAPTION`, or `IsZoomed` with `WS_THICKFRAME`/`WS_CAPTION`) that naturally match
/// `rcMonitor` whenever auto-hide removes the AppBar work-area reservation. Only
/// genuinely borderless/exclusive fullscreen windows qualify.
pub(crate) fn is_borderless_fullscreen_candidate(
    style: u32,
    is_zoomed: bool,
    cloaked: bool,
    rect: (i32, i32, i32, i32),
    monitor: &MonitorInfo,
) -> bool {
    if cloaked {
        return false;
    }
    let has_caption = (style & WS_CAPTION) == WS_CAPTION;
    let has_thickframe = (style & WS_THICKFRAME) != 0;
    if has_caption || (is_zoomed && has_thickframe) {
        return false;
    }
    let (left, top, right, bottom) = rect;
    left <= monitor.left && top <= monitor.top && right >= monitor.right && bottom >= monitor.bottom
}

/// One step of the top-down z-order walk in [`is_any_fullscreen_on_monitor`] over
/// the monitor's application windows: `Some(true)` when the window is fullscreen,
/// `Some(false)` when a normal window sits above any fullscreen one (the user
/// switched away from a game that keeps running), and `None` to keep walking
/// past a non-fullscreen always-on-top window that floats over everything.
pub(crate) fn fullscreen_scan_verdict(fullscreen: bool, topmost: bool) -> Option<bool> {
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
pub(crate) fn record_fullscreen_step(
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
pub(crate) fn fullscreen_pid_on_monitor(tops: &[(usize, u32)], monitor: usize) -> u32 {
    tops.iter()
        .find(|&&(handle, _)| handle == monitor)
        .map_or(0, |&(_, pid)| pid)
}

/// One `EnumWindows` pass over the z-order that resolves every monitor at once,
/// instead of one full walk per monitor.
fn scan_fullscreen_tops() -> FullscreenTops {
    struct FullscreenScan {
        own_pid: u32,
        monitor_count: usize,
        rects: Vec<(usize, Option<MonitorInfo>)>,
        tops: FullscreenTops,
    }
    impl FullscreenScan {
        fn monitor_rect(&mut self, hmon: HMONITOR) -> Option<&MonitorInfo> {
            let handle = hmon as usize;
            let index = if let Some(index) = self.rects.iter().position(|(h, _)| *h == handle) {
                index
            } else {
                // SAFETY: `info` is a correctly sized, zeroed MONITORINFOEXW out-param.
                let rect = unsafe {
                    let mut info: MONITORINFOEXW = std::mem::zeroed();
                    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
                    (GetMonitorInfoW(hmon, (&mut info as *mut MONITORINFOEXW).cast()) != 0).then(
                        || {
                            let rc = info.monitorInfo.rcMonitor;
                            monitor_from_raw(
                                handle,
                                String::new(),
                                (rc.left, rc.top, rc.right, rc.bottom),
                                0,
                                false,
                            )
                        },
                    )
                };
                self.rects.push((handle, rect));
                self.rects.len() - 1
            };
            self.rects[index].1.as_ref()
        }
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
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if scan.tops.iter().any(|&(handle, _)| handle == hmon as usize) {
                // This monitor's top-most application window was already decided.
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
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let app_window = (ex & WS_EX_APPWINDOW) != 0;
            let no_activate = (ex & WS_EX_NOACTIVATE) != 0;
            let tool_window = (ex & WS_EX_TOOLWINDOW) != 0;
            let has_taskbar_btn = if GetWindow(hwnd, GW_OWNER).is_null() {
                (!no_activate || app_window) && !tool_window
            } else {
                app_window
            };
            if !has_taskbar_btn {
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
            let Some(monitor) = scan.monitor_rect(hmon) else {
                return 1;
            };
            let fullscreen = is_borderless_fullscreen_candidate(
                style,
                is_zoomed,
                cloaked,
                (rc.left, rc.top, rc.right, rc.bottom),
                monitor,
            );
            record_fullscreen_step(
                &mut scan.tops,
                hmon as usize,
                fullscreen,
                (ex & WS_EX_TOPMOST) != 0,
                pid,
            );
            // Every monitor resolved: the rest of the z-order cannot change anything.
            if scan.tops.len() >= scan.monitor_count {
                0
            } else {
                1
            }
        }
    }

    let monitor_count = usize::try_from(unsafe { GetSystemMetrics(SM_CMONITORS) })
        .unwrap_or(0)
        .max(1);
    let mut scan = FullscreenScan {
        own_pid: unsafe { GetCurrentProcessId() },
        monitor_count,
        rects: Vec::with_capacity(monitor_count),
        tops: Vec::with_capacity(monitor_count),
    };
    unsafe {
        EnumWindows(Some(enum_cb), (&mut scan as *mut FullscreenScan) as LPARAM);
    }
    scan.tops
}

/// Applies the foreground rule to a fullscreen pid found by the z-order walk.
fn fullscreen_pid_suppresses_dock(found_pid: u32) -> bool {
    if found_pid == 0 {
        return false;
    }
    let mut foreground_pid = 0u32;
    // SAFETY: read-only foreground query; the PID is only used when non-zero.
    let foreground = unsafe { GetForegroundWindow() };
    if !foreground.is_null() {
        unsafe { GetWindowThreadProcessId(foreground, &mut foreground_pid) };
    }
    // The capture overlay runs in different hosts across Windows builds
    // (`ScreenClippingHost.exe`, `SnippingTool.exe`), so it is recognized by its
    // topmost full-monitor surface through the same probe the menu and flyout
    // guards use.
    let foreground_is_screen_capture =
        foreground_pid != found_pid && is_screen_capture_overlay_active_foreground();
    fullscreen_suppresses_dock(found_pid, foreground_pid, foreground_is_screen_capture)
}

/// True when the top-most application window on `monitor` is fullscreen **and**
/// belongs to the foreground process, so a fullscreen app left running behind
/// another window no longer hides the dock. Always runs a fresh walk; UI-thread
/// callers use [`is_any_fullscreen_on_monitor_cached`].
pub fn is_any_fullscreen_on_monitor(monitor: &MonitorInfo) -> bool {
    if monitor.handle == 0 {
        return false;
    }
    fullscreen_pid_suppresses_dock(fullscreen_pid_on_monitor(
        &scan_fullscreen_tops(),
        monitor.handle,
    ))
}

/// How long one single-pass fullscreen walk answers every dock and the Dynamic
/// Island on the UI thread.
pub(crate) const FULLSCREEN_SCAN_CACHE_TTL: Duration = Duration::from_secs(1);

/// The last single-pass fullscreen walk, shared by every caller on one thread.
#[derive(Default)]
pub(crate) struct FullscreenScanCache {
    taken: Option<Instant>,
    tops: FullscreenTops,
}

impl FullscreenScanCache {
    /// Returns the cached per-monitor tops, re-running `scan` when `force` is set
    /// or the cached walk is older than [`FULLSCREEN_SCAN_CACHE_TTL`].
    pub(crate) fn tops_with(
        &mut self,
        now: Instant,
        force: bool,
        scan: impl FnOnce() -> FullscreenTops,
    ) -> &[(usize, u32)] {
        let stale = force
            || self.taken.is_none_or(|taken| {
                now.saturating_duration_since(taken) >= FULLSCREEN_SCAN_CACHE_TTL
            });
        if stale {
            self.tops = scan();
            self.taken = Some(now);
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
/// The foreground rule is always evaluated live.
pub fn is_any_fullscreen_on_monitor_cached(monitor: &MonitorInfo, force_rescan: bool) -> bool {
    if monitor.handle == 0 {
        return false;
    }
    let found_pid = FULLSCREEN_SCAN_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        fullscreen_pid_on_monitor(
            cache.tops_with(Instant::now(), force_rescan, scan_fullscreen_tops),
            monitor.handle,
        )
    });
    fullscreen_pid_suppresses_dock(found_pid)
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
    if cloaked || (ex_style & WS_EX_TOPMOST) == 0 || (style & WS_CAPTION) != 0 {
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

thread_local! {
    /// `(probe time, monitor handle, result)` of the last z-order capture scan.
    static CAPTURE_SCAN_CACHE: std::cell::RefCell<Option<(std::time::Instant, usize, bool)>> =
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
    let cached = CAPTURE_SCAN_CACHE.with(|cache| {
        cache.borrow().as_ref().and_then(|(at, handle, found)| {
            (*handle == monitor.handle && at.elapsed() < std::time::Duration::from_millis(250))
                .then_some(*found)
        })
    });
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
            if (ex_style & WS_EX_TOPMOST) == 0 {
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
        *cache.borrow_mut() = Some((now, monitor.handle, found));
    });
    found
}

/// Uses the same Windows taskbar appearance as the theme manager.
pub fn read_system_is_dark() -> bool {
    crate::design::windows_palette::system_is_dark()
}

pub fn is_shift_down() -> bool {
    unsafe { (GetKeyState(i32::from(VK_SHIFT)) as u16 & 0x8000) != 0 }
}

pub fn is_ctrl_down() -> bool {
    unsafe { (GetKeyState(i32::from(VK_CONTROL)) as u16 & 0x8000) != 0 }
}

/// Extracts all file paths from a `WM_DROPFILES` `HDROP` handle and releases it.
pub fn extract_dropped_files(hdrop_val: usize) -> Vec<String> {
    extract_dropped_files_bounded(hdrop_val, usize::MAX)
}

/// Extracts at most `max_files` paths from a `WM_DROPFILES` handle and releases it.
pub fn extract_dropped_files_bounded(hdrop_val: usize, max_files: usize) -> Vec<String> {
    let hdrop = hdrop_val as HDROP;
    if hdrop.is_null() {
        return Vec::new();
    }
    let mut out = Vec::new();
    // SAFETY: querying dropped file count and paths before calling `DragFinish`.
    unsafe {
        let count = DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0);
        let count_limit = max_files.min(u32::MAX as usize) as u32;
        for i in 0..count.min(count_limit) {
            let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0);
            if len > 0 && len as usize <= opentaskbar_core::local_widget_data::MAX_FILE_PATH_CHARS {
                let mut buf = vec![0u16; (len + 1) as usize];
                let copied = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32);
                if copied > 0 {
                    out.push(String::from_utf16_lossy(&buf[..copied as usize]));
                }
            }
        }
        DragFinish(hdrop);
    }
    out
}

/// Starts a native Win32 caption drag on a borderless GPUI window.
pub fn start_native_window_drag(window: &gpui::Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as HWND;
    // SAFETY: the window handle belongs to this GPUI window and point is writable.
    // Queue the move so the native modal loop starts after GPUI releases its app borrow.
    unsafe {
        let mut point = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut point) == 0 {
            return;
        }
        let coords = ((point.x as u32 & 0xffff) | ((point.y as u32 & 0xffff) << 16)) as LPARAM;
        let _ = ReleaseCapture();
        // A synthetic non-client mouse-down would be sent back through GPUI's input callback.
        let _ = PostMessageW(hwnd, WM_SYSCOMMAND, (SC_MOVE | HTCAPTION) as WPARAM, coords);
    }
}

pub fn configure_native_dock_hwnd(hwnd_val: usize) {
    if hwnd_val == 0 {
        return;
    }
    let hwnd = hwnd_val as HWND;
    // SAFETY: `hwnd` is a live top-level window owned by the current thread.
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as usize;
        let next = (ex & !(WS_EX_APPWINDOW as usize)) | (WS_EX_TOOLWINDOW | WS_EX_TOPMOST) as usize;
        set_window_long_ptr(hwnd, GWL_EXSTYLE, next as isize);

        // Enable Windows 11 HostBackdropBrush sampling on transparent WS_EX_NOREDIRECTIONBITMAP
        // dock/island windows without setting DWMWA_SYSTEMBACKDROP_TYPE (which causes a giant
        // rectangular gray backdrop) and without DWMNCRP_DISABLED (which blocks HostBackdropBrush).
        const DWMWA_USE_HOSTBACKDROPBRUSH: u32 = 17;
        let use_host_backdrop: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            (&use_host_backdrop as *const u32).cast(),
            size_of::<u32>() as u32,
        );
        let margins = windows_sys::Win32::UI::Controls::MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = windows_sys::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea(hwnd, &margins);

        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corner as *const u32).cast(),
            size_of::<u32>() as u32,
        );

        let border_none = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&border_none as *const u32).cast(),
            size_of::<u32>() as u32,
        );

        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

pub fn dpi_scale(hwnd: usize) -> f32 {
    if hwnd == 0 {
        return 1.0;
    }
    // SAFETY: querying DPI for our own live window.
    let dpi = unsafe { GetDpiForWindow(hwnd as HWND) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

pub fn primary_screen_px() -> (i32, i32) {
    // SAFETY: querying primary monitor physical dimensions.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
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
        .unwrap_or_else(|| monitors.first().cloned().unwrap())
}

pub fn reposition_dock_window(hwnd: usize, x: i32, y: i32, w: i32, h: i32) {
    if hwnd == 0 || w <= 0 || h <= 0 {
        return;
    }
    // SAFETY: moving/resizing our own dock window without changing Z-order or stealing focus.
    unsafe {
        SetWindowPos(
            hwnd as HWND,
            std::ptr::null_mut(),
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

use crate::ui::menu::{self, BorderStyle, MenuEntry, MenuIcon};

fn map_context_action(id: u32) -> ContextAction {
    match id {
        MENU_SEARCH => ContextAction::Search,
        MENU_PROFILE_APPLY_BASE..=MENU_PROFILE_APPLY_MAX => {
            ContextAction::ApplyProfile((id - MENU_PROFILE_APPLY_BASE) as usize)
        }
        MENU_PROFILE_SAVE_NEW => ContextAction::SaveNewProfile,
        MENU_STACK_ADD_DOWNLOADS => ContextAction::AddStack("Downloads"),
        MENU_STACK_ADD_DESKTOP => ContextAction::AddStack("Desktop"),
        MENU_STACK_ADD_DOCUMENTS => ContextAction::AddStack("Documents"),
        MENU_STACK_ADD_CUSTOM => ContextAction::AddCustomFolderStack,
        MENU_STACK_REMOVE_BASE..=MENU_STACK_REMOVE_MAX => {
            ContextAction::RemoveStack((id - MENU_STACK_REMOVE_BASE) as usize)
        }
        MENU_FOCUS_MODE => ContextAction::ToggleFocusMode,
        MENU_SETTINGS => ContextAction::Settings,
        MENU_TASKMGR => ContextAction::TaskManager,
        MENU_EXPLORER => ContextAction::FileExplorer,
        MENU_TERMINAL => ContextAction::Terminal,
        MENU_TERMINAL_ADMIN => ContextAction::TerminalAdmin,
        MENU_RUN => ContextAction::RunDialog,
        MENU_NOTIFICATION_CENTER => ContextAction::Notifications,
        MENU_CONTROL_CENTER => ContextAction::ControlCenter,
        MENU_TRAY_OVERFLOW => ContextAction::TrayOverflow,
        MENU_DEV_MGMT => ContextAction::DeviceManager,
        MENU_DISK_MGMT => ContextAction::DiskManagement,
        MENU_COMP_MGMT => ContextAction::ComputerManagement,
        MENU_EVENT_VWR => ContextAction::EventViewer,
        MENU_NET_CONN => ContextAction::NetworkConnections,
        MENU_LOCK_PC => ContextAction::LockWorkstation,
        MENU_SIGN_OUT => ContextAction::SignOut,
        MENU_RESTART_PC => ContextAction::RestartComputer,
        MENU_SHUTDOWN_PC => ContextAction::ShutDownComputer,
        MENU_SCHEDULE_SHUTDOWN_PC => ContextAction::ScheduleShutdown,
        MENU_SLEEP_PC => ContextAction::SleepComputer,
        MENU_SHOW_DESKTOP => ContextAction::ShowDesktop,
        MENU_RESTORE => ContextAction::RestoreTaskbar,
        MENU_EXIT => ContextAction::Exit,
        _ => ContextAction::None,
    }
}

fn build_dock_menu_entries(settings: &DockSettings, extra: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let mut profile_items: Vec<MenuEntry> = settings
        .profiles
        .iter()
        .enumerate()
        .take(20)
        .map(|(i, p)| {
            let active = settings
                .active_profile
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(&p.name));
            if active {
                MenuEntry::with_shortcut(
                    MENU_PROFILE_APPLY_BASE + i as u32,
                    MenuIcon::Layers,
                    p.name.clone(),
                    loc::t("Active"),
                )
            } else {
                MenuEntry::item(
                    MENU_PROFILE_APPLY_BASE + i as u32,
                    MenuIcon::Layers,
                    p.name.clone(),
                )
            }
        })
        .collect();
    if !profile_items.is_empty() {
        profile_items.push(MenuEntry::Separator);
    }
    profile_items.push(MenuEntry::item(
        MENU_PROFILE_SAVE_NEW,
        MenuIcon::Plus,
        loc::t("ProfileNew"),
    ));

    let mut stack_items: Vec<MenuEntry> = settings
        .stack_folders
        .iter()
        .enumerate()
        .take(20)
        .map(|(i, path)| {
            let name = std::path::Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path);
            MenuEntry::destructive(
                MENU_STACK_REMOVE_BASE + i as u32,
                MenuIcon::Trash,
                format!("{} {name}", loc::t("WidgetRemove")),
            )
        })
        .collect();
    if !stack_items.is_empty() {
        stack_items.push(MenuEntry::Separator);
    }
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_CUSTOM,
        MenuIcon::Plus,
        loc::t("AddStack"),
    ));
    stack_items.push(MenuEntry::Separator);
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_DOWNLOADS,
        MenuIcon::Folder,
        loc::t("Downloads"),
    ));
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_DESKTOP,
        MenuIcon::Folder,
        loc::t("Desktop"),
    ));
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_DOCUMENTS,
        MenuIcon::Folder,
        loc::t("Documents"),
    ));

    // Group 1: Dock & Workspace (extra contextual entries first, when present)
    let mut entries = Vec::new();
    if !extra.is_empty() {
        entries.extend(extra);
        entries.push(MenuEntry::Separator);
    }
    entries.extend([
        MenuEntry::submenu(MenuIcon::Layers, loc::t("Profiles"), profile_items),
        MenuEntry::submenu(MenuIcon::Folder, loc::t("FolderStacks"), stack_items),
        MenuEntry::item(
            MENU_FOCUS_MODE,
            MenuIcon::Focus,
            if settings.focus_mode {
                format!("{} ({})", loc::t("FocusMode"), loc::t("QuickOn"))
            } else {
                loc::t("FocusMode")
            },
        ),
        MenuEntry::item(MENU_SETTINGS, MenuIcon::Settings, loc::t("Settings")),
    ]);

    // Group 2: Quick System Access
    entries.extend([
        MenuEntry::Separator,
        MenuEntry::item(MENU_SEARCH, MenuIcon::Search, loc::t("SearchApps")),
        MenuEntry::with_shortcut(
            MENU_CONTROL_CENTER,
            MenuIcon::Settings,
            loc::t("QuickSettingsPanel"),
            "Win+A",
        ),
        MenuEntry::with_shortcut(
            MENU_NOTIFICATION_CENTER,
            MenuIcon::Bell,
            loc::t("NotificationCenter"),
            "Win+N",
        ),
        MenuEntry::item(MENU_TRAY_OVERFLOW, MenuIcon::Layers, loc::t("WindowsTray")),
    ]);

    // Group 3: Windows Tools
    entries.extend([
        MenuEntry::Separator,
        MenuEntry::with_shortcut(
            MENU_TASKMGR,
            MenuIcon::Activity,
            loc::t("TaskManager"),
            "Ctrl+Shift+Esc",
        ),
        MenuEntry::with_shortcut(
            MENU_SHOW_DESKTOP,
            MenuIcon::Monitor,
            loc::t("ShowDesktop"),
            "Win+D",
        ),
        MenuEntry::item(
            MENU_RESTORE,
            MenuIcon::Refresh,
            loc::t("RestoreWindowsTaskbar"),
        ),
    ]);

    // Group 4: Exit (always last, isolated by a separator)
    entries.extend([
        MenuEntry::Separator,
        MenuEntry::destructive(MENU_EXIT, MenuIcon::Power, loc::t("Exit")),
    ]);

    entries
}

/// Power-user / system menu opened only on right-clicking the Windows Start logo.
/// `scheduled_shutdown` is the pending scheduled-shutdown label (e.g.
/// `ShutdownAt 23:30`), shown in place of the plain schedule entry.
pub fn show_start_context_menu(
    hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    scheduled_shutdown: Option<String>,
    anchor: Option<crate::ui::menu::MenuAnchor>,
) -> ContextAction {
    let mut entries = vec![
        MenuEntry::with_shortcut(
            MENU_TASKMGR,
            MenuIcon::Activity,
            loc::t("TaskManager"),
            "Ctrl+Shift+Esc",
        ),
        MenuEntry::with_shortcut(
            MENU_EXPLORER,
            MenuIcon::Folder,
            loc::t("OpenFileExplorer"),
            "Win+E",
        ),
        MenuEntry::with_shortcut(MENU_RUN, MenuIcon::Play, loc::t("OpenRunDialog"), "Win+R"),
        MenuEntry::with_shortcut(
            MENU_CONTROL_CENTER,
            MenuIcon::Settings,
            loc::t("QuickSettingsPanel"),
            "Win+A",
        ),
        MenuEntry::with_shortcut(
            MENU_NOTIFICATION_CENTER,
            MenuIcon::Bell,
            loc::t("NotificationCenter"),
            "Win+N",
        ),
        MenuEntry::item(MENU_TERMINAL, MenuIcon::Terminal, loc::t("OpenTerminal")),
        MenuEntry::item(
            MENU_TERMINAL_ADMIN,
            MenuIcon::Shield,
            loc::t("OpenTerminalAdmin"),
        ),
        MenuEntry::Separator,
        MenuEntry::item(
            MENU_DEV_MGMT,
            MenuIcon::Settings,
            loc::t("OpenDeviceManager"),
        ),
        MenuEntry::item(
            MENU_DISK_MGMT,
            MenuIcon::Layers,
            loc::t("OpenDiskManagement"),
        ),
        MenuEntry::item(
            MENU_COMP_MGMT,
            MenuIcon::Monitor,
            loc::t("OpenComputerManagement"),
        ),
        MenuEntry::item(
            MENU_EVENT_VWR,
            MenuIcon::Activity,
            loc::t("OpenEventViewer"),
        ),
        MenuEntry::item(
            MENU_NET_CONN,
            MenuIcon::Refresh,
            loc::t("OpenNetworkConnections"),
        ),
        MenuEntry::Separator,
        MenuEntry::with_shortcut(
            MENU_SHOW_DESKTOP,
            MenuIcon::Monitor,
            loc::t("ShowDesktop"),
            "Win+D",
        ),
        MenuEntry::Separator,
        MenuEntry::with_shortcut(
            MENU_LOCK_PC,
            MenuIcon::Shield,
            loc::t("LockWorkstation"),
            "Win+L",
        ),
        MenuEntry::item(MENU_SIGN_OUT, MenuIcon::ChevronRight, loc::t("SignOut")),
        MenuEntry::item(MENU_SLEEP_PC, MenuIcon::Power, loc::t("SleepComputer")),
        MenuEntry::item(
            MENU_RESTART_PC,
            MenuIcon::Refresh,
            loc::t("RestartComputer"),
        ),
    ];
    if settings.quick_power_actions_enabled() {
        entries.push(MenuEntry::item(
            MENU_SCHEDULE_SHUTDOWN_PC,
            MenuIcon::Power,
            scheduled_shutdown.unwrap_or_else(|| loc::t("ScheduleShutdown")),
        ));
    }
    entries.push(MenuEntry::destructive(
        MENU_SHUTDOWN_PC,
        MenuIcon::Power,
        loc::t("ShutDownComputer"),
    ));
    map_context_action(
        menu::show_popup_menu_with_anchor(
            hwnd,
            is_dark,
            &entries,
            BorderStyle::from_menu_settings(is_dark, settings),
            anchor,
        )
        .unwrap_or(0),
    )
}

/// Same dock menu with extra entries inserted into Group 1 (Quick System Access)
/// right after Notification Center, keeping Exit last. The raw chosen id is
/// returned alongside the mapped action so integration layers (native window
/// commands) can dispatch their own ids without colliding with the dock's
/// reserved `MENU_*` range.
pub fn show_dock_context_menu_with_entries(
    hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    extra: Vec<MenuEntry>,
    anchor: Option<crate::ui::menu::MenuAnchor>,
) -> (u32, ContextAction) {
    let entries = build_dock_menu_entries(settings, extra);
    let chosen = menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0);
    (chosen, map_context_action(chosen))
}

/// Outcome of [`show_app_jump_list_menu`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JumpListMenuOutcome {
    /// The menu was shown (the app published at least one Jump List entry).
    pub shown: bool,
    /// The user picked the shell-style "Close window" item.
    pub close_window: bool,
    /// The user picked the shell-style "Pin/Unpin" item.
    pub toggle_pin: bool,
}

/// Ids for the shell-added footer items (the app's own commands use small ids).
const JUMP_MENU_CLOSE: u32 = 0xFF00;
const JUMP_MENU_PIN: u32 = 0xFF01;

/// Shows the application's own Windows Jump List as a native Win32 menu at
/// `click_point`, followed by the shell-style footer items Windows adds to the
/// taskbar menu (Pin/Unpin, Close window), and invokes the selected command.
///
/// The menu is drawn by Win32 (no dock design). `outcome.shown` is `false` when
/// the app publishes no displayable Jump List, so the caller can fall back.
pub fn show_app_jump_list_menu(
    owner_hwnd: usize,
    app_window: Option<usize>,
    app_launch_path: &str,
    click_point: POINT,
    pinned: bool,
) -> JumpListMenuOutcome {
    show_app_jump_list_menu_at(
        owner_hwnd,
        app_window,
        app_launch_path,
        click_point,
        pinned,
        false,
        false,
    )
}

/// Like [`show_app_jump_list_menu`], with explicit alignment so menus anchored
/// to a bottom or right dock pill open cleanly away from the pill.
#[allow(clippy::too_many_arguments)]
pub fn show_app_jump_list_menu_at(
    owner_hwnd: usize,
    app_window: Option<usize>,
    app_launch_path: &str,
    click_point: POINT,
    pinned: bool,
    align_bottom: bool,
    align_right: bool,
) -> JumpListMenuOutcome {
    use crate::platform::jumplist;
    let mut outcome = JumpListMenuOutcome::default();
    let window = app_window.unwrap_or(0);
    let launch_path = app_launch_path.to_owned();
    let taskbar_generation = crate::platform::live_tray::taskbar_generation();
    let key = jump_list_key(window, &launch_path, taskbar_generation);
    let Some(list) = resolve_jump_list_bounded(
        &key,
        window,
        &launch_path,
        taskbar_generation,
        JUMPLIST_SYNC_WAIT_BUDGET,
    ) else {
        return outcome;
    };
    if list
        .list
        .groups
        .iter()
        .all(|group| group.entries.is_empty())
    {
        return outcome;
    }
    // SAFETY: standard Win32 menu construction; the handle is destroyed below.
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return outcome;
    }
    let mut commands: Vec<(u32, i32)> = Vec::new();
    let mut next_id = 1u32;
    for group in &list.list.groups {
        let header: Vec<u16> = group.title.encode_utf16().chain(Some(0)).collect();
        // Grey, disabled section label, like the shell's Pinned/Recent headings.
        // SAFETY: `header` is NUL-terminated and outlives the call.
        unsafe {
            AppendMenuW(
                menu,
                MF_STRING | MF_DISABLED | MF_GRAYED,
                0,
                header.as_ptr(),
            )
        };
        for entry in &group.entries {
            if entry.is_separator {
                // SAFETY: separator has no text payload.
                unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
                continue;
            }
            let label: Vec<u16> = entry.title.encode_utf16().chain(Some(0)).collect();
            // SAFETY: `label` is NUL-terminated and outlives the call.
            unsafe { AppendMenuW(menu, MF_STRING, next_id as usize, label.as_ptr()) };
            commands.push((next_id, entry.command_id));
            next_id += 1;
        }
        // SAFETY: separator has no text payload.
        unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
    }
    // Shell-style footer: Windows adds Pin/Unpin and Close window to the taskbar
    // menu on top of the app's Jump List.
    // SAFETY: separator has no text payload.
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
    let pin_label = if pinned {
        loc::t("Unpin")
    } else {
        loc::t("PinApplication")
    };
    let pin_label: Vec<u16> = pin_label.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `pin_label` is NUL-terminated and outlives the call.
    unsafe { AppendMenuW(menu, MF_STRING, JUMP_MENU_PIN as usize, pin_label.as_ptr()) };
    if app_window.is_some() {
        let close_label: Vec<u16> = loc::t("CloseWindow")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: `close_label` is NUL-terminated and outlives the call.
        unsafe {
            AppendMenuW(
                menu,
                MF_STRING,
                JUMP_MENU_CLOSE as usize,
                close_label.as_ptr(),
            )
        };
    }
    // The native menu dismisses on an outside click only while its owner is the
    // foreground window; the taskbar-button flow relies on the same contract.
    // SAFETY: `owner_hwnd` is the live dock window.
    unsafe { SetForegroundWindow(owner_hwnd as HWND) };
    // SAFETY: `menu` is a live popup menu owned by this function; the owner HWND
    // belongs to the dock and the coordinates are screen-space.
    let halign = if align_right {
        TPM_RIGHTALIGN
    } else {
        TPM_LEFTALIGN
    };
    let valign = if align_bottom {
        TPM_BOTTOMALIGN
    } else {
        TPM_TOPALIGN
    };
    let chosen = unsafe {
        TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | halign | valign,
            click_point.x,
            click_point.y,
            owner_hwnd as HWND,
            std::ptr::null(),
        )
    };
    // SAFETY: wake the dock loop after the modal menu so hover/capture state
    // recovers; WM_NULL (0) is the documented no-op companion to TrackPopupMenu.
    unsafe { PostMessageW(owner_hwnd as HWND, 0, 0, 0) };
    // SAFETY: `menu` was created above and is no longer used.
    unsafe { DestroyMenu(menu) };
    match chosen as u32 {
        JUMP_MENU_PIN => outcome.toggle_pin = true,
        JUMP_MENU_CLOSE => outcome.close_window = true,
        id if id != 0 => {
            if let Some((_, command)) = commands.iter().find(|(cmd, _)| *cmd == id) {
                jumplist::invoke_command(list.list.session_id, *command, owner_hwnd);
            }
        }
        _ => {}
    }
    outcome.shown = true;
    outcome
}

/// Recursively remaps native app menu command IDs into
/// `APP_NATIVE_MENU_ID_BASE..=APP_NATIVE_MENU_ID_MAX` while preserving nested
/// submenu hierarchy and collapsing orphan separators.
fn remap_app_native_entries(
    entries: Vec<MenuEntry>,
    next_id: &mut u32,
    commands: &mut HashMap<u32, u32>,
) -> Vec<MenuEntry> {
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            MenuEntry::Item { id, label, .. } => {
                if *next_id > APP_NATIVE_MENU_ID_MAX {
                    break;
                }
                let mapped = *next_id;
                *next_id += 1;
                commands.insert(mapped, id);
                out.push(MenuEntry::item(mapped, MenuIcon::None, label));
            }
            MenuEntry::Submenu { label, items, .. } => {
                let mapped_items = remap_app_native_entries(items, next_id, commands);
                if !mapped_items.is_empty() {
                    out.push(MenuEntry::submenu(MenuIcon::None, label, mapped_items));
                }
            }
            MenuEntry::Separator => {
                if !out.is_empty() && !matches!(out.last(), Some(MenuEntry::Separator)) {
                    out.push(MenuEntry::Separator);
                }
            }
        }
    }
    while matches!(out.last(), Some(MenuEntry::Separator)) {
        out.pop();
    }
    out
}

/// Builds the two-section app context menu:
/// - Top (scrollable): Jump List entries/submenus followed by filtered
///   app-specific native menu entries. Empty when the app exposes no custom
///   actions (no empty top area and no orphan divider).
/// - Bottom (fixed, non-scrolling): OpenTaskbar standard actions in fixed order:
///   1. New window
///   2. Run as administrator
///   3. Pin / Unpin
///   4. Close window (when running)
///   5. Terminate (when running)
pub(crate) fn build_app_context_menu_sections(
    jump_entries: Vec<MenuEntry>,
    native_entries: Vec<MenuEntry>,
    pinned: bool,
    running: bool,
    minimized: bool,
    is_group: bool,
) -> (Vec<MenuEntry>, Vec<MenuEntry>) {
    let mut top = Vec::new();
    for entry in jump_entries {
        if matches!(entry, MenuEntry::Separator)
            && (top.is_empty() || matches!(top.last(), Some(MenuEntry::Separator)))
        {
            continue;
        }
        top.push(entry);
    }
    while matches!(top.last(), Some(MenuEntry::Separator)) {
        top.pop();
    }
    if !native_entries.is_empty() {
        if !top.is_empty() {
            top.push(MenuEntry::Separator);
        }
        top.extend(native_entries);
    }

    let mut bottom = vec![
        MenuEntry::with_shortcut(
            APP_MENU_NEW_WINDOW,
            MenuIcon::Plus,
            loc::t("NewInstance"),
            "Shift+Click",
        ),
        MenuEntry::with_shortcut(
            APP_MENU_ADMIN,
            MenuIcon::Shield,
            loc::t("RunAsAdmin"),
            "Ctrl+Shift",
        ),
        MenuEntry::item(
            APP_MENU_TOGGLE_PIN,
            MenuIcon::Pin,
            if pinned {
                loc::t("Unpin")
            } else {
                loc::t("PinApplication")
            },
        ),
    ];
    if is_group {
        bottom.push(MenuEntry::item(
            APP_MENU_RENAME_GROUP,
            MenuIcon::Layers,
            loc::t("RenameGroup"),
        ));
    } else {
        bottom.push(MenuEntry::item(
            APP_MENU_CREATE_GROUP,
            MenuIcon::Layers,
            loc::t("NewGroup"),
        ));
    }
    if running {
        if minimized {
            bottom.push(MenuEntry::item(
                APP_MENU_RESTORE,
                MenuIcon::Play,
                loc::t("Restore"),
            ));
        } else {
            bottom.push(MenuEntry::item(
                APP_MENU_MINIMIZE,
                MenuIcon::ChevronLeft,
                loc::t("Minimize"),
            ));
        }
        bottom.push(MenuEntry::item(
            APP_MENU_CLOSE,
            MenuIcon::Close,
            loc::t("CloseWindow"),
        ));
        bottom.push(MenuEntry::destructive(
            APP_MENU_TERMINATE,
            MenuIcon::Close,
            loc::t("Terminate"),
        ));
    }

    (top, bottom)
}

#[allow(clippy::too_many_arguments)]
pub fn show_app_context_menu(
    hwnd: usize,
    app_window: Option<usize>,
    is_dark: bool,
    app_launch_path: &str,
    pinned: bool,
    running: bool,
    is_group: bool,
    settings: &DockSettings,
    anchor: Option<crate::ui::menu::MenuAnchor>,
) -> AppContextAction {
    // Keep the command map and session local to this popup, including cancellation.
    let mut jump_entries = Vec::new();
    let mut jump_commands = HashMap::new();
    let mut jump_session = None;
    let mut jump_list_lease = None;
    let mut pending_jump_icons: Vec<(u32, crate::platform::jumplist::JumpListIconSource)> =
        Vec::new();
    // A closed pinned app must resolve its shortcut, not the dock's own HWND.
    let identity_hwnd = app_window.unwrap_or(0);
    let taskbar_generation = crate::platform::live_tray::taskbar_generation();
    let jump_list_key = jump_list_key(identity_hwnd, app_launch_path, taskbar_generation);
    let jump_list = resolve_jump_list_bounded(
        &jump_list_key,
        identity_hwnd,
        app_launch_path,
        taskbar_generation,
        JUMPLIST_SYNC_WAIT_BUDGET,
    );
    let initial_icon_px = crate::platform::icon_cache::jumplist_icon_px_for_dpi(dpi_scale(hwnd));
    if let Some(list) = jump_list {
        use crate::platform::jumplist::JumpListGroupKind;

        jump_list_lease = Some(list.clone());
        jump_session = Some(list.list.session_id);
        let mut next_id = JUMPLIST_ID_BASE;
        // Prioritize tasks over document destinations when the command budget is full.
        for group in list
            .list
            .groups
            .iter()
            .filter(|group| group.kind == JumpListGroupKind::Tasks)
            .chain(
                list.list
                    .groups
                    .iter()
                    .filter(|group| group.kind != JumpListGroupKind::Tasks),
            )
        {
            let mut items = Vec::new();
            for entry in &group.entries {
                if next_id > JUMPLIST_ID_MAX {
                    break;
                }
                if entry.is_separator {
                    if matches!(items.last(), Some(MenuEntry::Item { .. })) {
                        items.push(MenuEntry::Separator);
                    }
                    continue;
                }
                jump_commands.insert(next_id, entry.command_id);
                let cached_icon = entry.icon.clone().or_else(|| {
                    entry
                        .icon_source
                        .as_ref()
                        .and_then(|src| src.lookup_cached_icon(initial_icon_px))
                });
                let bitmap = cached_icon
                    .map(|icon| menu::MenuBitmap::new(icon.width, icon.height, icon.pixels));
                if bitmap.is_none()
                    && let Some(source) = entry.icon_source.clone()
                {
                    pending_jump_icons.push((next_id, source));
                }
                items.push(MenuEntry::item_with_image(
                    next_id,
                    MenuIcon::None,
                    bitmap,
                    entry.title.clone(),
                ));
                next_id += 1;
            }
            if matches!(items.last(), Some(MenuEntry::Separator)) {
                items.pop();
            }
            if items.is_empty() {
                continue;
            }
            if group.kind == JumpListGroupKind::Tasks {
                if !jump_entries.is_empty() {
                    jump_entries.push(MenuEntry::Separator);
                }
                jump_entries.extend(items);
            } else {
                jump_entries.push(MenuEntry::submenu(
                    MenuIcon::Layers,
                    group.title.clone(),
                    items,
                ));
            }
        }
    }

    // Merge the clicked application's own custom menu commands (filtering out
    // standard Windows system menu commands like Restore/Move/Size/Minimize/
    // Maximize/Close by stable Win32 SC_* command IDs).
    APP_NATIVE_MENU_COMMANDS.with(|commands| commands.borrow_mut().clear());
    let native_entries = if let Some(target) = app_window {
        let filtered = menu::filter_standard_system_commands(menu::native_app_menu_entries(target));
        let mut next_id = APP_NATIVE_MENU_ID_BASE;
        let mut mapped_commands = HashMap::new();
        let remapped = remap_app_native_entries(filtered, &mut next_id, &mut mapped_commands);
        APP_NATIVE_MENU_COMMANDS.with(|commands| *commands.borrow_mut() = mapped_commands);
        remapped
    } else {
        Vec::new()
    };

    let minimized = app_window.is_some_and(|w| {
        // SAFETY: `IsIconic` safely inspects any HWND value.
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(w as HWND) != 0 }
    });
    let (top_entries, bottom_entries) = build_app_context_menu_sections(
        jump_entries,
        native_entries,
        pinned,
        running,
        minimized,
        is_group,
    );

    let icon_loader: Option<menu::MenuIconLoader> = if pending_jump_icons.is_empty() {
        None
    } else {
        Some(Box::new(move |root_hwnd, menu_dpi, tx, cancel| {
            if JUMPLIST_ICON_WORKER_ACTIVE
                .compare_exchange(
                    false,
                    true,
                    std::sync::atomic::Ordering::AcqRel,
                    std::sync::atomic::Ordering::Acquire,
                )
                .is_err()
            {
                // A previous menu's worker still owns a blocked shell call. Show
                // cached icons for this menu instead of stacking another thread.
                return;
            }
            let target_px = crate::platform::icon_cache::jumplist_icon_px_for_dpi(menu_dpi);
            let spawned = std::thread::Builder::new()
                .name("opentaskbar-jumplist-icons".into())
                .spawn(move || {
                    let _guard = JumpListIconWorkerGuard;
                    for (menu_id, source) in pending_jump_icons {
                        if cancel.load(std::sync::atomic::Ordering::Acquire) {
                            break;
                        }
                        if let Some(icon) = source.resolve_icon(target_px) {
                            let bitmap =
                                menu::MenuBitmap::new(icon.width, icon.height, icon.pixels);
                            if tx.send((menu_id, bitmap)).is_err() {
                                break;
                            }
                            // SAFETY: `PostMessageW` to a closed HWND is a safe no-op;
                            // `WM_MENU_ICONS_READY` carries no pointers in wparam/lparam.
                            unsafe {
                                PostMessageW(root_hwnd as HWND, menu::WM_MENU_ICONS_READY, 0, 0);
                            }
                        }
                    }
                });
            if spawned.is_err() {
                JUMPLIST_ICON_WORKER_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
            }
        }))
    };
    let chosen = menu::show_popup_menu_with_sections_and_icons(
        hwnd,
        is_dark,
        &top_entries,
        &bottom_entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
        icon_loader,
    )
    .unwrap_or(0);
    let _jump_list_lease = jump_list_lease;
    match chosen {
        APP_MENU_NEW_WINDOW => AppContextAction::NewWindow,
        APP_MENU_ADMIN => AppContextAction::RunAsAdmin,
        APP_MENU_TOGGLE_PIN => AppContextAction::TogglePin,
        APP_MENU_CREATE_GROUP => AppContextAction::CreateGroup,
        APP_MENU_RENAME_GROUP => AppContextAction::RenameGroup,
        APP_MENU_MINIMIZE => AppContextAction::Minimize,
        APP_MENU_RESTORE => AppContextAction::Restore,
        APP_MENU_CLOSE => AppContextAction::Close,
        APP_MENU_TERMINATE => AppContextAction::Terminate,
        id if (JUMPLIST_ID_BASE..=JUMPLIST_ID_MAX).contains(&id) => {
            if let (Some(session), Some(command)) = (jump_session, jump_commands.remove(&id)) {
                crate::platform::jumplist::invoke_command(session, command, hwnd);
            }
            AppContextAction::None
        }
        id if (APP_NATIVE_MENU_ID_BASE..=APP_NATIVE_MENU_ID_MAX).contains(&id) => {
            if let (Some(target), Some(command)) = (
                app_window,
                APP_NATIVE_MENU_COMMANDS.with(|commands| commands.borrow_mut().remove(&id)),
            ) {
                AppContextAction::NativeAppCommand(target, command)
            } else {
                AppContextAction::None
            }
        }
        id => match map_context_action(id) {
            ContextAction::None => AppContextAction::None,
            act => AppContextAction::Dock(act),
        },
    }
}

pub fn show_taskview_context_menu(
    hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    anchor: Option<crate::ui::menu::MenuAnchor>,
) -> TaskViewAction {
    let entries = vec![
        MenuEntry::item(
            TV_MENU_PREV,
            MenuIcon::ChevronLeft,
            loc::t("DesktopPrevious"),
        ),
        MenuEntry::item(TV_MENU_NEXT, MenuIcon::ChevronRight, loc::t("DesktopNext")),
        MenuEntry::item(TV_MENU_NEW, MenuIcon::Plus, loc::t("DesktopNew")),
        MenuEntry::Separator,
        MenuEntry::item(TV_MENU_VIEW, MenuIcon::Layers, loc::t("DesktopTaskView")),
    ];
    match menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0)
    {
        TV_MENU_PREV => TaskViewAction::PreviousDesktop,
        TV_MENU_NEXT => TaskViewAction::NextDesktop,
        TV_MENU_NEW => TaskViewAction::NewDesktop,
        TV_MENU_VIEW => TaskViewAction::TaskView,
        _ => TaskViewAction::None,
    }
}

pub fn show_recycle_bin_context_menu(
    hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    anchor: Option<crate::ui::menu::MenuAnchor>,
) -> RecycleBinAction {
    let entries = vec![
        MenuEntry::item(BIN_MENU_OPEN, MenuIcon::Folder, loc::t("OpenRecycleBin")),
        MenuEntry::Separator,
        MenuEntry::destructive(BIN_MENU_EMPTY, MenuIcon::Trash, loc::t("EmptyRecycleBin")),
    ];
    match menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0)
    {
        BIN_MENU_OPEN => RecycleBinAction::Open,
        BIN_MENU_EMPTY => RecycleBinAction::Empty,
        _ => RecycleBinAction::None,
    }
}

fn folder_stack_menu_entries(folder_name: &str) -> Vec<MenuEntry> {
    let trimmed = folder_name.trim();
    let open_label = if trimmed.is_empty() {
        loc::t("OpenFolderInExplorer")
    } else {
        format!("{} ({trimmed})", loc::t("OpenFolderInExplorer"))
    };
    vec![
        MenuEntry::item(STACK_MENU_OPEN, MenuIcon::Folder, open_label),
        MenuEntry::item(
            STACK_MENU_CONTENTS,
            MenuIcon::Layers,
            loc::t("StackShowContents"),
        ),
        MenuEntry::Separator,
        MenuEntry::item(STACK_MENU_ADD, MenuIcon::Plus, loc::t("AddStack")),
        MenuEntry::item(STACK_MENU_MANAGE, MenuIcon::Settings, loc::t("Settings")),
        MenuEntry::Separator,
        MenuEntry::destructive(STACK_MENU_REMOVE, MenuIcon::Trash, loc::t("RemoveStack")),
    ]
}

pub fn show_folder_stack_context_menu(
    hwnd: usize,
    is_dark: bool,
    folder_name: &str,
    settings: &DockSettings,
    anchor: Option<crate::ui::menu::MenuAnchor>,
) -> FolderStackAction {
    let entries = folder_stack_menu_entries(folder_name);
    match menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0)
    {
        STACK_MENU_OPEN => FolderStackAction::OpenInExplorer,
        STACK_MENU_CONTENTS => FolderStackAction::ShowContents,
        STACK_MENU_ADD => FolderStackAction::AddFolder,
        STACK_MENU_MANAGE => FolderStackAction::ManageInSettings,
        STACK_MENU_REMOVE => FolderStackAction::RemoveFromDock,
        _ => FolderStackAction::None,
    }
}

pub fn trim_working_set() {
    // SAFETY: pseudo handle for current process.
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

#[cfg(test)]
mod tests;
