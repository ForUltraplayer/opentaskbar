//! Reusable UI surfaces: GPUI design system, Settings window, shared DockFlyout, and popup menu.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]

pub mod components;
pub mod flyout;
pub mod hotkey_capture;
pub mod menu;
pub mod prompt;
pub mod settings;
pub mod settings_search;
pub mod text_input;

use std::cell::RefCell;
use std::collections::HashSet;

use windows_sys::Win32::Foundation::{GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassExW,
    TranslateMessage, WNDCLASSEXW,
};

/// Result of one iteration of a modal message loop.
pub(crate) enum ModalStep {
    /// Translate and dispatch the message.
    Continue,
    /// Consume the message without native dispatch (handled by the owner).
    Skip,
}

/// Registers a popup window class once per thread. Repeated calls are no-ops,
/// and a class registered on another thread is tolerated (`ERROR_CLASS_ALREADY_EXISTS`).
pub(crate) fn register_popup_class(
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
pub(crate) fn next_modal_message(msg: &mut MSG) -> bool {
    let status = unsafe { GetMessageW(msg, std::ptr::null_mut(), 0, 0) };
    if status == 0 {
        unsafe { PostQuitMessage(msg.wParam as i32) };
    }
    status > 0
}

/// Checks for completion before fetching another message so closing a popup never consumes
/// an unrelated message or waits for one to arrive.
pub(crate) fn modal_loop(
    mut is_done: impl FnMut() -> bool,
    mut step: impl FnMut(&MSG) -> ModalStep,
) {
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
    // matching the dock's periodic `ensure_hidden` on TIMER_POLL.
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
