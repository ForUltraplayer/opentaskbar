#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::dock::*;

pub struct DockWndProcGuard(usize);

impl DockWndProcGuard {
    pub(crate) fn try_enter(hwnd: usize) -> Option<Self> {
        DOCK_WNDPROC_ACTIVE.with(|active| {
            let mut active = active.borrow_mut();
            if active.contains(&hwnd) {
                None
            } else {
                active.push(hwnd);
                Some(Self(hwnd))
            }
        })
    }

    /// True while a `wnd_proc` frame for `hwnd` is running on this thread.
    pub(crate) fn is_entered(hwnd: usize) -> bool {
        DOCK_WNDPROC_ACTIVE.with(|active| active.borrow().contains(&hwnd))
    }
}
impl Drop for DockWndProcGuard {
    fn drop(&mut self) {
        let hwnd = self.0;
        DOCK_WNDPROC_ACTIVE.with(|active| {
            active.borrow_mut().retain(|&h| h != hwnd);
        });
        if take_vsync_dropped(hwnd) {
            VSYNC_REPOST_PENDING.with(|pending| pending.set(false));
            unsafe {
                let _ = PostMessageW(hwnd as HWND, WM_APP_VSYNC, 0, 0);
            }
        }
        if take_genie_action_dropped(hwnd) {
            unsafe {
                let _ = PostMessageW(hwnd as HWND, WM_APP_GENIE_WINDOW_ACTION, 0, 0);
            }
        }
    }
}

mod helpers;
mod hooks;
mod input;
mod session;
mod wndproc;

pub use self::helpers::*;
pub use self::hooks::*;
pub use self::input::*;
pub use self::session::*;
pub use self::wndproc::*;
