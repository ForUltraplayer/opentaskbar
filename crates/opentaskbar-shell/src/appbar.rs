//! Single choke point for every `SHAppBarMessage` call made by the replacement
//! session.
//!
//! `SHAppBarMessage` has no timeout parameter and blocks while Explorer processes
//! the request. Before each call we probe Explorer's validated `Shell_TrayWnd`
//! with `SendMessageTimeout` (250 ms) so a hung or restarting Explorer is
//! detected instead of freezing the UI dispatcher for the shell's ~4 s timeout.
//! Sent-message reentrancy (`ABN_POSCHANGED` arriving while a call is still on
//! the stack) is fenced with `NotificationsSuspended()`. The Rust dock does not
//! register an AppBar callback WndProc (reconcile is driven by WinEvent hooks),
//! so the gate is a defensive guard for any future callback handler, not a
//! currently wired `ABN_*` dispatcher.
#![allow(clippy::undocumented_unsafe_blocks)] // legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect,
};
use windows_sys::Win32::UI::Shell::{APPBARDATA, SHAppBarMessage};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW,
};

use opentaskbar_core::log;

use crate::native_tray;

pub const ABM_NEW: u32 = 0;
pub const ABM_REMOVE: u32 = 1;
pub const ABM_QUERYPOS: u32 = 2;
pub const ABM_SETPOS: u32 = 3;
pub const ABM_GETSTATE: u32 = 4;
pub const ABM_GETTASKBARPOS: u32 = 5;
pub const ABM_SETSTATE: u32 = 10;

/// `ABE_*` values are 0/1/2/3 — never the bogus 0x40/0x42 flags an older
/// secondary-shelf caller used for side docks.
pub const ABE_LEFT: u32 = 0;
pub const ABE_TOP: u32 = 1;
pub const ABE_RIGHT: u32 = 2;
pub const ABE_BOTTOM: u32 = 3;
pub const SUPPORTED_STATE_MASK: u32 = 0x03;

const WM_NULL: u32 = 0;
const EXPLORER_PROBE_TIMEOUT_MS: u32 = 250;
/// Bounded timeout when asking the live-tray spy thread to drop behind Explorer.
const SPY_YIELD_TIMEOUT_MS: u32 = 200;
/// Private window message handled by the live-tray spy window on its owning
/// thread (`WM_USER + 0x73`) to move between `HWND_BOTTOM` and `HWND_TOPMOST`
/// without cross-thread synchronous `SetWindowPos` deadlocks.
pub const WM_SHELL_TRAY_SPY_YIELD: u32 = 0x0400 + 0x73;

/// Normalizes an edge value to the real `ABE_*` range. Callers that still pass
/// 0x40/0x42 get ABE_LEFT/ABE_RIGHT instead of an invalid shell edge.
#[must_use]
pub const fn abe_edge(edge: u32) -> u32 {
    edge & 0x03
}

/// Pins a shell-resolved `QUERYPOS` rectangle to the requested monitor edge
/// while preserving the thickness Explorer granted, bounded by the requested
/// thickness. `ABM_QUERYPOS` may return a rectangle from a previous monitor
/// reservation during a display or primary-monitor transition. Keeping its
/// cross-axis coordinates in that case can apply `ABM_SETPOS` to the wrong
/// display and leave the visible Dock separated from the maximized work area.
/// Used between `QUERYPOS` and `SETPOS`.
#[must_use]
pub fn pin_rect_to_edge(mut rect: RECT, edge: u32, requested: RECT) -> RECT {
    let requested_width = (requested.right - requested.left).max(0);
    let requested_height = (requested.bottom - requested.top).max(0);
    let query_width = (rect.right - rect.left).max(0);
    let query_height = (rect.bottom - rect.top).max(0);
    let width = query_width.min(requested_width);
    let height = query_height.min(requested_height);
    // Preserve the shell's clipping by other AppBars when it overlaps this
    // monitor, and discard stale cross-axis coordinates from another display.
    let (left, right) = if rect.right > requested.left && rect.left < requested.right {
        (
            rect.left.max(requested.left),
            rect.right.min(requested.right),
        )
    } else {
        (requested.left, requested.right)
    };
    let (top, bottom) = if rect.bottom > requested.top && rect.top < requested.bottom {
        (
            rect.top.max(requested.top),
            rect.bottom.min(requested.bottom),
        )
    } else {
        (requested.top, requested.bottom)
    };
    match abe_edge(edge) {
        ABE_LEFT => {
            rect.left = requested.left;
            rect.right = requested.left + width;
            rect.top = top;
            rect.bottom = bottom;
        }
        ABE_RIGHT => {
            rect.left = requested.right - width;
            rect.right = requested.right;
            rect.top = top;
            rect.bottom = bottom;
        }
        ABE_TOP => {
            let top = if rect.top >= requested.top && rect.top < requested.bottom {
                rect.top
            } else {
                requested.top
            };
            rect.bottom = (top + height).min(requested.bottom);
            rect.top = top;
            rect.left = left;
            rect.right = right;
        }
        ABE_BOTTOM => {
            let bottom = if rect.bottom > requested.top && rect.bottom <= requested.bottom {
                rect.bottom
            } else {
                requested.bottom
            };
            rect.top = (bottom - height).max(requested.top);
            rect.bottom = bottom;
            rect.left = left;
            rect.right = right;
        }
        _ => {}
    }
    rect
}

/// Computes the exact extra bottom AppBar rectangle needed so the combined
/// bottom reservation (Explorer's hidden native taskbar or any 2 px auto-hide
/// activation strip plus this AppBar) ends at `requested.top`, never stacking
/// a duplicate strip above an already-reserved bottom edge.
///
/// Returns `None` when existing bottom reservations already reach or exceed
/// `requested.top`, meaning no extra AppBar thickness is required.
#[must_use]
pub const fn bottom_delta_rect(query_rc: RECT, requested: RECT) -> Option<RECT> {
    let bottom = if query_rc.bottom < requested.bottom {
        query_rc.bottom
    } else {
        requested.bottom
    };
    if bottom <= requested.top {
        return None;
    }
    Some(RECT {
        left: requested.left,
        top: requested.top,
        right: requested.right,
        bottom,
    })
}

static NOTIFICATION_GATE: AtomicU32 = AtomicU32::new(0);
static SHELL_TRAY_SPY_HWND: AtomicUsize = AtomicUsize::new(0);
static SPY_YIELD_DEPTH: AtomicU32 = AtomicU32::new(0);

/// True while at least one `SHAppBarMessage` call wants the live-tray spy
/// window lowered behind Explorer's real `Shell_TrayWnd`.
#[must_use]
pub fn is_spy_yielded() -> bool {
    SPY_YIELD_DEPTH.load(Ordering::Acquire) != 0
}

/// Registers (or clears with `0`) the community `live_tray` forwarding spy
/// window so [`send`] can temporarily lower it behind Explorer's real
/// `Shell_TrayWnd` while `SHAppBarMessage` runs.
///
/// `SHAppBarMessage` resolves `FindWindowW("Shell_TrayWnd", NULL)` and
/// allocates `SHAllocShared` handles for that window's PID. When our hidden
/// spy sits above Explorer in Z-order, `SHAppBarMessage` targets OpenTaskbar's
/// PID instead of Explorer's, causing `ABM_QUERYPOS`/`ABM_SETPOS` to fail to
/// transfer `APPBARDATA` and leaving the desktop work area unreserved.
pub fn set_shell_tray_spy_hwnd(hwnd: usize) {
    SHELL_TRAY_SPY_HWND.store(hwnd, Ordering::Release);
}

struct SpyYieldGuard {
    hwnd: usize,
}

impl SpyYieldGuard {
    fn enter() -> Self {
        let prev = SPY_YIELD_DEPTH.fetch_add(1, Ordering::AcqRel);
        let hwnd = SHELL_TRAY_SPY_HWND.load(Ordering::Acquire);
        if prev == 0 && hwnd != 0 {
            // SAFETY: `hwnd` is our own hidden live-tray spy window registered
            // via `set_shell_tray_spy_hwnd`. Asking its owning thread to move
            // itself to `HWND_BOTTOM` via a bounded `SendMessageTimeoutW` avoids
            // the unbounded cross-thread `SetWindowPos` deadlock when the spy
            // thread is simultaneously forwarding `WM_COPYDATA` to Explorer.
            unsafe {
                SendMessageTimeoutW(
                    hwnd as HWND,
                    WM_SHELL_TRAY_SPY_YIELD,
                    1,
                    0,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    SPY_YIELD_TIMEOUT_MS,
                    std::ptr::null_mut(),
                );
            }
        }
        Self { hwnd }
    }
}

impl Drop for SpyYieldGuard {
    fn drop(&mut self) {
        let prev = SPY_YIELD_DEPTH.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 && self.hwnd != 0 && SHELL_TRAY_SPY_HWND.load(Ordering::Acquire) == self.hwnd {
            // SAFETY: asynchronously asks our hidden spy window to restore its
            // Z-order once no `SHAppBarMessage` calls remain active. The spy
            // handler checks `is_spy_yielded()` as ground truth, so even if a
            // new `enter()` races ahead of this posted message, the window stays
            // lowered until every active guard drops.
            unsafe {
                PostMessageW(self.hwnd as HWND, WM_SHELL_TRAY_SPY_YIELD, 0, 0);
            }
        }
    }
}

/// True while an AppBar call is in flight. A future callback WndProc should
/// check this and defer `ABN_*` work instead of handling it inline.
pub fn notifications_suspended() -> bool {
    NOTIFICATION_GATE.load(Ordering::SeqCst) != 0
}

/// Defer inline `ABN_*` handling for the lifetime of an AppBar call. Windows
/// dispatches sent messages while a thread waits for a `SendMessage` reply, so
/// a callback can reenter our window procedure before `SHAppBarMessage` returns.
#[must_use]
pub struct NotificationScope;

impl NotificationScope {
    pub fn suspend() -> Self {
        NOTIFICATION_GATE.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for NotificationScope {
    fn drop(&mut self) {
        NOTIFICATION_GATE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Creates a correctly sized `APPBARDATA` for a given window.
pub fn create_data(hwnd: usize) -> APPBARDATA {
    let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.hWnd = hwnd as HWND;
    data
}

/// Bounded (250 ms) liveness probe of a validated Explorer taskbar window.
fn responds(taskbar: native_tray::TaskbarLease) -> bool {
    // SAFETY: a validated live Explorer window; the probe is bounded and read-only.
    let probe = unsafe {
        SendMessageTimeoutW(
            taskbar.hwnd as HWND,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG,
            EXPLORER_PROBE_TIMEOUT_MS,
            std::ptr::null_mut(),
        )
    };
    probe != 0
}

/// True when Explorer's real taskbar exists and answers the same probe that
/// gates every AppBar message, i.e. an AppBar takeover can be attempted now.
pub fn is_explorer_taskbar_ready() -> bool {
    native_tray::try_acquire().is_some_and(responds)
}

/// Sends an AppBar message with a hung-Explorer probe, bounded telemetry and
/// reentrancy suppression. Returns 0 when no real Explorer taskbar exists or
/// when it failed to answer the 250 ms probe.
pub fn send(message: u32, data: &mut APPBARDATA, reason: &str) -> usize {
    send_inner(message, data, reason).unwrap_or(0)
}

/// [`send`] variant that distinguishes "Explorer never answered" (`None`) from
/// a delivered call whose legitimate result is 0. `ABM_GETSTATE` can return 3
/// bits, and probe failure also yields 0 — collapsing the two made a failed
/// probe look exactly like state 0 ("not auto-hidden") and verified a restore
/// that never happened.
fn send_inner(message: u32, data: &mut APPBARDATA, reason: &str) -> Option<usize> {
    let Some(taskbar) = native_tray::try_acquire() else {
        log::event(
            "AppBarSkipped",
            &[
                ("reason", reason.to_owned()),
                ("message", message.to_string()),
                ("hwnd", format!("{:#x}", data.hWnd as usize)),
                ("cause", "no-taskbar".to_owned()),
            ],
        );
        return None;
    };

    if !responds(taskbar) {
        log::event(
            "AppBarSkipped",
            &[
                ("reason", reason.to_owned()),
                ("message", message.to_string()),
                ("hwnd", format!("{:#x}", data.hWnd as usize)),
                ("cause", "explorer-hung".to_owned()),
                ("pid", taskbar.pid.to_string()),
            ],
        );
        return None;
    }

    let sequence = log::next_sequence();
    let result = {
        let _scope = NotificationScope::suspend();
        let _spy_yield = SpyYieldGuard::enter();
        // SAFETY: properly sized `APPBARDATA`, sent on the caller's UI thread.
        unsafe { SHAppBarMessage(message, data) }
    };

    // APPBARDATA is packed: copy fields out by value so formatting never
    // forms a misaligned reference (E0793 on x86). `uEdge.to_string()` would
    // borrow the packed field; the copied local is what gets formatted.
    let u_edge = data.uEdge;
    if matches!(message, ABM_QUERYPOS | ABM_SETPOS) {
        let (rc_left, rc_top, rc_right, rc_bottom) =
            (data.rc.left, data.rc.top, data.rc.right, data.rc.bottom);
        log::event(
            "AppBarMessage",
            &[
                ("seq", sequence.to_string()),
                ("reason", reason.to_owned()),
                ("message", message.to_string()),
                ("hwnd", format!("{:#x}", data.hWnd as usize)),
                ("edge", u_edge.to_string()),
                ("result", result.to_string()),
                ("pid", taskbar.pid.to_string()),
                ("rc", format!("{rc_left},{rc_top},{rc_right},{rc_bottom}")),
            ],
        );
    } else {
        log::event(
            "AppBarMessage",
            &[
                ("seq", sequence.to_string()),
                ("reason", reason.to_owned()),
                ("message", message.to_string()),
                ("hwnd", format!("{:#x}", data.hWnd as usize)),
                ("edge", u_edge.to_string()),
                ("result", result.to_string()),
                ("pid", taskbar.pid.to_string()),
            ],
        );
    }
    Some(result)
}

pub fn get_state(reason: &str) -> u32 {
    try_get_state(reason).unwrap_or(0)
}

/// `ABM_GETSTATE` that keeps probe failure distinct from a real state of 0:
/// `None` means no validated Explorer taskbar answered, so no state was
/// observed at all.
pub fn try_get_state(reason: &str) -> Option<u32> {
    let mut data = create_data(0);
    send_inner(ABM_GETSTATE, &mut data, reason).map(|result| result as u32)
}

/// True when Explorer reports the requested state (only the two supported bits
/// are compared, matching `SetTaskbarState`'s `SupportedTaskbarState` mask).
#[must_use]
pub const fn state_matches(requested: u32, observed: u32) -> bool {
    (observed & SUPPORTED_STATE_MASK) == (requested & SUPPORTED_STATE_MASK)
}

/// Verification requires an *observed* state: a failed probe (`None`) never
/// verifies, not even against requested state 0, where the old
/// `get_state() == 0` fallback made a hung/absent Explorer vacuous proof that
/// the restore had already happened.
#[must_use]
pub const fn state_verified(requested: u32, observed: Option<u32>) -> bool {
    match observed {
        Some(observed) => state_matches(requested, observed),
        None => false,
    }
}

/// Publishes an AppBar state and verifies it with a fresh `ABM_GETSTATE`.
/// Skips the send when the observed state already matches, so our own
/// `ABN_STATECHANGE` cannot start a reconcile feedback loop.
pub fn set_and_verify_state(state: u32, reason: &str) -> bool {
    let state = state & SUPPORTED_STATE_MASK;
    if state_verified(state, try_get_state(&format!("{reason}/GetState"))) {
        return true;
    }
    let Some(taskbar) = native_tray::try_acquire() else {
        return false;
    };
    let mut data = create_data(taskbar.hwnd);
    data.lParam = state as isize;
    if send_inner(ABM_SETSTATE, &mut data, reason).is_none() {
        log::event(
            "AppBarStateVerified",
            &[
                ("reason", reason.to_owned()),
                ("state", state.to_string()),
                ("verified", false.to_string()),
            ],
        );
        return false;
    }
    let verified = state_verified(state, try_get_state(&format!("{reason}/Verify")));
    log::event(
        "AppBarStateVerified",
        &[
            ("reason", reason.to_owned()),
            ("state", state.to_string()),
            ("verified", verified.to_string()),
        ],
    );
    verified
}

fn log_reservation_rects(
    reason: &str,
    requested: RECT,
    queried: RECT,
    submitted: RECT,
    committed: Option<RECT>,
) {
    let coordinates = |rect: RECT| (rect.left, rect.top, rect.right, rect.bottom);
    log::debug(format!(
        "AppBarReservation reason={reason} requested={:?} queried={:?} submitted={:?} committed={:?}",
        coordinates(requested),
        coordinates(queried),
        coordinates(submitted),
        committed.map(coordinates),
    ));
}

/// Runs the two-step reservation protocol and returns the rectangle Explorer
/// actually assigned. `pin_edge = true` pins the QUERYPOS result to the
/// requested edge before SETPOS (the reference `PositionAdjustment` callback).
pub fn set_position(
    hwnd: usize,
    edge: u32,
    requested: RECT,
    pin_edge: bool,
    reason: &str,
) -> Option<RECT> {
    let edge = abe_edge(edge);
    let mut data = create_data(hwnd);
    data.uEdge = edge;
    data.rc = requested;
    if send(ABM_QUERYPOS, &mut data, &format!("{reason}/QUERYPOS")) == 0 {
        log::event(
            "AppBarQueryPosFailed",
            &[("reason", reason.to_owned()), ("edge", edge.to_string())],
        );
        return None;
    }
    let queried = data.rc;
    if pin_edge {
        data.rc = pin_rect_to_edge(data.rc, edge, requested);
    }
    let submitted = data.rc;
    let committed = send(ABM_SETPOS, &mut data, &format!("{reason}/SETPOS"));
    let assigned = (committed != 0).then_some(data.rc);
    log_reservation_rects(reason, requested, queried, submitted, assigned);
    assigned
}

/// Edge-pinning wrapper used for the secondary dock shelf and vertical docks.
pub fn set_position_pinned(hwnd: usize, edge: u32, requested: RECT, reason: &str) -> Option<RECT> {
    set_position(hwnd, edge, requested, true, reason)
}

/// Reserves only the delta above any existing bottom reservation (Explorer's
/// hidden taskbar or auto-hide slop) so the final work-area bottom lands at
/// `requested.top` without double-stacking on top of a hidden taskbar.
pub fn set_position_bottom_exact(hwnd: usize, requested: RECT, reason: &str) -> Option<RECT> {
    // QUERYPOS can return coordinates belonging to an old display during a
    // topology change. Its bottom edge is meaningful only on the requested
    // monitor; otherwise SETPOS could reserve a strip on the wrong display.
    // SAFETY: the input rect and output MONITORINFO are valid local values.
    let monitor = unsafe { MonitorFromRect(&raw const requested, MONITOR_DEFAULTTONULL) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &raw mut info) } == 0 {
        return None;
    }
    let mut data = create_data(hwnd);
    data.uEdge = ABE_BOTTOM;
    data.rc = requested;
    if send(ABM_QUERYPOS, &mut data, &format!("{reason}/QUERYPOS")) == 0 {
        log::event(
            "AppBarQueryPosFailed",
            &[
                ("reason", reason.to_owned()),
                ("edge", ABE_BOTTOM.to_string()),
            ],
        );
        return None;
    }
    let query = data.rc;
    if query.right <= info.rcMonitor.left
        || query.left >= info.rcMonitor.right
        || query.bottom <= info.rcMonitor.top
        || query.bottom > info.rcMonitor.bottom
    {
        log::event(
            "AppBarQueryMonitorChanged",
            &[("reason", reason.to_owned())],
        );
        return None;
    }
    let bottom = query.bottom.min(requested.bottom);
    data.rc = bottom_delta_rect(data.rc, requested).unwrap_or(RECT {
        left: requested.left,
        top: bottom,
        right: requested.right,
        bottom,
    });
    let submitted = data.rc;
    let committed = send(ABM_SETPOS, &mut data, &format!("{reason}/SETPOS"));
    let assigned = (committed != 0).then_some(data.rc);
    log_reservation_rects(reason, requested, query, submitted, assigned);
    assigned
}

pub fn register(hwnd: usize, callback_message: u32, reason: &str) -> usize {
    let mut data = create_data(hwnd);
    data.uCallbackMessage = callback_message;
    send(ABM_NEW, &mut data, reason)
}

pub fn unregister(hwnd: usize, reason: &str) -> usize {
    let mut data = create_data(hwnd);
    send(ABM_REMOVE, &mut data, reason)
}

#[cfg(test)]
#[path = "../tests/unit/appbar_tests.rs"]
mod tests;
