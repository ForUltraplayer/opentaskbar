//! Community/portable-only `Shell_TrayWnd` forwarding spy.
//!
//! Creates a hidden forwarding `Shell_TrayWnd` spy window above Explorer's
//! `Shell_TrayWnd` in Z-order (same `ZBID_DESKTOP` band). Every incoming
//! `WM_COPYDATA` is parsed when `dwData == 1` (`SHELLTRAYDATA` / `NIM_*`) and
//! immediately forwarded to Explorer's real `Shell_TrayWnd` (discovered via
//! `opentaskbar_shell::native_tray::find()`, which skips our own PID), so
//! Explorer's native tray, `SHAppBarMessage`, and `Shell_NotifyIconGetRect`
//! continue working transparently.
//!
//! Registration updates are event driven. A bounded startup timer checks
//! window order while Explorer and login apps are still initializing.
//!
//! The parent module only declares this file under
//! `#[cfg(not(feature = "store"))]`: Microsoft Store builds contain no fake
//! `Shell_TrayWnd` class, no `WM_COPYDATA` interception, no UIPI message-filter
//! change and no `TaskbarCreated` broadcast. `cargo xtask gate policy` keeps
//! those primitives confined to this file.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use opentaskbar_shell::native_tray;
use windows_sys::Win32::Foundation::{
    HANDLE, HMODULE, HWND, LPARAM, LRESULT, RECT, WAIT_TIMEOUT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, SYNCHRONIZATION_SYNCHRONIZE,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    FindWindowW, GetMessageW, GetPropW, GetWindowRect, GetWindowThreadProcessId, HWND_BOTTOM,
    HWND_BROADCAST, HWND_TOPMOST, IsWindowVisible, KillTimer, MSG, MSGFLT_ALLOW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, RemovePropW, SC_TASKLIST,
    SMTO_ABORTIFHUNG, SMTO_NORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SendMessageTimeoutW,
    SendNotifyMessageW, SetPropW, SetTimer, SetWindowPos, TranslateMessage, UnregisterClassW,
    WM_COPYDATA, WM_DESTROY, WM_NULL, WM_SYSCOMMAND, WM_TIMER, WM_USER, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::{
    LiveTrayIcon, LiveTrayStore, NIM_ADD, NIM_DELETE, ParsedTrayEvent, SHELL_TRAY_MIN_BYTES,
    TrayValidationCandidate, parse_shell_tray_data, process_image_path,
    process_image_path_from_handle, validated_visible_icons,
};
use crate::win32_helpers::wide;

thread_local! {
    /// The latest sender often submits animated icons at frame cadence.
    static LAST_PROCESS_IMAGE: RefCell<Option<(u32, OwnedHandle, String)>> =
        const { RefCell::new(None) };
}

fn tray_process_image_path(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    LAST_PROCESS_IMAGE.with(|cached| {
        let mut cached = cached.borrow_mut();
        if let Some((owner, handle, path)) = cached.as_ref()
            && *owner == pid
            // SAFETY: the owned handle remains open during the nonblocking wait.
            && unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } == WAIT_TIMEOUT
        {
            return path.clone();
        }
        *cached = None;
        // SAFETY: the returned handle is owned on success and only grants query and wait access.
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZATION_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if raw.is_null() {
            return process_image_path(pid);
        }
        // SAFETY: OpenProcess returned a new handle whose ownership is transferred here.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        let path = process_image_path_from_handle(handle.as_raw_handle());
        if !path.is_empty() {
            *cached = Some((pid, handle, path.clone()));
        }
        path
    })
}

#[path = "cache.rs"]
mod cache;
pub use cache::recovered_callback;
#[path = "clicked_icon.rs"]
mod clicked_icon;
pub use clicked_icon::remember_click;

/// `COPYDATASTRUCT.dwData` value for `Shell_NotifyIconW` packets.
const COPYDATA_TRAY_NOTIFY: usize = 1;
/// The same for `Shell_NotifyIconGetRect`.
const COPYDATA_ICON_RECT: usize = 3;

/// Upper bound for a `SHELLTRAYDATA` payload. The largest documented
/// `NOTIFYICONDATAW` (Vista+, 64-bit) is under 1 KiB; 4 KiB leaves room for
/// layout growth while keeping a hostile sender from driving large parse work.
const SHELL_TRAY_MAX_BYTES: u32 = 4 * 1024;

/// Whether `size` can describe a real `SHELLTRAYDATA` notification packet.
fn shell_tray_payload_size_supported(size: u32) -> bool {
    (SHELL_TRAY_MIN_BYTES as u32..=SHELL_TRAY_MAX_BYTES).contains(&size)
}

/// Matches `opentaskbar_shell::taskbar::broadcast_wparam("self")`.
const SELF_BROADCAST_WPARAM: usize = 1;

/// One-shot timer ID for delayed `TaskbarCreated` re-broadcast after startup or Explorer restart.
const TIMER_REBROADCAST: usize = 1;
const TIMER_STARTUP_CHECK: usize = 2;
const TIMER_RETRY: usize = 3;
const REBROADCAST_DELAY_MS: u32 = 3_000;

/// WinEvent ids that mean Explorer may have re-raised its `Shell_TrayWnd`.
pub(super) const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
pub(super) const EVENT_OBJECT_SHOW: u32 = 0x8002;
pub(super) const EVENT_OBJECT_REORDER: u32 = 0x8004;
pub(super) const OBJID_WINDOW: i32 = 0;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

/// Ping-pong guard: at most this many spy re-raises per window before the
/// hook backs off until the window elapses (another topmost `Shell_TrayWnd`
/// fighting for the top slot must never turn into a busy loop).
pub(super) const REASSERT_BURST_MAX: u32 = 8;
pub(super) const REASSERT_BURST_WINDOW: Duration = Duration::from_secs(1);

/// Window property naming the taskband; `ITaskbarList::HrInit` reads it from
/// the first `Shell_TrayWnd` it finds, which is the spy while it sits on top.
const TASKBAND_PROP: &str = "TaskbandHWND";

type WinEventProc = unsafe extern "system" fn(HANDLE, u32, HWND, i32, i32, u32, u32);

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        hmod: HMODULE,
        callback: Option<WinEventProc>,
        id_process: u32,
        id_thread: u32,
        flags: u32,
    ) -> HANDLE;
    fn UnhookWinEvent(hook: HANDLE) -> i32;
}

/// Whether an Explorer WinEvent can mean its `Shell_TrayWnd` moved above the
/// spy. Foreground and reorder events are taken as-is (both are rare and the
/// follow-up check is a single `FindWindowW`); `SHOW` only for the tray itself,
/// so File Explorer menus and tooltips in the same process are ignored.
#[must_use]
pub fn is_reassert_trigger(event: u32, id_object: i32, hwnd: usize, explorer_tray: usize) -> bool {
    match event {
        EVENT_SYSTEM_FOREGROUND | EVENT_OBJECT_REORDER => true,
        EVENT_OBJECT_SHOW => id_object == OBJID_WINDOW && hwnd != 0 && hwnd == explorer_tray,
        _ => false,
    }
}

/// Whether the spy lost the top `Shell_TrayWnd` slot that `Shell_NotifyIconW`
/// delivers to. `top` is `FindWindowW("Shell_TrayWnd")`; 0 means none found.
#[must_use]
pub fn spy_needs_raise(top: usize, spy: usize) -> bool {
    spy != 0 && top != 0 && top != spy
}

/// Rate limit for spy re-raises (see [`REASSERT_BURST_MAX`]).
#[derive(Debug, Default)]
pub struct ReassertBudget {
    window_start: Option<Instant>,
    used: u32,
}

impl ReassertBudget {
    /// Spends one re-raise at `now`; false once the burst is exhausted until
    /// [`REASSERT_BURST_WINDOW`] has passed since the window opened.
    pub fn allow(&mut self, now: Instant) -> bool {
        match self.window_start {
            Some(start) if now.saturating_duration_since(start) < REASSERT_BURST_WINDOW => {
                if self.used >= REASSERT_BURST_MAX {
                    return false;
                }
                self.used += 1;
            }
            _ => {
                self.window_start = Some(now);
                self.used = 1;
            }
        }
        true
    }
}

thread_local! {
    /// Explorer-scoped WinEvent hooks owned by the spy thread (callbacks are
    /// delivered to this thread's message loop).
    static EXPLORER_HOOKS: RefCell<Vec<HANDLE>> = const { RefCell::new(Vec::new()) };
    static EXPLORER_HOOK_PID: Cell<u32> = const { Cell::new(0) };
    static EXPLORER_TRAY_HWND: Cell<usize> = const { Cell::new(0) };
    /// Window and process of the Explorer taskbar that holds the icons the store and the
    /// callback cache describe.
    static OBSERVED_TRAY: Cell<Option<(usize, u32)>> = const { Cell::new(None) };
    static REASSERT_BUDGET: RefCell<ReassertBudget> = RefCell::new(ReassertBudget::default());
    static STARTUP: Cell<Option<Instant>> = const { Cell::new(None) };
    static RETRY_PENDING: Cell<bool> = const { Cell::new(false) };
}

/// Whether Explorer refused `event` because it already shows the icon. An app that was
/// running before the observer answers `TaskbarCreated` this way, and nothing else may ever
/// announce its icon. A GUID can also be refused for belonging to another executable, so
/// `owns_guid` has to confirm that it is the sender's (on Windows 10, where
/// `NotifyIconSettings` is absent, only already-tracked or cached registrations confirm it).
#[must_use]
pub(super) fn is_repeated_add(
    event: &ParsedTrayEvent,
    owns_guid: impl FnOnce(&str) -> bool,
) -> bool {
    event.message == NIM_ADD && event.guid.as_deref().is_none_or(owns_guid)
}

/// Checks GUID ownership for a rejected `NIM_ADD` without scanning the registry
/// when the live store or same-session registration cache already knows the owner.
fn owns_rejected_guid(
    guid: &str,
    pid: u32,
    explorer_pid: u32,
    exe_path: &str,
    hwnd: usize,
) -> bool {
    let tracked = store()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .guid_owner_matches(guid, pid, hwnd, exe_path);
    if let Some(matches) = tracked {
        return matches;
    }
    if cache::owns_guid(guid, pid, explorer_pid, exe_path, hwnd) {
        return true;
    }
    crate::tray_host::guid_ownership(guid, exe_path) == crate::tray_host::GuidOwnership::Confirmed
}

/// Whether Explorer denies knowing the icon. It fails every position request while its taskbar
/// is hidden, so the failure only means something while the taskbar is visible.
fn icon_is_gone(hwnd: usize, uid: Option<u32>, guid: Option<&str>) -> bool {
    native_tray::find().is_some_and(|tray| {
        // SAFETY: read-only query of a window handle.
        unsafe { IsWindowVisible(tray.hwnd as HWND) != 0 }
    }) && !crate::tray_host::notification_icon_exists(hwnd, uid, guid)
}

/// Whether `TaskbarCreated` announced another taskbar than the one observed so far.
///
/// Explorer also broadcasts it when the DPI of the primary display changes. Its taskbar
/// then still holds every icon and rejects the repeated `NIM_ADD` of the apps, so icons
/// forgotten at that point would not come back until their app modifies them.
#[must_use]
pub(super) fn taskbar_was_replaced(
    observed: Option<(usize, u32)>,
    current: Option<(usize, u32)>,
) -> bool {
    current.is_none() || observed != current
}

fn current_tray() -> Option<(usize, u32)> {
    native_tray::find().map(|tray| (tray.hwnd, tray.pid))
}

fn uninstall_explorer_hooks() {
    EXPLORER_HOOKS.with_borrow_mut(|hooks| {
        for hook in hooks.drain(..) {
            // SAFETY: each handle came from a successful `SetWinEventHook` on
            // this thread and is released exactly once.
            unsafe { UnhookWinEvent(hook) };
        }
    });
    EXPLORER_HOOK_PID.set(0);
    EXPLORER_TRAY_HWND.set(0);
}

/// (Re)installs the Explorer-scoped Z-order hooks; a no-op while the hooked
/// Explorer process is unchanged. Must run on the spy thread.
fn install_explorer_hooks() {
    let Some(explorer) = native_tray::find() else {
        uninstall_explorer_hooks();
        return;
    };
    EXPLORER_TRAY_HWND.set(explorer.hwnd);
    if explorer.pid == 0 || EXPLORER_HOOK_PID.get() == explorer.pid {
        return;
    }
    uninstall_explorer_hooks();
    EXPLORER_TRAY_HWND.set(explorer.hwnd);
    let mut installed = Vec::with_capacity(2);
    for (min, max) in [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_OBJECT_SHOW, EVENT_OBJECT_REORDER),
    ] {
        // SAFETY: out-of-context hook limited to Explorer's process; the
        // callback never panics and runs on this thread's message loop.
        let hook = unsafe {
            SetWinEventHook(
                min,
                max,
                std::ptr::null_mut(),
                Some(explorer_zorder_event),
                explorer.pid,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if !hook.is_null() {
            installed.push(hook);
        }
    }
    if !installed.is_empty() {
        EXPLORER_HOOK_PID.set(explorer.pid);
    }
    EXPLORER_HOOKS.with_borrow_mut(|hooks| hooks.extend(installed));
}

pub(super) fn startup_interval(elapsed: Duration) -> Option<u32> {
    match elapsed.as_secs() {
        0..30 => Some(500),
        30..120 => Some(2_000),
        _ => None,
    }
}

/// Longest bounded wait for Explorer's taskbar content before the forwarding
/// spy is created anyway (fail-open to the previous behavior).
pub(super) const STARTUP_SHELL_WAIT_MAX: Duration = Duration::from_secs(60);
const STARTUP_SHELL_WAIT_SLICE: Duration = Duration::from_millis(250);

/// Whether the spy startup keeps waiting for Explorer's taskbar content.
/// A fake `Shell_TrayWnd` created above Explorer while the taskbar is still
/// initializing intercepts the shell's own `FindWindow` lookups, and messages
/// forwarded in that window have no usable target.
#[must_use]
pub(super) fn startup_should_wait(
    elapsed: Duration,
    shell_initialized: bool,
    stopped: bool,
) -> bool {
    !stopped && !shell_initialized && elapsed < STARTUP_SHELL_WAIT_MAX
}

/// Bounded, stop-aware wait before creating the spy window. Returns whether
/// Explorer's taskbar content was observed before the wait ended.
fn wait_for_shell_content() -> bool {
    let start = Instant::now();
    let mut initialized = opentaskbar_shell::native_tray::is_shell_initialized();
    while startup_should_wait(
        start.elapsed(),
        initialized,
        STOP_REQUESTED.load(Ordering::Acquire),
    ) {
        std::thread::sleep(STARTUP_SHELL_WAIT_SLICE);
        initialized = opentaskbar_shell::native_tray::is_shell_initialized();
    }
    opentaskbar_core::log::startup_mark(
        "TraySpyWait",
        &[
            ("shell_initialized", initialized.to_string()),
            (
                "explorer_present",
                opentaskbar_shell::native_tray::find().is_some().to_string(),
            ),
            ("waited_ms", start.elapsed().as_millis().to_string()),
        ],
    );
    initialized
}

fn schedule_startup_check(hwnd: HWND, start: Instant) {
    let Some(delay) = startup_interval(start.elapsed()) else {
        STARTUP.set(None);
        return;
    };
    // SAFETY: the spy thread owns this window and private timer. On failure
    // leave monitoring to the existing Explorer WinEvent hooks.
    let timer = unsafe { SetTimer(hwnd, TIMER_STARTUP_CHECK, delay, None) };
    STARTUP.set((timer != 0).then_some(start));
}

/// Re-raises the spy above Explorer's `Shell_TrayWnd` when it lost the top slot,
/// unless `appbar` has intentionally yielded the spy behind Explorer during an
/// in-flight `SHAppBarMessage`.
fn reassert_spy_zorder(allow_retry: bool) {
    if opentaskbar_shell::appbar::notifications_suspended()
        || opentaskbar_shell::appbar::is_spy_yielded()
    {
        return;
    }
    let spy = SPY_HWND.load(Ordering::Acquire);
    if spy == 0 {
        return;
    }
    let class_name = wide("Shell_TrayWnd");
    // SAFETY: plain top-level window lookup by class name.
    let top = unsafe { FindWindowW(class_name.as_ptr(), std::ptr::null()) } as usize;
    if !spy_needs_raise(top, spy) {
        return;
    }
    if REASSERT_BUDGET.with_borrow_mut(|budget| budget.allow(Instant::now())) {
        mirror_explorer_rect(spy as HWND);
        // SAFETY: verify the first window again after the attempted raise.
        if unsafe { FindWindowW(class_name.as_ptr(), std::ptr::null()) } as usize == spy {
            return;
        }
    }
    // Another event may never arrive after a rate-limited burst. Coalesce
    // rechecks and let a failed retry fall back to the event hooks.
    if allow_retry && !RETRY_PENDING.get() {
        // SAFETY: the spy thread owns the window and this private timer.
        let timer = unsafe {
            SetTimer(
                spy as HWND,
                TIMER_RETRY,
                REASSERT_BURST_WINDOW.as_millis() as u32,
                None,
            )
        };
        RETRY_PENDING.set(timer != 0);
    }
}

unsafe extern "system" fn explorer_zorder_event(
    _hook: HANDLE,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if is_reassert_trigger(event, id_object, hwnd as usize, EXPLORER_TRAY_HWND.get()) {
        reassert_spy_zorder(true);
    }
}

/// Copies Explorer's taskband property onto the spy so `ITaskbarList` (taskbar
/// buttons, progress, and apps that set up media controls with it) keeps
/// working while the spy is the `Shell_TrayWnd` apps find first.
fn mirror_taskband_prop(spy_hwnd: HWND, explorer_hwnd: HWND) {
    let name = wide(TASKBAND_PROP);
    // SAFETY: both handles are live `Shell_TrayWnd` windows and `name` is a
    // NUL-terminated wide string that outlives the calls.
    unsafe {
        let band = GetPropW(explorer_hwnd, name.as_ptr());
        if band.is_null() {
            RemovePropW(spy_hwnd, name.as_ptr());
        } else if GetPropW(spy_hwnd, name.as_ptr()) != band {
            SetPropW(spy_hwnd, name.as_ptr(), band);
        }
    }
}

#[repr(C)]
struct CopyDataStruct {
    tag: usize,
    size: u32,
    payload: *const c_void,
}

static STORE: OnceLock<Mutex<LiveTrayStore>> = OnceLock::new();
static UPDATE_TARGETS: OnceLock<Mutex<std::collections::HashMap<usize, u32>>> = OnceLock::new();

/// Register a same-process UI window that needs to redraw live tray data.
pub fn subscribe_updates(hwnd: usize, message: u32) {
    UPDATE_TARGETS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(hwnd, message);
}

pub fn unsubscribe_updates(hwnd: usize) {
    if let Some(targets) = UPDATE_TARGETS.get() {
        targets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&hwnd);
    }
}

/// Drops only the subscriptions whose posted message failed to reach them.
///
/// A subscription re-registered with a different message while the post was in
/// flight is kept: its entry no longer matches the attempted `(hwnd, message)`.
pub(super) fn retain_delivered(
    targets: &mut std::collections::HashMap<usize, u32>,
    stale: &[(usize, u32)],
) {
    for &(hwnd, message) in stale {
        if targets.get(&hwnd) == Some(&message) {
            targets.remove(&hwnd);
        }
    }
}

fn notify_updates() {
    let Some(targets) = UPDATE_TARGETS.get() else {
        return;
    };
    // Copy the subscriptions out under the lock and post after unlocking: the
    // same lock is held by dock startup/shutdown, and neither the process query
    // nor `PostMessageW` may extend our hold on it.
    let snapshot: Vec<(usize, u32)> = targets
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(&hwnd, &message)| (hwnd, message))
        .collect();
    let mut stale = Vec::new();
    for (hwnd, message) in snapshot {
        let mut pid = 0;
        // SAFETY: Validate the owning process before posting to the subscribed window.
        let delivered = unsafe {
            GetWindowThreadProcessId(hwnd as HWND, &raw mut pid);
            pid == std::process::id()
                && windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    hwnd as HWND,
                    message,
                    0,
                    0,
                ) != 0
        };
        if !delivered {
            stale.push((hwnd, message));
        }
    }
    if !stale.is_empty() {
        retain_delivered(
            &mut targets.lock().unwrap_or_else(PoisonError::into_inner),
            &stale,
        );
    }
}

static TASKBAR_GENERATION: AtomicUsize = AtomicUsize::new(0);
static SPY_RUNNING: AtomicBool = AtomicBool::new(false);
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static SPY_HWND: AtomicUsize = AtomicUsize::new(0);
static TASKBAR_CREATED_MSG: AtomicUsize = AtomicUsize::new(0);
static SPY_THREAD: OnceLock<Mutex<Option<JoinHandle<()>>>> = OnceLock::new();

fn store() -> &'static Mutex<LiveTrayStore> {
    STORE.get_or_init(|| Mutex::new(LiveTrayStore::default()))
}

/// Returns the observed Explorer taskbar generation for cache invalidation.
#[must_use]
pub fn taskbar_generation() -> usize {
    TASKBAR_GENERATION.load(Ordering::Acquire)
}

fn mirror_explorer_rect(spy_hwnd: HWND) {
    if opentaskbar_shell::appbar::is_spy_yielded() {
        return;
    }
    let Some(explorer) = native_tray::find() else {
        return;
    };
    mirror_taskband_prop(spy_hwnd, explorer.hwnd as HWND);
    let mut rc = RECT::default();
    // SAFETY: `explorer.hwnd` is a validated Explorer `Shell_TrayWnd` handle.
    if unsafe { GetWindowRect(explorer.hwnd as HWND, &raw mut rc) } != 0 {
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        // SAFETY: repositions our own hidden spy window above Explorer in Z-order
        // without activating or showing it.
        unsafe {
            SetWindowPos(
                spy_hwnd,
                HWND_TOPMOST,
                rc.left,
                rc.top,
                w,
                h,
                SWP_NOACTIVATE,
            );
        }
    } else {
        // SAFETY: ensures our hidden spy window stays topmost without showing it.
        unsafe {
            SetWindowPos(
                spy_hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

// Observed on Windows 11 with Precision Touchpad swipes. Windows queries the
// first Shell_TrayWnd synchronously, then posts repeated show/restore commands.
// These are private messages. Only relay the observed scalar payloads.
const WM_QUERY_DESKTOP: u32 = WM_USER + 0x1C6;
const WM_DESKTOP_GESTURE: u32 = WM_USER + 0x179;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum DesktopGesture {
    Query,
    Post(WPARAM),
}

pub(super) fn desktop_gesture(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<DesktopGesture> {
    match (msg, wparam, lparam) {
        (WM_QUERY_DESKTOP, 0, 0) => Some(DesktopGesture::Query),
        (WM_DESKTOP_GESTURE, 2 | 3, 0) => Some(DesktopGesture::Post(wparam)),
        _ => None,
    }
}

fn forward_desktop_gesture(gesture: DesktopGesture) -> LRESULT {
    // Re-discover the real tray after Explorer restarts. During the gap the
    // default window response is zero and commands must not be replayed.
    let Some(explorer) = native_tray::find() else {
        return 0;
    };
    let target = explorer.hwnd as HWND;
    let mut result = 0;
    // SAFETY: native_tray::find excludes our own process. All parameters are
    // scalars. Bound the synchronous input path if Explorer is unresponsive.
    let delivered = unsafe {
        match gesture {
            DesktopGesture::Query => {
                SendMessageTimeoutW(
                    target,
                    WM_QUERY_DESKTOP,
                    0,
                    0,
                    SMTO_ABORTIFHUNG,
                    50,
                    &raw mut result,
                ) != 0
            }
            DesktopGesture::Post(command) => {
                PostMessageW(target, WM_DESKTOP_GESTURE, command, 0) != 0
            }
        }
    };
    if !delivered {
        // One swipe can generate many messages while Explorer is hung.
        static WARN_ONCE: std::sync::Once = std::sync::Once::new();
        WARN_ONCE.call_once(|| {
            opentaskbar_core::log::warn("Desktop gesture delivery to Explorer failed");
        });
        return 0;
    }
    result as LRESULT
}

unsafe extern "system" fn spy_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED_MSG.load(Ordering::Relaxed) as u32;

    if let Some(gesture) = desktop_gesture(msg, wparam, lparam) {
        return forward_desktop_gesture(gesture);
    }

    if msg == WM_COPYDATA {
        let mut observed_event = None;
        let mut icon_rect_request = None;
        if lparam != 0 {
            // SAFETY: `lparam` is a valid `COPYDATASTRUCT` pointer for the
            // duration of `WM_COPYDATA`.
            let cds = unsafe { &*(lparam as *const CopyDataStruct) };
            if cds.tag == COPYDATA_ICON_RECT
                && !cds.payload.is_null()
                && cds.size <= SHELL_TRAY_MAX_BYTES
            {
                // SAFETY: `payload` holds `size` readable bytes until this message returns.
                icon_rect_request = Some(unsafe {
                    std::slice::from_raw_parts(cds.payload.cast::<u8>(), cds.size as usize)
                });
            }
            // Cap WM_COPYDATA payload before forming a slice (max valid
            // SHELLTRAYDATA layout is < 1 KiB; avoids UB on x86 and huge reads).
            if cds.tag == COPYDATA_TRAY_NOTIFY
                && !cds.payload.is_null()
                && shell_tray_payload_size_supported(cds.size)
            {
                // SAFETY: `payload` holds `size` readable bytes for `WM_COPYDATA`.
                let bytes = unsafe {
                    std::slice::from_raw_parts(cds.payload.cast::<u8>(), cds.size as usize)
                };
                if let Some(mut event) = parse_shell_tray_data(bytes) {
                    let mut pid = 0u32;
                    if event.hwnd != 0 {
                        // SAFETY: Win32 validates the candidate HWND.
                        unsafe { GetWindowThreadProcessId(event.hwnd as HWND, &raw mut pid) };
                    }
                    // Skip our own hosted pinned-tray mirror icons so we never
                    // list OpenTaskbar's own duplicate icons.
                    if pid != std::process::id() && (pid != 0 || event.guid.is_some()) {
                        let exe_path = tray_process_image_path(pid);
                        if event.message == NIM_DELETE {
                            LAST_PROCESS_IMAGE.with(|cached| {
                                if cached
                                    .borrow()
                                    .as_ref()
                                    .is_some_and(|(owner, _, _)| *owner == pid)
                                {
                                    *cached.borrow_mut() = None;
                                }
                            });
                        }
                        // The sender is still inside Shell_NotifyIcon. Read the icon
                        // while its borrowed handle is valid; retain only owned pixels.
                        event.image = event.icon_handle.and_then(|handle| {
                            if handle == 0 {
                                Some(crate::icon_cache::RawIcon {
                                    width: 1,
                                    height: 1,
                                    pixels: std::sync::Arc::from([0; 4]),
                                })
                            } else {
                                // A handle can be reused or its contents can change.
                                // Compare owned pixels after decoding while it is valid.
                                crate::icon_cache::tray_hicon_to_bgra(handle as _)
                            }
                        });
                        observed_event = Some((event, pid, exe_path));
                    }
                }
            }
        }
        // Always forward every `WM_COPYDATA` (AppBar, NotifyIcon, GetRect, etc.)
        // to Explorer's real `Shell_TrayWnd` with a bounded timeout so a hung
        // Explorer can never deadlock the spy thread or calling apps.
        if let Some(explorer) = native_tray::find()
            && explorer.hwnd != hwnd as usize
        {
            let mut result = 0usize;
            // SAFETY: forwarding the live `WM_COPYDATA` to Explorer's validated
            // `Shell_TrayWnd` with `SMTO_ABORTIFHUNG` and a 2 s cap.
            let ok = unsafe {
                SendMessageTimeoutW(
                    explorer.hwnd as HWND,
                    WM_COPYDATA,
                    wparam,
                    lparam,
                    SMTO_ABORTIFHUNG | SMTO_NORMAL,
                    2_000,
                    &raw mut result,
                )
            };
            if ok != 0 {
                if let Some((mut event, pid, exe_path)) = observed_event {
                    if result == 0
                        && !is_repeated_add(&event, |guid| {
                            owns_rejected_guid(guid, pid, explorer.pid, &exe_path, event.hwnd)
                        })
                    {
                        return 0;
                    }
                    cache::observe(&event, pid, &exe_path, explorer.pid, result != 0);
                    if event.message == NIM_DELETE {
                        clicked_icon::forget(&event);
                    }
                    // A declared protocol outranks the one this update suggests.
                    event.implied_version =
                        cache::declared_version(&event, pid, &exe_path).or(event.implied_version);
                    let mut store = store().lock().unwrap_or_else(PoisonError::into_inner);
                    let changed = if result == 0 {
                        store.apply_repeated_add(event, pid, exe_path)
                    } else {
                        store.apply(event, pid, exe_path)
                    };
                    drop(store);
                    if changed {
                        notify_updates();
                    }
                }
                if result == 0
                    && let Some(corner) = icon_rect_request.and_then(clicked_icon::corner)
                {
                    return corner as LRESULT;
                }
                return result as LRESULT;
            }
        }
        return 0;
    }

    if taskbar_created != 0 && msg == taskbar_created {
        // Sent by Explorer when `wParam == 0` (not our own startup broadcast).
        if wparam == 0 {
            let current = current_tray();
            if taskbar_was_replaced(OBSERVED_TRAY.replace(current), current) {
                TASKBAR_GENERATION.fetch_add(1, Ordering::AcqRel);
                cache::clear();
                store()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clear();
                notify_updates();
            }
            mirror_explorer_rect(hwnd);
            schedule_startup_check(hwnd, Instant::now());
            // A restarted Explorer has a new PID; follow it.
            install_explorer_hooks();
            // SAFETY: arms a one-shot timer on our own spy window so apps that
            // finish re-initializing after an Explorer restart register through us.
            unsafe {
                let _ = SetTimer(hwnd, TIMER_REBROADCAST, REBROADCAST_DELAY_MS, None);
            }
        }
        return 0;
    }

    if msg == opentaskbar_shell::appbar::WM_SHELL_TRAY_SPY_YIELD {
        let insert_after = if opentaskbar_shell::appbar::is_spy_yielded() {
            HWND_BOTTOM
        } else {
            HWND_TOPMOST
        };
        // SAFETY: adjusts Z-order of our own hidden spy window on its owning
        // thread so callers never deadlock on cross-thread `SetWindowPos`.
        unsafe {
            SetWindowPos(
                hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        if insert_after == HWND_TOPMOST {
            reassert_spy_zorder(true);
        }
        return 0;
    }

    match msg {
        WM_TIMER if wparam == TIMER_STARTUP_CHECK => {
            // SAFETY: cancel before changing cadence or ending the startup window.
            unsafe { KillTimer(hwnd, TIMER_STARTUP_CHECK) };
            if let Some(start) = STARTUP.take() {
                reassert_spy_zorder(true);
                schedule_startup_check(hwnd, start);
            }
            0
        }
        WM_TIMER if wparam == TIMER_RETRY => {
            // SAFETY: consume one delayed recheck on this window.
            unsafe { KillTimer(hwnd, TIMER_RETRY) };
            if RETRY_PENDING.replace(false) {
                reassert_spy_zorder(false);
            }
            0
        }
        WM_TIMER if wparam == TIMER_REBROADCAST => {
            // SAFETY: cancels our own one-shot timer.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_REBROADCAST);
            }
            mirror_explorer_rect(hwnd);
            if taskbar_created != 0
                && opentaskbar_shell::native_tray::find().is_some()
                && !STOP_REQUESTED.load(Ordering::Acquire)
            {
                // SAFETY: asynchronous broadcast so late-starting tray apps
                // register their icons through our spy.
                unsafe {
                    SendNotifyMessageW(HWND_BROADCAST, taskbar_created, SELF_BROADCAST_WPARAM, 0);
                }
            }
            0
        }
        WM_SYSCOMMAND => {
            // `DefWindowProcW` handles `SC_TASKLIST` by posting `WM_SYSCOMMAND(SC_TASKLIST)`
            // to `FindWindowW("Shell_TrayWnd", NULL)`, which resolves to this spy window
            // when it sits above Explorer in Z-order, creating a 100% 1-core infinite spin
            // loop whenever Start is triggered. Forward asynchronously to Explorer's real
            // `Shell_TrayWnd` (never back to `hwnd`) and consume the message.
            if (wparam & 0xFFF0) == SC_TASKLIST as usize
                && let Some(explorer) = native_tray::find()
                && explorer.hwnd != hwnd as usize
            {
                // SAFETY: asynchronous post to Explorer's validated `Shell_TrayWnd`.
                unsafe {
                    let _ = PostMessageW(explorer.hwnd as HWND, WM_SYSCOMMAND, wparam, lparam);
                }
            }
            0
        }
        WM_DESTROY => {
            // SAFETY: cancels any pending one-shot timer on teardown.
            unsafe {
                let _ = KillTimer(hwnd, TIMER_REBROADCAST);
                let _ = KillTimer(hwnd, TIMER_STARTUP_CHECK);
                let _ = KillTimer(hwnd, TIMER_RETRY);
            }
            SPY_HWND.store(0, Ordering::Release);
            opentaskbar_shell::appbar::set_shell_tray_spy_hwnd(0);
            let name = wide(TASKBAND_PROP);
            // SAFETY: a window's properties must be removed before it is destroyed.
            unsafe { RemovePropW(hwnd, name.as_ptr()) };
            // SAFETY: exits the spy thread's `GetMessageW` loop.
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => {
            // SAFETY: default Win32 message processing for our hidden window.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

/// Starts the event-driven `Shell_TrayWnd` forwarding spy thread if not already
/// running, and broadcasts `TaskbarCreated` once so already-running apps
/// re-register their live tray icons.
pub fn start() -> bool {
    if SPY_RUNNING.swap(true, Ordering::AcqRel) {
        return true;
    }
    STOP_REQUESTED.store(false, Ordering::Release);
    let handle = std::thread::Builder::new()
        .name("opentaskbar-live-tray".to_owned())
        .spawn(run_spy_thread);
    if let Ok(thread) = handle {
        *SPY_THREAD
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(thread);
        true
    } else {
        SPY_RUNNING.store(false, Ordering::Release);
        false
    }
}

fn run_spy_thread() {
    // Do not publish a fake `Shell_TrayWnd` while Explorer is still building
    // its taskbar (or between shell instances): early `FindWindow` lookups
    // would hit this window while there is nothing to relay to. Bounded and
    // fail-open, and the wait aborts as soon as the dock stops.
    let shell_initialized = wait_for_shell_content();
    if STOP_REQUESTED.load(Ordering::Acquire) {
        SPY_RUNNING.store(false, Ordering::Release);
        return;
    }
    let class_name = wide("Shell_TrayWnd");
    // SAFETY: `GetModuleHandleW(null)` returns the current executable's HINSTANCE.
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(spy_wnd_proc),
        hInstance: hinstance,
        lpszClassName: class_name.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: registering a process-local `Shell_TrayWnd` class for our spy.
    let atom = unsafe { RegisterClassExW(&raw const wc) };

    let tc_name = wide("TaskbarCreated");
    // SAFETY: registers the standard shell restart broadcast message.
    let tc_msg = unsafe { RegisterWindowMessageW(tc_name.as_ptr()) };
    TASKBAR_CREATED_MSG.store(tc_msg as usize, Ordering::Relaxed);

    // SAFETY: creates a hidden, non-activating topmost window on this thread.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        if atom != 0 {
            // SAFETY: unregister class if window creation failed.
            unsafe { UnregisterClassW(class_name.as_ptr(), hinstance) };
        }
        SPY_RUNNING.store(false, Ordering::Release);
        return;
    }

    // Pair publication with request_stop: either the worker sees the stop
    // flag here or the caller sees the window and wakes its message loop.
    SPY_HWND.store(hwnd as usize, Ordering::SeqCst);
    opentaskbar_shell::appbar::set_shell_tray_spy_hwnd(hwnd as usize);
    if STOP_REQUESTED.load(Ordering::SeqCst) {
        // `stop()` raced ahead of `CreateWindowExW`; tear down immediately
        // instead of entering `GetMessageW` and deadlocking `thread.join()`.
        // SAFETY: destroying our own window on its owning thread.
        unsafe { DestroyWindow(hwnd) };
        SPY_HWND.store(0, Ordering::Release);
        opentaskbar_shell::appbar::set_shell_tray_spy_hwnd(0);
        if atom != 0 {
            // SAFETY: unregister our class after our window has been destroyed.
            unsafe { UnregisterClassW(class_name.as_ptr(), hinstance) };
        }
        SPY_RUNNING.store(false, Ordering::Release);
        return;
    }
    let writer = cache::start();
    // Allow `WM_COPYDATA` across integrity levels (UIPI).
    // SAFETY: `hwnd` is our own live window.
    unsafe {
        ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
    }
    OBSERVED_TRAY.set(current_tray());
    mirror_explorer_rect(hwnd);
    install_explorer_hooks();

    schedule_startup_check(hwnd, Instant::now());

    // Ask already-running apps to re-register their tray icons through our spy
    // (which forwards every packet to Explorer so Explorer stays in sync).
    // Without a real Explorer tray there is no relay target: broadcasting would
    // only make apps send registrations into a window that must answer 0.
    let explorer_present = opentaskbar_shell::native_tray::find().is_some();
    let rebroadcast = tc_msg != 0 && explorer_present && !STOP_REQUESTED.load(Ordering::Acquire);
    if rebroadcast {
        // SAFETY: asynchronous broadcast so a hung window cannot block startup.
        unsafe {
            SendNotifyMessageW(HWND_BROADCAST, tc_msg, SELF_BROADCAST_WPARAM, 0);
            let _ = SetTimer(hwnd, TIMER_REBROADCAST, REBROADCAST_DELAY_MS, None);
        }
    }
    opentaskbar_core::log::startup_mark(
        "TraySpyStarted",
        &[
            ("hwnd", format!("{:#x}", hwnd as usize)),
            ("shell_initialized", shell_initialized.to_string()),
            ("explorer_present", explorer_present.to_string()),
            ("rebroadcast", rebroadcast.to_string()),
        ],
    );

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: standard Win32 message loop for this thread's window.
    unsafe {
        while !STOP_REQUESTED.load(Ordering::Acquire)
            && GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0
        {
            TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
        if SPY_HWND.load(Ordering::Acquire) != 0 {
            DestroyWindow(hwnd);
        }
    }

    uninstall_explorer_hooks();
    // The dock may be staying open beside Explorer. Retire live registrations
    // before waiting for the cache writer, so fallback icons become eligible.
    store()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    notify_updates();
    cache::stop(writer);
    SPY_HWND.store(0, Ordering::Release);
    if atom != 0 {
        // SAFETY: unregister our class after our window has been destroyed.
        unsafe { UnregisterClassW(class_name.as_ptr(), hinstance) };
    }
    SPY_RUNNING.store(false, Ordering::Release);
}

/// Signal the observer without waiting on Explorer or the cache writer.
pub fn request_stop() {
    if STOP_REQUESTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let hwnd = SPY_HWND.load(Ordering::SeqCst);
    if hwnd != 0 {
        // SAFETY: pointer-free wake only. A full queue also wakes the worker.
        unsafe {
            PostMessageW(hwnd as HWND, WM_NULL, 0, 0);
        }
    }
}

/// Stops the forwarding spy window and waits for its thread to exit cleanly.
pub fn stop() {
    request_stop();
    if let Some(lock) = SPY_THREAD.get()
        && let Some(thread) = lock.lock().unwrap_or_else(PoisonError::into_inner).take()
    {
        let _ = thread.join();
    }
    SPY_RUNNING.store(false, Ordering::Release);
}

/// Returns whether the live tray spy is currently active.
#[must_use]
pub fn is_running() -> bool {
    SPY_RUNNING.load(Ordering::Acquire) && SPY_HWND.load(Ordering::Acquire) != 0
}

/// Returns a validated snapshot of all currently active, visible live tray
/// icons, pruning any dead/recycled HWNDs or exited processes on demand. The
/// Win32 validation runs outside the store lock: the table is copied under
/// the lock, probed unlocked, and only the failed entries are pruned.
#[must_use]
pub fn snapshot() -> Vec<LiveTrayIcon> {
    validated_visible_icons(store(), TrayValidationCandidate::is_valid)
}

// Registry entries last beyond icon removal. Only use them as fallback for
// registrations the observer has never seen during this Explorer session.
pub fn observed_pin_keys() -> std::collections::HashSet<String> {
    store()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .observed_pin_keys()
}

/// Render from the owned data without querying every foreign process on the UI thread.
pub fn cached_snapshot() -> Vec<LiveTrayIcon> {
    store()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .visible_icons()
}

#[cfg(test)]
#[path = "../../tests/unit/live_tray_spy_tests.rs"]
mod tests;
