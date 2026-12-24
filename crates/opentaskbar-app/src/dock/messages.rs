#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::dock::*;

// Never retain WM_DPICHANGED's borrowed RECT across a nested message loop.
pub(crate) const WM_REFRESH_DISPLAY: u32 = WM_APP + 0x39;
/// Measure the native taskbar again and move the dock if it changed.
pub(crate) const WM_APP_NATIVE_BAR: u32 = WM_APP + 0x3F;
thread_local! {
    static DEFERRED_MESSAGES: std::cell::RefCell<Vec<(usize, u32, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn defer_dock_message(hwnd: usize, message: u32, value: usize) {
    DEFERRED_MESSAGES.with_borrow_mut(|pending| {
        if let Some(entry) = pending.iter_mut().find(|e| e.0 == hwnd && e.1 == message) {
            entry.2 = value;
        } else {
            pending.push((hwnd, message, value));
        }
    });
}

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
        DEFERRED_MESSAGES.with_borrow_mut(|pending| {
            pending.retain(|&(owner, message, value)| {
                if owner != hwnd {
                    return true;
                }
                // SAFETY: private messages carry only scalar values and are posted asynchronously.
                if unsafe { PostMessageW(hwnd as HWND, message, value, 0) } == 0 {
                    opentaskbar_core::log::warn("Could not queue deferred Dock message.");
                }
                false
            });
        });
    }
}

mod helpers;
pub(in crate::dock) mod hooks;
mod input;
mod session;
mod wndproc;

pub use self::helpers::*;
pub use self::hooks::*;
pub use self::input::*;
pub use self::session::*;
pub use self::wndproc::*;
