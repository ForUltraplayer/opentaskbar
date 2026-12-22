//! Shared popup host primitives: the nested modal message loop, popup window
//! class registration, and the tray-flyout owner-message classification.
//!
//! Extracted from the app crate's `ui` module so the flyout/menu/prompt layer
//! can run its nested loops without the app. The tray owner predicates live
//! here (with the dock message/timer constants they classify) because the
//! flyout's nested loop is their only consumer; the dock re-exports the
//! constants/statics it still uses.
// Legacy Win32 FFI glue; new code must satisfy the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassExW,
    TranslateMessage, WM_APP, WM_TIMER, WNDCLASSEXW,
};

/// Dock scheduler timer id (owner-message classification; the dock re-exports it).
pub const TIMER_SCHEDULER: usize = 21;
/// One-shot follow-up scan after `HSHELL_WINDOWCREATED` (see dock timers).
pub const TIMER_WINDOW_CREATION: usize = 15;
/// Window enumeration reply ready; drain it without waiting for the scheduler tick.
pub const WM_APP_WINDOW_SNAPSHOT: u32 = WM_APP + 9;
/// Tray icon change notification (`WM_APP + 2` in the dock's message range).
pub const WM_APP_ICONS: u32 = WM_APP + 2;
/// VSync tick posted to the dock (`WM_APP + 1` in the dock's message range).
pub const WM_APP_VSYNC: u32 = WM_APP + 1;

/// Registered Win32 `"SHELLHOOK"` message for `HSHELL_FLASH` / `HSHELL_WINDOWACTIVATED`.
pub static SHELLHOOK_MSG: AtomicU32 = AtomicU32::new(0);

/// Owner messages that must continue to run while the tray flyout holds
/// the dock's mutable state in its nested message loop.
pub fn tray_flyout_owner_message(message: u32, wparam: usize) -> bool {
    matches!(
        message,
        WM_APP_WINDOW_SNAPSHOT | WM_APP_ICONS | WM_APP_VSYNC
    ) || (message == WM_TIMER && matches!(wparam, TIMER_SCHEDULER | TIMER_WINDOW_CREATION))
        || (message != 0 && message == SHELLHOOK_MSG.load(Ordering::Relaxed))
}

pub fn tray_flyout_owner_activation_message(message: u32, wparam: usize) -> bool {
    message != 0
        && message == SHELLHOOK_MSG.load(Ordering::Relaxed)
        && matches!(
            wparam,
            HSHELL_WINDOWACTIVATED_CODE | HSHELL_RUDEAPPACTIVATED_CODE
        )
}

/// `HSHELL_WINDOWACTIVATED` shell-hook code (Win32 SDK constant).
pub const HSHELL_WINDOWACTIVATED_CODE: usize = 0x0004;
/// `HSHELL_RUDEAPPACTIVATED` shell-hook code (Win32 SDK constant).
pub const HSHELL_RUDEAPPACTIVATED_CODE: usize = 0x8004;

/// Navigation policy shared by the popup menu (wrap) and searchable dropdowns (clamp).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepMode {
    Wrap,
    Clamp,
}

/// Moves an index by `delta` over `len` rows according to `mode`.
#[must_use]
pub fn step_index(current: usize, len: usize, delta: isize, mode: StepMode) -> usize {
    if len == 0 {
        return 0;
    }
    let next = (current.min(len - 1) as isize).saturating_add(delta);
    match mode {
        StepMode::Wrap => next.rem_euclid(len as isize) as usize,
        StepMode::Clamp => next.clamp(0, len as isize - 1) as usize,
    }
}

/// Result of one iteration of a modal message loop.
pub enum ModalStep {
    /// Translate and dispatch the message.
    Continue,
    /// Consume the message without native dispatch (handled by the owner).
    Skip,
}

/// Registers a popup window class once per thread. Repeated calls are no-ops,
/// and a class registered on another thread is tolerated (`ERROR_CLASS_ALREADY_EXISTS`).
pub fn register_popup_class(
    name: &'static str,
    wndproc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    hinstance: HINSTANCE,
    style: u32,
) {
    thread_local! {
        static REGISTERED: RefCell<HashSet<&'static str>> = RefCell::new(HashSet::new());
    }
    REGISTERED.with(|registered| {
        if registered.borrow().contains(name) {
            return;
        }
        let class_name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style,
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
            lpszClassName: class_name.as_ptr(),
            ..unsafe { std::mem::zeroed() }
        };
        // SAFETY: `wc` is a fully initialized WNDCLASSEXW and `class_name` outlives the call.
        unsafe {
            if RegisterClassExW(&wc) == 0 {
                const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;
                debug_assert_eq!(GetLastError(), ERROR_CLASS_ALREADY_EXISTS);
            }
        }
        registered.borrow_mut().insert(name);
    });
}

/// Receives one message for a nested loop, preserving shutdown for the outer loop.
pub fn next_modal_message(msg: &mut MSG) -> bool {
    let status = unsafe { GetMessageW(msg, std::ptr::null_mut(), 0, 0) };
    if status == 0 {
        unsafe { PostQuitMessage(msg.wParam as i32) };
    }
    status > 0
}

/// Checks for completion before fetching another message so closing a popup never consumes
/// an unrelated message or waits for one to arrive.
pub fn modal_loop(mut is_done: impl FnMut() -> bool, mut step: impl FnMut(&MSG) -> ModalStep) {
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while !is_done() && next_modal_message(&mut msg) {
        match step(&msg) {
            ModalStep::Continue => unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
            ModalStep::Skip => {}
        }
    }
    // A context menu / prompt can make Explorer briefly reassert its taskbar
    // while our modal loop owns the thread. Re-hide once the popup is gone,
    // matching the dock's periodic `ensure_hidden` on the scheduler tick.
    let _ = opentaskbar_shell::taskbar::ensure_hidden();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_QUIT,
    };

    #[test]
    fn nested_loop_propagates_quit_with_its_exit_code() {
        unsafe { PostQuitMessage(42) };
        modal_loop(|| false, |_| panic!("quit must bypass message dispatch"));

        let mut msg = MSG::default();
        assert_ne!(
            unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) },
            0
        );
        assert_eq!(msg.message, WM_QUIT);
        assert_eq!(msg.wParam, 42);
    }

    #[test]
    fn closing_a_popup_leaves_the_next_thread_message_queued() {
        let mut msg = MSG::default();
        let done = Cell::new(false);
        unsafe {
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            assert_ne!(PostThreadMessageW(GetCurrentThreadId(), WM_APP, 0, 0), 0);
            assert_ne!(
                PostThreadMessageW(GetCurrentThreadId(), WM_APP + 1, 0, 0),
                0
            );
        }

        modal_loop(
            || done.get(),
            |msg| {
                assert_eq!(msg.message, WM_APP);
                done.set(true);
                ModalStep::Skip
            },
        );
        assert_ne!(
            unsafe {
                PeekMessageW(
                    &mut msg,
                    std::ptr::null_mut(),
                    WM_APP + 1,
                    WM_APP + 1,
                    PM_REMOVE,
                )
            },
            0
        );
    }
}
