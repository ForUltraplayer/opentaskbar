//! Native caption drag starter for GPUI windows (settings/dock surfaces).
//!
//! Extracted from the app crate's `platform::win32` glue; gated on the
//! `gpui` feature because it needs a live `gpui::Window` handle.
// Legacy Win32 FFI glue; new code must satisfy the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, HTCAPTION, PostMessageW, SC_MOVE, WM_SYSCOMMAND,
};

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
