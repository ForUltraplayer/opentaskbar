//! Tracks whether the Windows Start menu is open. A closed Start menu often
//! stays the foreground window but is cloaked by DWM, so the open state follows
//! its `EVENT_OBJECT_CLOAKED` / `EVENT_OBJECT_UNCLOAKED` events as well as
//! `EVENT_SYSTEM_FOREGROUND`.
//!
//! Windows 10 2004+ and Windows 11 use StartMenuExperienceHost.exe. Other
//! ShellExperienceHost overlays are classified separately for auto-hide;
//! the Start state never depends on localized window titles.
//!
//! A Start button press within a [-60 ms, +150 ms] grace around the cloak counts
//! as dismissing the menu rather than reopening it (`WasOpenAtPress` in reference).
//! The cloak is authoritative: it stamps `closed_at` even if the cached state
//! was already closed, so repeated cloak events cannot erase the grace window.
//! A genuine cloak also clears the shell's anchored flag instead of relying on
//! the worker liveness monitor alone. Foreground changes never create the grace
//! stamp, so Alt+Tab / dock activation cannot fake a "Start just closed" signal.
#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::fn_params_excessive_bools,
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls,
    clippy::semicolon_if_nothing_returned
)]

use std::collections::HashMap;
use std::panic::catch_unwind;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOTOWNER, GetAncestor, GetForegroundWindow, GetWindowRect,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible,
};

use opentaskbar_core::log;
const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;
const OBJID_WINDOW: i32 = 0;
const START_MENU_EXE: &str = "startmenuexperiencehost.exe";
const SHELL_HOST_EXE: &str = "shellexperiencehost.exe";
const SEARCH_EXES: [&str; 3] = ["searchhost.exe", "searchapp.exe", "searchui.exe"];

/// A press and its click belong to the same gesture for at most this long.
const PRESS_GESTURE_MAX: Duration = Duration::from_millis(1500);
const GRACE_BEFORE_MS: i128 = -60;
const GRACE_AFTER_MS: i128 = 150;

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

/// Cached shell process kind. Only StartExperience drives the Start state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum HostKind {
    #[default]
    None,
    StartExperience,
    ShellExperience,
    SearchHost,
}

#[derive(Default)]
struct SearchInner {
    owner: usize,
    input_host: usize,
    is_open: bool,
    closed_at: Option<Instant>,
    pressed_at: Option<Instant>,
    window: usize,
}

static SEARCH_STATE: Mutex<SearchInner> = Mutex::new(SearchInner {
    owner: 0,
    input_host: 0,
    is_open: false,
    closed_at: None,
    pressed_at: None,
    window: 0,
});

#[derive(Default)]
struct Inner {
    is_open: bool,
    closed_at: Option<Instant>,
    pressed_at: Option<Instant>,
    start_window: usize,
    /// The windows a real CLOAKED event dismissed. A cloaked handle is normally
    /// still alive, so it must be excluded from live "open" checks until an
    /// UNCLOAKED event clears it, otherwise a genuine close would toggle
    /// straight back open on the next press.
    closed_windows: DismissedWindows,
}

/// Start host windows dismissed by the current close. Windows 11 cloaks
/// several Start windows per close (three on current builds), all still alive
/// and visible; remembering only the last one let an earlier one read as
/// "open", so the next Start click closed nothing instead of opening Start.
/// Bounded: the oldest handle is dropped once the slots are full.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DismissedWindows([usize; 4]);

impl DismissedWindows {
    const NONE: Self = Self([0; 4]);

    fn contains(self, hwnd: usize) -> bool {
        hwnd != 0 && self.0.contains(&hwnd)
    }

    fn insert(&mut self, hwnd: usize) {
        if hwnd == 0 || self.contains(hwnd) {
            return;
        }
        self.0.rotate_right(1);
        self.0[0] = hwnd;
    }
}

static STATE: Mutex<Inner> = Mutex::new(Inner {
    is_open: false,
    closed_at: None,
    pressed_at: None,
    start_window: 0,
    closed_windows: DismissedWindows::NONE,
});
/// Dock and live Start-button rect captured at press time. Kept separate from
/// `Inner` because the open/close state tests construct `Inner` directly.
static PRESSED_ORIGIN: Mutex<(usize, (i32, i32, i32, i32))> = Mutex::new((0, (0, 0, 0, 0)));
static CLOAK_HOOK: AtomicIsize = AtomicIsize::new(0);
static FOREGROUND_HOOK: AtomicIsize = AtomicIsize::new(0);
static INSTALL: Mutex<()> = Mutex::new(());
type OpenedCallback = fn(usize, usize) -> bool;
static ON_OPENED: Mutex<Option<OpenedCallback>> = Mutex::new(None);
/// State-change subscriber for the dock wake path: `(menu just opened,
/// Start HWND)` on a fresh open, `(menu closed, 0)` on a genuine dismissal.
type StateChangedCallback = fn(bool, usize);
static ON_STATE_CHANGED: Mutex<Option<StateChangedCallback>> = Mutex::new(None);
static ON_FOREGROUND: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Reuse the shell foreground hook. The UI re-reads the current HWND on delivery.
pub fn on_foreground(callback: fn()) {
    ON_FOREGROUND.get_or_init(|| callback);
}
/// One notification per HWND in an open session. Foreground and uncloak can
/// arrive in either order, including more than 100 ms apart.
static LAST_OPENED_NOTIFY: Mutex<Option<usize>> = Mutex::new(None);

/// Host identity is stable per PID, so the expensive process query is cached
/// for a short window. `is_open_now()` walks host windows from a WinEvent hook,
/// where a repeated `OpenProcess` / `QueryFullProcessImageNameW` per window
/// would dominate cost. The TTL also ensures a recycled PID is re-queried.
static HOST_CACHE: LazyLock<Mutex<HashMap<u32, (HostKind, Instant)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const HOST_CACHE_MAX: usize = 256;
const HOST_CACHE_TTL: Duration = Duration::from_secs(2);

// ---------------------------------------------------------------------------
// Pure helpers (kept side-effect free so the state rules are testable).
// ---------------------------------------------------------------------------

/// Compares the executable by its file name, never by a bare path suffix.
fn exe_file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn host_kind_from_exe(path: &str) -> HostKind {
    let lower = exe_file_name(path).to_ascii_lowercase();
    match lower.as_str() {
        START_MENU_EXE => HostKind::StartExperience,
        SHELL_HOST_EXE => HostKind::ShellExperience,
        name if SEARCH_EXES.contains(&name) => HostKind::SearchHost,
        _ => HostKind::None,
    }
}

fn opened_state() -> (bool, Option<Instant>) {
    (true, None)
}

fn closed_state(now: Instant) -> (bool, Option<Instant>) {
    (false, Some(now))
}

/// Cloak is authoritative, but another genuinely visible Start window on the
/// same host process means the menu is still open through that window.
/// `on_closed` runs only for a genuine dismissal: that is where the shell's
/// anchored flag is cleared, alongside stamping the grace window.
fn cloak_transition_with(
    now: Instant,
    another_visible: bool,
    on_closed: impl FnOnce(),
) -> (bool, Option<Instant>) {
    if another_visible {
        opened_state()
    } else {
        on_closed();
        closed_state(now)
    }
}

fn cloak_transition(now: Instant, another_visible: bool) -> (bool, Option<Instant>) {
    cloak_transition_with(now, another_visible, || {})
}

/// Foreground loss and dock activation are not dismissals: refresh the cached
/// open flag while preserving (never creating) the cloak grace stamp.
fn foreground_closed_state(previous: Option<Instant>) -> (bool, Option<Instant>) {
    (false, previous)
}

/// Signed millisecond delta used by the press grace window.
pub fn closed_delta_ms(closed_at: Instant, press: Instant) -> i128 {
    if closed_at >= press {
        (closed_at - press).as_millis() as i128
    } else {
        -((press - closed_at).as_millis() as i128)
    }
}

fn within_grace(closed_at: Instant, press: Instant) -> bool {
    (GRACE_BEFORE_MS..=GRACE_AFTER_MS).contains(&closed_delta_ms(closed_at, press))
}

/// Uses the recorded button-down time while the press/click gesture is fresh;
/// otherwise treats the supplied instant as the press itself.
fn resolve_press_at(pressed_at: Option<Instant>, now: Instant) -> Instant {
    match pressed_at {
        Some(press) if press <= now && now.duration_since(press) <= PRESS_GESTURE_MAX => press,
        _ => now,
    }
}

fn was_open_at_press_impl(
    is_open: bool,
    open_now: bool,
    closed_at: Option<Instant>,
    press: Instant,
) -> bool {
    if is_open || open_now {
        return true;
    }
    closed_at.is_some_and(|closed| within_grace(closed, press))
}

/// Pure TTL check. Future timestamps saturate to fresh rather than panicking.
#[must_use]
fn host_cache_entry_fresh(sampled_at: Instant, now: Instant) -> bool {
    now.duration_since(sampled_at) < HOST_CACHE_TTL
}

/// A cloaked Start window is still open when it belongs to a host process and
/// has not been dismissed by a real CLOAKED event. Alt+Tab hides the flyout via
/// DWM cloaking without closing it, so filtering cloaked windows out broke the
/// Start-button toggle after a switcher session.
#[must_use]
fn window_counts_as_open(
    hwnd: usize,
    dismissed: DismissedWindows,
    alive: bool,
    visible: bool,
    cloaked: bool,
    include_cloaked: bool,
    host_is_start: bool,
) -> bool {
    hwnd != 0
        && !dismissed.contains(hwnd)
        && alive
        && visible
        && host_is_start
        && (!cloaked || include_cloaked)
}

/// Dock activation and foreground changes never enumerate windows: they either
/// keep a genuinely open Start flag or clear it while preserving the cloak
/// grace stamp.
#[must_use]
fn refresh_without_enumeration(
    cached_open: bool,
    closed_at: Option<Instant>,
) -> (bool, Option<Instant>) {
    if cached_open {
        opened_state()
    } else {
        foreground_closed_state(closed_at)
    }
}

// ---------------------------------------------------------------------------
// Win32 inspection.
// ---------------------------------------------------------------------------

fn process_exe(pid: u32) -> Option<String> {
    // SAFETY: limited query handle closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        (ok != 0 && len > 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

/// Returns the cached host kind for `pid`, calling `lookup` only when no fresh
/// entry exists. `now` is injected so the 2 s TTL is testable without sleeping.
/// A poisoned mutex degrades to a cache miss (fail-closed, as before).
fn cached_host_kind_with(
    pid: u32,
    now: Instant,
    lookup: impl FnOnce(u32) -> Option<String>,
) -> HostKind {
    if pid == 0 {
        return HostKind::None;
    }
    if let Ok(cache) = HOST_CACHE.lock()
        && let Some(&(cached, sampled_at)) = cache.get(&pid)
        && host_cache_entry_fresh(sampled_at, now)
    {
        return cached;
    }
    let kind = lookup(pid)
        .as_deref()
        .map(host_kind_from_exe)
        .unwrap_or(HostKind::None);
    if let Ok(mut cache) = HOST_CACHE.lock() {
        // Long sessions recycle PIDs; cap the cache instead of growing forever
        // and drop entries that have expired.
        cache.retain(|_, (_, sampled_at)| host_cache_entry_fresh(*sampled_at, now));
        if cache.len() >= HOST_CACHE_MAX {
            cache.clear();
        }
        cache.insert(pid, (kind, now));
    }
    kind
}

fn host_kind_for_pid(pid: u32) -> HostKind {
    cached_host_kind_with(pid, Instant::now(), process_exe)
}

/// True when `pid` belongs to a Start / Shell overlay process.
pub fn is_shell_overlay_host_pid(pid: u32) -> bool {
    matches!(
        host_kind_for_pid(pid),
        HostKind::StartExperience | HostKind::ShellExperience
    )
}

/// True when an executable path names a Start / Shell overlay process.
pub fn is_shell_overlay_host_exe(exe_path: &str) -> bool {
    matches!(
        host_kind_from_exe(exe_path),
        HostKind::StartExperience | HostKind::ShellExperience
    )
}

/// True when an executable path names a Start or Shell Experience host.
pub fn is_start_host_exe(exe_path: &str) -> bool {
    matches!(
        host_kind_from_exe(exe_path),
        HostKind::StartExperience | HostKind::ShellExperience
    )
}

fn is_start_menu_process(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: querying the PID of a live window supplied by the OS.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 {
        return false;
    }
    host_kind_for_pid(pid) == HostKind::StartExperience
}

fn is_search_menu_process(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: querying the PID of a live window supplied by the OS.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid != 0 && host_kind_for_pid(pid) == HostKind::SearchHost
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    // SAFETY: reading one DWORD from a live window.
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    hr == 0 && cloaked != 0
}

fn is_on_screen(hwnd: HWND) -> bool {
    // SAFETY: visibility query and DWM attribute read on a live window.
    unsafe { IsWindowVisible(hwnd) != 0 && !is_cloaked(hwnd) }
}

struct EnumContext {
    windows: Vec<usize>,
    pid: Option<u32>,
    dismissed: DismissedWindows,
    include_cloaked: bool,
}

/// Enumerates Start host windows. The strict form (`include_cloaked = false`)
/// is used by the CLOAKED hook to decide whether another *visible* Start window
/// keeps the flyout open; the live form includes cloaked-but-live windows and
/// excludes the one an actual CLOAKED event dismissed. No minimum rect is
/// applied: Win10 emits uncloak events with a tiny rect during animation.
fn find_start_windows_with(
    pid: Option<u32>,
    include_cloaked: bool,
    dismissed: DismissedWindows,
) -> Vec<usize> {
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> i32 {
        unsafe {
            // SAFETY: `lparam` points at a context alive for the synchronous enumeration.
            let context = &mut *(lparam as *mut EnumContext);
            if let Some(expected) = context.pid {
                let mut window_pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut window_pid);
                if window_pid != expected {
                    return 1;
                }
            }
            let visible = IsWindowVisible(hwnd) != 0;
            if window_counts_as_open(
                hwnd as usize,
                context.dismissed,
                IsWindow(hwnd) != 0,
                visible,
                is_cloaked(hwnd),
                context.include_cloaked,
                is_start_menu_process(hwnd),
            ) {
                context.windows.push(hwnd as usize);
            }
            1
        }
    }

    let mut context = EnumContext {
        windows: Vec::new(),
        pid,
        dismissed,
        include_cloaked,
    };
    // SAFETY: synchronous enumeration with an owned, live context.
    unsafe {
        EnumWindows(Some(visit), (&mut context as *mut EnumContext) as LPARAM);
    }
    context.windows
}

/// Strict, on-screen-only enumeration used by the CLOAKED hook.
fn find_visible_start_windows(pid: Option<u32>) -> Vec<usize> {
    find_start_windows_with(pid, false, DismissedWindows::NONE)
}

/// Live query across all host processes: cloaked-but-live Start windows count
/// as open (Alt+Tab), while a genuinely dismissed handle does not.
pub fn find_start_menu_windows() -> Vec<usize> {
    let dismissed = STATE
        .lock()
        .map(|state| state.closed_windows)
        .unwrap_or(DismissedWindows::NONE);
    find_start_windows_with(None, true, dismissed)
}

/// Checks only the cached Start handle, no `EnumWindows`, so dock activation
/// can refresh the toggle state without a live scan on the UI thread.
fn cached_start_is_open() -> bool {
    let (hwnd, dismissed) = STATE
        .lock()
        .map(|state| (state.start_window, state.closed_windows))
        .unwrap_or((0, DismissedWindows::NONE));
    if hwnd == 0 {
        return false;
    }
    // SAFETY: revalidate the cached handle before using it as an open signal.
    let alive = unsafe { IsWindow(hwnd as HWND) != 0 };
    let visible = unsafe { IsWindowVisible(hwnd as HWND) != 0 };
    window_counts_as_open(
        hwnd,
        dismissed,
        alive,
        visible,
        is_cloaked(hwnd as HWND),
        true,
        is_start_menu_process(hwnd as HWND),
    )
}

// ---------------------------------------------------------------------------
// State transitions and public API.
// ---------------------------------------------------------------------------

fn mark_open() -> bool {
    let mut transitioned = false;
    if let Ok(mut state) = STATE.lock() {
        transitioned = !state.is_open;
        let (is_open, closed_at) = opened_state();
        state.is_open = is_open;
        state.closed_at = closed_at;
        // The same HWND is alive but cloaked after a genuine close; an
        // UNCLOAKED event is the only signal that clears that exclusion.
        state.closed_windows = DismissedWindows::NONE;
    }
    transitioned
}

/// Cloak is authoritative and always refreshes the dismissal timestamp, even
/// when the cached state was already closed. The CLOAKED hook uses
/// `cloak_transition_with` so it can clear the shell anchor in the same step.
pub fn mark_closed() {
    if let Ok(mut state) = STATE.lock() {
        let (is_open, closed_at) = cloak_transition(Instant::now(), false);
        state.is_open = is_open;
        state.closed_at = closed_at;
    }
}

/// Suppression window (ms) after a genuine Start-menu cloak dismissal during
/// which a late `WM_APP_WINKEY_REVEAL` (from pressing Win a second time to
/// close Start) must not re-arm a fresh grace flash over a fullscreen app.
pub(crate) const WIN_KEY_CLOSE_SUPPRESS_MS: u64 = 250;

/// Pure check: true when Start was dismissed via a real cloak within `window_ms`
/// of `now`. Used to break the cross-hook race between `EVENT_OBJECT_CLOAKED`
/// and a closing `Win` keyup.
#[must_use]
pub(crate) fn closed_within(closed_at: Option<Instant>, now: Instant, window_ms: u64) -> bool {
    closed_at.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(window_ms))
}

/// True when Start just dismissed via a real cloak within
/// `WIN_KEY_CLOSE_SUPPRESS_MS`.
#[must_use]
pub fn closed_recently(now: Instant) -> bool {
    let closed_at = STATE.lock().ok().and_then(|state| state.closed_at);
    closed_within(closed_at, now, WIN_KEY_CLOSE_SUPPRESS_MS)
}

/// Edge-triggered notification policy for `on_state_changed`:
/// - fires on every genuine open/close transition (`was_open != is_open`), and
/// - fires while open when a distinct non-zero Start HWND replaces the previous
///   handle (so a real Start window on Monitor 2 still wakes its dock if an
///   auxiliary CoreWindow uncloaked first).
///
/// Repeated open/close events with no state or handle change are suppressed.
#[must_use]
pub(crate) const fn should_notify_state_changed(
    was_open: bool,
    is_open: bool,
    previous_hwnd: usize,
    next_hwnd: usize,
) -> bool {
    if was_open != is_open {
        return true;
    }
    is_open && next_hwnd != 0 && next_hwnd != previous_hwnd
}

/// Records a verified close for `hwnd` from `close_start`, clearing the cached
/// open flag and excluding that cloaked handle from live open checks so the
/// Start button cannot remain stuck thinking Start is still open.
pub fn mark_closed_window(hwnd: usize) {
    clear_open_notification();
    clear_pressed_origin();
    let mut was_open = false;
    if let Ok(mut state) = STATE.lock() {
        was_open = state.is_open;
        state.is_open = false;
        state.closed_at = Some(Instant::now());
        state.closed_windows.insert(hwnd);
    }
    if should_notify_state_changed(was_open, false, 0, 0) {
        notify_state_changed(false, 0);
    }
}

/// Foreground moved away from Start: clear the cached flag only. No grace stamp
/// is created here, so a later press is not mistaken for a reopen. Returns
/// `true` when the cached open state actually transitioned `true -> false`.
fn mark_foreground_inactive() -> bool {
    let mut transitioned = false;
    if let Ok(mut state) = STATE.lock() {
        transitioned = state.is_open;
        let (is_open, closed_at) = foreground_closed_state(state.closed_at);
        state.is_open = is_open;
        state.closed_at = closed_at;
    }
    transitioned
}

/// Pure guard preventing an empty-rect `(0, 0, 0, 0)` auxiliary
/// `StartMenuExperienceHost` CoreWindow that uncloaks *after* the real Start
/// window from overwriting the cached `start_window` handle and losing
/// multi-monitor scoping.
#[must_use]
pub(crate) const fn should_replace_start_window(
    was_open: bool,
    current_has_rect: bool,
    next_has_rect: bool,
) -> bool {
    !(was_open && current_has_rect && !next_has_rect)
}

fn window_has_non_empty_rect(hwnd: usize) -> bool {
    if hwnd == 0 {
        return false;
    }
    let handle = hwnd as HWND;
    // SAFETY: read-only Win32 queries on a shell window handle.
    unsafe {
        if IsWindow(handle) == 0 {
            return false;
        }
        let mut rc: RECT = std::mem::zeroed();
        GetWindowRect(handle, &mut rc) != 0 && rc.right > rc.left && rc.bottom > rc.top
    }
}

/// Records `hwnd` as the active Start window unless Start is already open with
/// a live non-empty window and `hwnd` is a zero-sized auxiliary CoreWindow.
/// Returns `(previous_hwnd, effective_active_hwnd)`.
fn remember_start_window(hwnd: HWND) -> (usize, usize) {
    let next = hwnd as usize;
    let next_has_rect = window_has_non_empty_rect(next);
    if let Ok(mut state) = STATE.lock() {
        let prev = state.start_window;
        let current_has_rect = prev != 0 && prev != next && window_has_non_empty_rect(prev);
        if should_replace_start_window(state.is_open, current_has_rect, next_has_rect) {
            state.start_window = next;
            (prev, next)
        } else {
            (prev, prev)
        }
    } else {
        (0, next)
    }
}

/// Registers the callback fired on UNCLOAKED (used to reposition the flyout).
/// The second argument is the dock HWND that owned the clicked Start button, so
/// the anchor can be selected from the right dock on multi-monitor setups.
pub fn on_opened(cb: fn(usize, usize) -> bool) {
    if let Ok(mut callback) = ON_OPENED.lock() {
        *callback = Some(cb);
    }
}

/// Registers the callback fired when the cached Start-menu open state changes:
/// `(true, Start HWND)` on a fresh open, `(false, 0)` on a genuine close. Used
/// by the dock to wake hidden docks immediately on Start open/close ,
/// including when an elevated fullscreen app's UIPI block keeps the low-level
/// keyboard hook from ever delivering the Win tap.
pub fn on_state_changed(cb: fn(bool, usize)) {
    if let Ok(mut callback) = ON_STATE_CHANGED.lock() {
        *callback = Some(cb);
    }
}

/// Fires the registered state-change subscriber. Runs inside `catch_unwind` so
/// a panicking callback can never unwind across the WinEvent boundary.
fn notify_state_changed(open: bool, hwnd: usize) {
    let callback = ON_STATE_CHANGED.lock().ok().and_then(|slot| *slot);
    if let Some(cb) = callback {
        // Never unwind across the WinEvent boundary.
        let _ = catch_unwind(|| cb(open, hwnd));
    }
}

/// Coalesce the two open signals until a genuine dismissal resets the session.
#[must_use]
fn should_notify_opened(last: &mut Option<usize>, hwnd: usize) -> bool {
    if *last == Some(hwnd) {
        return false;
    }
    *last = Some(hwnd);
    true
}

fn clear_open_notification() {
    if let Ok(mut last) = LAST_OPENED_NOTIFY.lock() {
        *last = None;
    }
}

pub fn clear_pressed_origin() {
    if let Ok(mut origin) = PRESSED_ORIGIN.lock() {
        *origin = (0, (0, 0, 0, 0));
    }
}

fn notify_opened(hwnd: usize) {
    let allowed = LAST_OPENED_NOTIFY
        .lock()
        .map(|mut last| should_notify_opened(&mut last, hwnd))
        .unwrap_or(false);
    if !allowed {
        return;
    }
    let (dock_hwnd, _) = pressed_start_anchor();
    let callback = ON_OPENED.lock().ok().and_then(|slot| *slot);
    let scheduled = callback.is_some_and(|cb| {
        // Never unwind across the WinEvent boundary.
        catch_unwind(|| cb(hwnd, dock_hwnd)).unwrap_or(false)
    });
    if !scheduled {
        // If the dock has not published its anchor yet, let the other open
        // signal retry instead of permanently deduplicating a failed request.
        clear_open_notification();
    }
    // Keep PRESSED_ORIGIN alive for the press gesture window (and until cloak
    // or reset) so an auxiliary StartMenuExperienceHost window uncloaking
    // first cannot wipe the clicked button anchor before the real CoreWindow
    // arrives.
}

unsafe extern "system" fn on_cloak_event(
    _hook: HANDLE,
    event_type: u32,
    hwnd: HWND,
    object_id: i32,
    _child_id: i32,
    _thread: u32,
    _time: u32,
) {
    unsafe {
        if object_id != OBJID_WINDOW || hwnd.is_null() {
            return;
        }
        if is_search_menu_process(hwnd) {
            if event_type == EVENT_OBJECT_UNCLOAKED {
                if let Ok(mut state) = SEARCH_STATE.lock()
                    && (state.input_host == 0 || state.input_host == hwnd as usize)
                {
                    state.is_open = true;
                    state.closed_at = None;
                    state.window = hwnd as usize;
                }
            } else if event_type == EVENT_OBJECT_CLOAKED
                && let Ok(mut state) = SEARCH_STATE.lock()
                && state.window == hwnd as usize
            {
                state.is_open = false;
                state.closed_at = Some(Instant::now());
            }
            return;
        }
        if !is_start_menu_process(hwnd) {
            return;
        }
        if event_type == EVENT_OBJECT_UNCLOAKED {
            // Win10 animates from a tiny rect: accept the event on process
            // identity alone instead of discarding it via a rect>100 filter.
            let (prev_hwnd, active_hwnd) = remember_start_window(hwnd);
            notify_opened(hwnd as usize);
            // Notify on a fresh open (false -> true) or when a distinct Start
            // HWND replaces an earlier auxiliary window while open.
            let was_open = !mark_open();
            if should_notify_state_changed(was_open, true, prev_hwnd, active_hwnd) {
                notify_state_changed(true, active_hwnd);
            }
            return;
        }
        if event_type == EVENT_OBJECT_CLOAKED {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let others = find_visible_start_windows(Some(pid));
            let other = others
                .iter()
                .find(|&&candidate| candidate != hwnd as usize)
                .copied();
            // A real cloak clears the shell's anchored flag now; the worker
            // liveness monitor is only a fallback. A second visible Start
            // window means the flyout is still open and must stay anchored.
            let (is_open, closed_at) =
                cloak_transition_with(Instant::now(), other.is_some(), || {
                    opentaskbar_shell::flyout_reposition::mark_closed()
                });
            let (prev_hwnd, next_hwnd) = if let Some(other_hwnd) = other {
                remember_start_window(other_hwnd as HWND)
            } else {
                clear_open_notification();
                clear_pressed_origin();
                (start_window(), 0)
            };
            let mut was_open = false;
            if let Ok(mut state) = STATE.lock() {
                was_open = state.is_open;
                state.is_open = is_open;
                state.closed_at = closed_at;
                // Exclude this cloaked handle from live open checks until it
                // uncloaks again, so a real dismissal still toggles correctly.
                // Do not clear earlier dismissals here: all hosts of one close
                // cloak in sequence, so a sibling may still be visible when the
                // first handle arrives. A real reopen clears the set on UNCLOAK.
                state.closed_windows.insert(hwnd as usize);
            }
            let effective_next = if is_open { next_hwnd } else { 0 };
            if should_notify_state_changed(was_open, is_open, prev_hwnd, effective_next) {
                notify_state_changed(is_open, effective_next);
            }
        }
    }
}

unsafe extern "system" fn on_foreground_event(
    _hook: HANDLE,
    event_type: u32,
    hwnd: HWND,
    object_id: i32,
    _child_id: i32,
    _thread: u32,
    _time: u32,
) {
    if event_type != EVENT_SYSTEM_FOREGROUND || object_id != OBJID_WINDOW || hwnd.is_null() {
        return;
    }
    // WinEvent delivery is asynchronous. Do not transfer a newer keyboard
    // session back to an old host, or release it for an owned input popup.
    // SAFETY: read-only USER queries, outside the state lock.
    let (foreground, root) = unsafe { (GetForegroundWindow(), GetAncestor(hwnd, GA_ROOTOWNER)) };
    let search = foreground == hwnd && is_search_menu_process(hwnd) && is_on_screen(hwnd);
    if foreground == hwnd
        && let Ok(mut state) = SEARCH_STATE.lock()
    {
        if search {
            state.is_open = true;
            state.closed_at = None;
            state.window = hwnd as usize;
            state.input_host = hwnd as usize;
        } else if state.input_host != 0 && root as usize != state.input_host {
            // End the binding on focus transfer. A later native Win+S must
            // never inherit the last dock's requested display.
            state.input_host = 0;
            state.owner = 0;
            state.is_open = false;
        }
    }
    if let Some(notify) = ON_FOREGROUND.get() {
        notify();
    }
    let is_start = is_start_menu_process(hwnd) && is_on_screen(hwnd);
    if is_start {
        let (prev_hwnd, active_hwnd) = remember_start_window(hwnd);
        // Some shell builds show Start without a matching uncloak event.
        // The same session gate prevents a later uncloak cancelling this work.
        notify_opened(hwnd as usize);
        let was_open = !mark_open();
        if should_notify_state_changed(was_open, true, prev_hwnd, active_hwnd) {
            notify_state_changed(true, active_hwnd);
        }
    } else {
        on_foreground_changed(false);
    }
}

fn install_hook_handle(min: u32, max: u32, callback: WinEventProc, slot: &AtomicIsize) -> bool {
    if slot.load(Ordering::SeqCst) != 0 {
        return true;
    }
    // SAFETY: out-of-context hook with a callback whose body never panics.
    let hook = unsafe {
        SetWinEventHook(
            min,
            max,
            std::ptr::null_mut(),
            Some(callback),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if !hook.is_null() {
        slot.store(hook as isize, Ordering::SeqCst);
        true
    } else {
        false
    }
}

/// Starts following cloak and foreground events. Call on the UI thread once
/// its message loop runs. Idempotent.
pub fn install_hook() {
    let _guard = INSTALL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cloak_ok = install_hook_handle(
        EVENT_OBJECT_CLOAKED,
        EVENT_OBJECT_UNCLOAKED,
        on_cloak_event,
        &CLOAK_HOOK,
    );
    let foreground_ok = install_hook_handle(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        on_foreground_event,
        &FOREGROUND_HOOK,
    );
    match (cloak_ok, foreground_ok) {
        (true, true) => log::info("Start menu cloak and foreground hooks installed."),
        (cloak, foreground) => log::warn(format!(
            "Start menu WinEvent hooks partially or fully unavailable (cloak={cloak}, foreground={foreground})."
        )),
    }
}

fn unhook(slot: &AtomicIsize) {
    let hook = slot.swap(0, Ordering::SeqCst);
    if hook == 0 {
        return;
    }
    // SAFETY: the handle was created by `install_hook` and is removed once.
    unsafe {
        UnhookWinEvent(hook as HANDLE);
    }
}

/// Removes both hooks. Safe to call even when `install_hook` was never used.
pub fn uninstall_hook() {
    let _guard = INSTALL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    unhook(&CLOAK_HOOK);
    unhook(&FOREGROUND_HOOK);
}

/// Cached state used by auto-hide and the Start button toggle.
pub fn is_open() -> bool {
    STATE.lock().is_ok_and(|state| state.is_open)
}

/// Live query: alias of `is_start_menu_open_now()`.
pub fn is_open_now() -> bool {
    is_start_menu_open_now()
}

/// Refreshes the cached state when the foreground window changes. A Start
/// foreground means the menu is open; losing focus does *not* mean it closed:
/// Alt+Tab and Task View leave the flyout open beneath the switcher. Validate
/// the cached window before flipping the flag, and never stamp `closed_at`
/// here: only a real CLOAKED event may create the dismissal grace window.
pub fn on_foreground_changed(is_start_menu: bool) {
    if is_start_menu {
        // A fresh open (false -> true) notifies the dock wake path; repeated
        // foreground events within an open session stay deduplicated.
        if mark_open() {
            notify_state_changed(true, start_window());
        }
    } else if !is_start_menu_open_now() {
        if mark_foreground_inactive() {
            notify_state_changed(false, 0);
        }
        clear_open_notification();
    }
}

/// Hook point for The dock activation handler (right-click / focus). Like a
/// foreground change, this is not a dismissal: it refreshes the cached flag
/// without producing a false "Start just closed" grace signal. It uses only
/// the cached HWND, no live `EnumWindows` scan on the UI thread.
pub fn on_dock_activated() {
    let (was_open, closed_at) = STATE
        .lock()
        .map(|state| (state.is_open, state.closed_at))
        .unwrap_or((false, None));
    let (is_open, closed_at) =
        refresh_without_enumeration(was_open && cached_start_is_open(), closed_at);
    if let Ok(mut state) = STATE.lock() {
        state.is_open = is_open;
        state.closed_at = closed_at;
    }
}

/// Snapshots the Start button press time so a click can attribute a cloak that
/// happens just before or just after the press to the same gesture.
pub fn note_press(now: Instant) {
    note_press_with_owner(now, 0, (0, 0, 0, 0));
}

/// Same as `note_press`, but also records the dock and the *resting* Start
/// button screen rect at press time. `on_opened` uses the owner to pick the
/// clicked dock; the rect keeps the flyout on the painted button cell.
pub fn note_press_with_owner(now: Instant, dock_hwnd: usize, button_anchor: (i32, i32, i32, i32)) {
    if let Ok(mut state) = STATE.lock() {
        state.pressed_at = Some(now);
    }
    if let Ok(mut origin) = PRESSED_ORIGIN.lock() {
        *origin = (dock_hwnd, button_anchor);
    }
}

/// `(dock hwnd, clicked Start button screen rect)` captured at the last press.
/// Anchors are only meaningful while a Start press is in flight; callers must
/// validate the rect before using it.
pub fn pressed_start_anchor() -> (usize, (i32, i32, i32, i32)) {
    let now = Instant::now();
    let pressed_at = STATE.lock().ok().and_then(|state| state.pressed_at);
    if !press_origin_is_fresh(pressed_at, now) {
        return (0, (0, 0, 0, 0));
    }
    PRESSED_ORIGIN
        .lock()
        .map(|origin| *origin)
        .unwrap_or((0, (0, 0, 0, 0)))
}

fn press_origin_is_fresh(pressed_at: Option<Instant>, now: Instant) -> bool {
    pressed_at.is_some_and(|at| now.saturating_duration_since(at) <= PRESS_GESTURE_MAX)
}

/// Pure anchor choice for `on_opened`: a valid clicked-button rect always wins
/// over the registry rect (they agree when both come from the resting layout).
/// An invalid click rect (hidden button, stale geometry) falls back to the
/// registry entry for the owning dock.
#[must_use]
pub fn choose_start_anchor(
    clicked: (i32, i32, i32, i32),
    dock_anchor: (i32, i32, i32, i32),
) -> (i32, i32, i32, i32) {
    if clicked.2 > clicked.0 && clicked.3 > clicked.1 {
        clicked
    } else {
        dock_anchor
    }
}

/// True when a Start button press should close rather than reopen the menu.
pub fn was_open_at_press(now: Instant) -> bool {
    let (is_open, closed_at, pressed_at) = STATE
        .lock()
        .map(|state| (state.is_open, state.closed_at, state.pressed_at))
        .unwrap_or((false, None, None));
    let press = resolve_press_at(pressed_at, now);
    was_open_at_press_impl(is_open, is_open_now(), closed_at, press)
}

/// Back-compatible form of the `WasOpenAtPress(openNow, pressTimestamp)`
/// API, kept for callers that already supply a live open query.
pub fn was_open_at_press_with(open_now: bool, press: Instant) -> bool {
    let (is_open, closed_at) = STATE
        .lock()
        .map(|state| (state.is_open, state.closed_at))
        .unwrap_or((false, None));
    was_open_at_press_impl(is_open, open_now, closed_at, press)
}

fn reset_inner(state: &mut Inner) {
    state.is_open = false;
    state.closed_at = None;
    state.pressed_at = None;
    // A stale HWND must not be fed to close_start on the next toggle.
    state.start_window = 0;
    state.closed_windows = DismissedWindows::NONE;
}

pub fn reset() {
    if let Ok(mut state) = STATE.lock() {
        reset_inner(&mut state);
    }
    // A Win-key open has no dock press; do not reuse a stale clicked-dock
    // anchor from an earlier gesture.
    clear_pressed_origin();
    clear_open_notification();
}

/// Last known Start window handle (0 when none has been observed).
pub fn start_window() -> usize {
    STATE.lock().map(|state| state.start_window).unwrap_or(0)
}

/// Cached open state for the native Windows Search flyout.
pub fn search_is_open() -> bool {
    SEARCH_STATE.lock().is_ok_and(|state| state.is_open)
}

/// Snapshots the Search button press time so a cloak triggered by clicking the
/// dock is attributed to the dismiss gesture rather than reopening Search.
pub fn note_search_press(now: Instant) {
    if let Ok(mut state) = SEARCH_STATE.lock() {
        state.pressed_at = Some(now);
    }
}

/// True when a Search button press should close rather than reopen Search.
pub fn search_was_open_at_press(now: Instant) -> bool {
    let (is_open, closed_at, pressed_at) = SEARCH_STATE
        .lock()
        .map(|state| (state.is_open, state.closed_at, state.pressed_at))
        .unwrap_or((false, None, None));
    let press = resolve_press_at(pressed_at, now);
    let open_now = opentaskbar_shell::flyout_reposition::find_search_window().is_some();
    was_open_at_press_impl(is_open, open_now, closed_at, press)
}

/// Last known Search window handle (0 when none has been observed).
pub fn search_window() -> usize {
    SEARCH_STATE.lock().map(|state| state.window).unwrap_or(0)
}

/// The native text field and IME belong to Windows. Keep just the dock
/// that requested this session and the host receiving keyboard input.
pub fn bind_search_owner(owner: usize) {
    if let Ok(mut state) = SEARCH_STATE.lock() {
        state.owner = owner;
    }
}

pub fn search_host_for(owner: usize) -> Option<usize> {
    let state = SEARCH_STATE.lock().ok()?;
    (state.owner == owner && state.is_open && state.input_host != 0).then_some(state.input_host)
}

pub fn reset_search() {
    if let Ok(mut state) = SEARCH_STATE.lock() {
        state.owner = 0;
        state.input_host = 0;
        state.is_open = false;
        state.closed_at = None;
        state.pressed_at = None;
        state.window = 0;
    }
}

/// True while the Start menu is still logically open. A cloaked-but-live host
/// window counts as open (Alt+Tab hides the flyout without dismissing it), but
/// a window explicitly dismissed by a CLOAKED event does not. The foreground
/// and cached-window checks run first; the full enumeration is only a fallback
/// for a Start window we have not seen yet.
pub fn is_start_menu_open_now() -> bool {
    // SAFETY: foreground window query.
    let foreground = unsafe { GetForegroundWindow() };
    if !foreground.is_null() && is_start_menu_process(foreground) && is_on_screen(foreground) {
        remember_start_window(foreground);
        return true;
    }
    if cached_start_is_open() {
        return true;
    }
    let windows = find_start_menu_windows();
    if let Some(&first) = windows.first() {
        remember_start_window(first as HWND);
    }
    !windows.is_empty()
}

#[cfg(test)]
#[path = "../tests/unit/start_menu_state_tests.rs"]
mod tests;
