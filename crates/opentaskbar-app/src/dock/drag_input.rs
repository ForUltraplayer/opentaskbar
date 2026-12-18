//! Routes an armed drag through the existing low-level mouse hook. A
//! NOACTIVATE dock or island cannot capture input outside its visible HWND.
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, PostMessageW, WM_APP};

pub(crate) const DRAG_MOVE: u32 = WM_APP + 0x70;
pub(crate) const DRAG_UP: u32 = WM_APP + 0x71;
pub(crate) const DRAG_TARGET: u32 = WM_APP + 0x72;
pub(crate) const DRAG_COMMIT: u32 = WM_APP + 0x73;
pub(crate) const DRAG_ABORT: u32 = WM_APP + 0x74;

static SOURCE: AtomicUsize = AtomicUsize::new(0);
static OWNER: AtomicUsize = AtomicUsize::new(0);
static GENERATION: AtomicUsize = AtomicUsize::new(0);
static RELEASE_GENERATION: AtomicUsize = AtomicUsize::new(0);
static RELEASE_X: AtomicI32 = AtomicI32::new(0);
static RELEASE_Y: AtomicI32 = AtomicI32::new(0);
static MOVE_PENDING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static DROP_POINT: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

pub(crate) fn arm(hwnd: usize) {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    OWNER.store(hwnd, Ordering::Release);
    MOVE_PENDING.store(false, Ordering::Release);
    SOURCE.store(hwnd, Ordering::Release);
    crate::dock::input_trace::hook("hook-arm", hwnd, generation());
}

pub(crate) fn is_armed(hwnd: usize) -> bool {
    SOURCE.load(Ordering::Acquire) == hwnd && hwnd != 0
}

pub(crate) fn generation() -> usize {
    GENERATION.load(Ordering::Acquire)
}

pub(crate) fn cancel(hwnd: usize) {
    if OWNER
        .compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        SOURCE.store(0, Ordering::Release);
        GENERATION.fetch_add(1, Ordering::AcqRel);
        MOVE_PENDING.store(false, Ordering::Release);
        crate::dock::input_trace::hook("hook-cancel", hwnd, generation());
    }
}

/// Called by the existing mouse hook. Coalesce movement and consume the
/// matching release only when the UI message was successfully queued.
pub(crate) fn route_mouse(message: u32, point: POINT) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_LBUTTONUP, WM_MOUSEMOVE};
    let hwnd = SOURCE.load(Ordering::Acquire);
    if hwnd == 0 {
        return false;
    }
    let generation = GENERATION.load(Ordering::Acquire);
    if message == WM_MOUSEMOVE {
        if !MOVE_PENDING.swap(true, Ordering::AcqRel)
            && unsafe { PostMessageW(hwnd as HWND, DRAG_MOVE, generation, 0) } == 0
        {
            MOVE_PENDING.store(false, Ordering::Release);
        }
    } else if message == WM_LBUTTONUP {
        RELEASE_X.store(point.x, Ordering::Relaxed);
        RELEASE_Y.store(point.y, Ordering::Relaxed);
        RELEASE_GENERATION.store(generation, Ordering::Release);
        // SAFETY: the message carries a generation identifying the stored point.
        if unsafe { PostMessageW(hwnd as HWND, DRAG_UP, generation, 0) } != 0 {
            let _ = SOURCE.compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Acquire);
            MOVE_PENDING.store(false, Ordering::Release);
            crate::dock::input_trace::hook("hook-consume-up", hwnd, generation);
            return true;
        }
        // Let the native release through. Keep the source armed until its
        // window handles that release or is destroyed.
    }
    false
}

/// Resolve the final physical point on the UI thread. Queue the target's
/// insertion calculation before the source commits, even for a fast release.
pub(crate) fn defer_cross_surface_drop(hwnd: usize, point: POINT) -> bool {
    use crate::dock::widget_transfer;
    if widget_transfer::source().is_none_or(|source| source.hwnd != hwnd) {
        return false;
    }
    let Some(target) = widget_transfer::update_point(point, None) else {
        return false;
    };
    if target.hwnd == hwnd {
        return false;
    }
    // SAFETY: both messages identify the current session generation.
    unsafe {
        if PostMessageW(target.hwnd as HWND, DRAG_TARGET, generation(), 0) == 0 {
            return false;
        }
        PostMessageW(
            hwnd as HWND,
            DRAG_COMMIT,
            GENERATION.load(Ordering::Acquire),
            0,
        ) != 0
    }
}

pub(crate) fn take_move(hwnd: usize, generation: WPARAM) -> Option<POINT> {
    if generation != GENERATION.load(Ordering::Acquire) || !is_armed(hwnd) {
        return None;
    }
    MOVE_PENDING.store(false, Ordering::Release);
    let mut point = POINT::default();
    // SAFETY: GetCursorPos writes into a local POINT.
    (unsafe { GetCursorPos(&raw mut point) } != 0).then_some(point)
}

pub(crate) fn take_up(hwnd: usize, generation: WPARAM, _lparam: LPARAM) -> Option<POINT> {
    if OWNER.load(Ordering::Acquire) != hwnd
        || GENERATION.load(Ordering::Acquire) != generation
        || RELEASE_GENERATION.load(Ordering::Acquire) != generation
    {
        return None;
    }
    Some(POINT {
        x: RELEASE_X.load(Ordering::Relaxed),
        y: RELEASE_Y.load(Ordering::Relaxed),
    })
}

pub(crate) fn with_drop_point<T>(point: POINT, action: impl FnOnce() -> T) -> T {
    struct Reset(Option<(i32, i32)>);
    impl Drop for Reset {
        fn drop(&mut self) {
            DROP_POINT.set(self.0);
        }
    }
    let _reset = Reset(DROP_POINT.replace(Some((point.x, point.y))));
    action()
}

pub(crate) fn drop_point() -> Option<POINT> {
    DROP_POINT.get().map(|(x, y)| POINT { x, y })
}
