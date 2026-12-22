//! Native Windows 11 bottom-right corner "Show Desktop" edge strip.
//!
//! Uses `UpdateLayeredWindow` for per-pixel alpha:
//! - Idle: 100% invisible (`alpha = 1` hit-testable corner target, zero visible rectangle)
//! - Hover: draws only a crisp Windows 11-style vertical hairline (1.5 DIP wide,
//!   height derived from the dock height and clamped to 16..34 DIP).
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::struct_excessive_bools)]

use crate::platform::win32_helpers::set_window_long_ptr;
use opentaskbar_core::i18n as loc;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
    ValidateRect,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_FOCUS, GWLP_USERDATA,
    GetParent, GetWindowLongPtrW, HTTRANSPARENT, HWND_TOPMOST, IDC_HAND, IsWindowVisible,
    LoadCursorW, OBJID_CLIENT, PostMessageW, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetWindowPos, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WM_APP, WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_PAINT,
    WM_SETCURSOR, WNDCLASSEXW, WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use opentaskbar_core::settings::DockEdge;

use super::layout;
use crate::platform::win32::MonitorInfo;

const WM_MOUSELEAVE: u32 = 0x02A3;
/// Posted by the accessible child when assistive technology invokes it.
const WM_APP_SHOW_DESKTOP_INVOKE: u32 = WM_APP + 0x0D;
/// Control id of the single child button mirroring the corner.
const ACCESSIBLE_CHILD_ID: i32 = 1;
const STRIP_W_DIPS: f32 = 10.0;
const SIDE_STRIP_LENGTH_DIPS: f32 = 40.0;

struct CornerState {
    hwnd: HWND,
    /// Transparent `BUTTON` child exposing the corner to assistive
    /// technology; null when its creation failed.
    accessible: HWND,
    monitor: usize,
    w_px: i32,
    h_px: i32,
    dpi: f32,
    is_dark: bool,
    hovered: bool,
    tracking: bool,
    vertical_edge: bool,
}

impl CornerState {
    fn render(&self) {
        let w = self.w_px.max(1) as usize;
        let h = self.h_px.max(1) as usize;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..unsafe { std::mem::zeroed() }
            },
            ..unsafe { std::mem::zeroed() }
        };

        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return;
            }
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bmp =
                CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(dc);
                return;
            }
            let old = SelectObject(dc, bmp as _);
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), w * h * 4);

            // Fill with alpha=1 (completely invisible to the eye, still 100% hit-testable).
            for px in pixels.as_chunks_mut::<4>().0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
                px[3] = 1;
            }

            // On hover, draw only a subtle Windows 11-style 1.5px vertical hairline scaled to dock height.
            if self.hovered {
                let thin = (1.5 * self.dpi).round().max(1.0) as usize;
                let long = ((if self.vertical_edge { w } else { h }) as f32 * 0.45)
                    .round()
                    .clamp(16.0 * self.dpi, 34.0 * self.dpi) as usize;
                let (x0, x1, y0, y1) = if self.vertical_edge {
                    let x0 = w.saturating_sub(long) / 2;
                    let y0 = h.saturating_sub(thin) / 2;
                    (x0, (x0 + long).min(w), y0, (y0 + thin).min(h))
                } else {
                    let x0 = w.saturating_sub(thin) / 2;
                    let y0 = h.saturating_sub(long) / 2;
                    (x0, (x0 + thin).min(w), y0, (y0 + long).min(h))
                };
                let (r, g, b, a): (u8, u8, u8, u8) = if self.is_dark {
                    (226, 232, 240, 200)
                } else {
                    (30, 41, 59, 185)
                };
                // Premultiplied BGRA
                let pb = ((u16::from(b) * u16::from(a) + 127) / 255) as u8;
                let pg = ((u16::from(g) * u16::from(a) + 127) / 255) as u8;
                let pr = ((u16::from(r) * u16::from(a) + 127) / 255) as u8;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let off = (y * w + x) * 4;
                        pixels[off] = pb;
                        pixels[off + 1] = pg;
                        pixels[off + 2] = pr;
                        pixels[off + 3] = a;
                    }
                }
            }

            let sz = SIZE {
                cx: w as i32,
                cy: h as i32,
            };
            let src_pt = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                std::ptr::null_mut(),
                std::ptr::null(),
                &sz,
                dc,
                &src_pt,
                0,
                &blend,
                ULW_ALPHA,
            );

            SelectObject(dc, old);
            DeleteObject(bmp as _);
            DeleteDC(dc);
        }
    }
}

pub struct ShowDesktopCorner {
    hwnd: HWND,
    state: *mut CornerState,
}

use opentaskbar_core::wide;

impl ShowDesktopCorner {
    /// Edge-aware strip: bottom-right hairline on the bottom dock, a horizontal
    /// strip at the foot of left/right docks.
    pub fn new_for_edge(
        edge: DockEdge,
        monitor: MonitorInfo,
        height_dips: f32,
        is_dark: bool,
        visible: bool,
    ) -> Option<Self> {
        let class_name = wide("OpenTaskBarShowDesktop");
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(corner_wnd_proc),
            hInstance: hinstance,
            hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_HAND) },
            lpszClassName: class_name.as_ptr(),
            ..unsafe { std::mem::zeroed() }
        };
        unsafe {
            RegisterClassExW(&wc);
        }

        let (x, y, w, h) = Self::strip_rect(edge, monitor.clone(), height_dips);

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                class_name.as_ptr(),
                wide("").as_ptr(),
                WS_POPUP,
                x,
                y,
                w,
                h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return None;
        }

        let state = Box::into_raw(Box::new(CornerState {
            hwnd,
            accessible: create_accessible_child(hwnd, w, h),
            monitor: monitor.handle,
            w_px: w,
            h_px: h,
            dpi: monitor.dpi_scale,
            is_dark,
            hovered: false,
            tracking: false,
            vertical_edge: edge != DockEdge::Bottom,
        }));
        unsafe {
            set_window_long_ptr(hwnd, GWLP_USERDATA, state as isize);
            (*state).render();
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
            ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        Some(Self { hwnd, state })
    }

    pub fn update_for_edge(
        &self,
        edge: DockEdge,
        monitor: MonitorInfo,
        height_dips: f32,
        is_dark: bool,
        visible: bool,
    ) -> bool {
        let (x, y, w, h) = Self::strip_rect(edge, monitor.clone(), height_dips);
        unsafe {
            if !self.state.is_null() {
                let state = &mut *self.state;
                let resized = state.w_px != w || state.h_px != h;
                state.w_px = w;
                state.h_px = h;
                state.dpi = monitor.dpi_scale;
                state.is_dark = is_dark;
                state.vertical_edge = edge != DockEdge::Bottom;
                state.render();
                if resized && !state.accessible.is_null() {
                    SetWindowPos(
                        state.accessible,
                        std::ptr::null_mut(),
                        0,
                        0,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        }
        self.set_visible(visible)
    }

    /// The alpha=1 corner is still clickable even when its pixels are invisible.
    /// Returns `true` when the native window visibility matches `visible` after
    /// the call.
    pub(crate) fn set_visible(&self, visible: bool) -> bool {
        // SAFETY: this corner owns the live HWND and its state on the UI thread.
        unsafe {
            if (IsWindowVisible(self.hwnd) != 0) == visible {
                return true;
            }
            if !visible && !self.state.is_null() {
                (*self.state).hovered = false;
                (*self.state).tracking = false;
                (*self.state).render();
            }
            ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
            (IsWindowVisible(self.hwnd) != 0) == visible
        }
    }

    /// Keep the input strip above its dock when the dock is raised.
    pub(crate) fn raise_above_dock(&self) {
        // SAFETY: this window belongs to the dock UI thread and is only raised
        // while visible, so hidden/fullscreen docks retain their input policy.
        unsafe {
            if IsWindowVisible(self.hwnd) != 0 {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE
                        | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                        | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                        | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOOWNERZORDER,
                );
            }
        }
    }

    fn strip_rect(edge: DockEdge, monitor: MonitorInfo, height_dips: f32) -> (i32, i32, i32, i32) {
        let dpi = monitor.dpi_scale;
        let (thick, length) = if edge == DockEdge::Bottom {
            (STRIP_W_DIPS, height_dips.clamp(32.0, 96.0))
        } else {
            (STRIP_W_DIPS, SIDE_STRIP_LENGTH_DIPS)
        };
        let (x, y, w, h) = layout::show_desktop_strip_rect(edge, monitor, thick, length, dpi);
        (x, y, w.max(1), h.max(1))
    }
}

impl Drop for ShowDesktopCorner {
    fn drop(&mut self) {
        unsafe {
            if !self.state.is_null() {
                let state = &mut *self.state;
                if !state.accessible.is_null() {
                    DestroyWindow(state.accessible);
                    state.accessible = std::ptr::null_mut();
                }
            }
            set_window_long_ptr(self.hwnd, GWLP_USERDATA, 0);
            DestroyWindow(self.hwnd);
            if !self.state.is_null() {
                drop(Box::from_raw(self.state));
            }
        }
    }
}

/// Creates the single transparent `BUTTON` that mirrors the corner to
/// assistive technology. Returns null on failure; the corner keeps working.
fn create_accessible_child(parent: HWND, w: i32, h: i32) -> HWND {
    let class = wide("BUTTON");
    let name = wide(loc::t(loc::Key::ShowDesktop));
    // SAFETY: standard child-window creation under the corner's own window;
    // both strings are NUL-terminated and outlive the calls.
    unsafe {
        let child = CreateWindowExW(
            0,
            class.as_ptr(),
            name.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            w.max(1),
            h.max(1),
            parent,
            ACCESSIBLE_CHILD_ID as usize as _,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        if child.is_null() {
            return std::ptr::null_mut();
        }
        if SetWindowSubclass(child, Some(accessible_proc), 1, 0) == 0 {
            DestroyWindow(child);
            return std::ptr::null_mut();
        }
        child
    }
}

/// Child procedure: paints nothing, is transparent to hit-testing and turns a
/// programmatic click into an invocation posted to the corner.
unsafe extern "system" fn accessible_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    _token: usize,
) -> LRESULT {
    // SAFETY: called by the system for a live child window of the corner.
    unsafe {
        match msg {
            WM_PAINT => {
                ValidateRect(hwnd, std::ptr::null());
                0
            }
            WM_ERASEBKGND => 1,
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND));
                1
            }
            BM_CLICK => {
                let parent = GetParent(hwnd);
                if !parent.is_null() {
                    PostMessageW(parent, WM_APP_SHOW_DESKTOP_INVOKE, 0, 0);
                }
                0
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

/// Runs the corner's show-desktop action while the strip is still visible.
/// Mouse and assistive-technology invocations share it so a queued AT invoke
/// cannot toggle the desktop after the corner was hidden.
fn invoke_show_desktop(state: &CornerState) {
    // SAFETY: `state` owns a live HWND on this thread.
    if unsafe { IsWindowVisible(state.hwnd) } == 0 {
        return;
    }
    if !state.accessible.is_null() {
        // The corner itself never takes focus; announce the element that
        // was just invoked.
        unsafe {
            NotifyWinEvent(EVENT_OBJECT_FOCUS, state.accessible, OBJID_CLIENT, 0);
        }
    }
    // Mouse and accessibility invocations use the same monitor-scoped Genie path.
    let _ = crate::dock::run::post_show_desktop_to_monitor(state.monitor);
}

unsafe extern "system" fn corner_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut CornerState };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };
    match msg {
        WM_SETCURSOR => {
            unsafe {
                SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND));
            }
            1
        }
        WM_MOUSEMOVE => {
            if !state.tracking {
                state.tracking = true;
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    TrackMouseEvent(&mut tme);
                }
            }
            if !state.hovered {
                state.hovered = true;
                state.render();
            }
            0
        }
        WM_MOUSELEAVE => {
            state.tracking = false;
            if state.hovered {
                state.hovered = false;
                state.render();
            }
            0
        }
        WM_APP_SHOW_DESKTOP_INVOKE => {
            invoke_show_desktop(state);
            0
        }
        WM_LBUTTONUP => {
            invoke_show_desktop(state);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;

    #[test]
    fn show_desktop_corner_toggles_real_hwnd_visibility_and_destroys_on_drop() {
        let mon = MonitorInfo {
            handle: 1,
            device_name: "DISPLAY1".to_owned(),
            stable_id: None,
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
            dpi_scale: 1.0,
            is_primary: true,
        };
        let Some(corner) =
            ShowDesktopCorner::new_for_edge(DockEdge::Bottom, mon.clone(), 48.0, true, true)
        else {
            return;
        };
        let hwnd = corner.hwnd;
        // SAFETY: `hwnd` is owned by `corner` and alive on this test thread.
        unsafe {
            assert_ne!(IsWindow(hwnd), 0);
            assert_ne!(IsWindowVisible(hwnd), 0);
            assert!(corner.set_visible(false));
            assert_eq!(IsWindowVisible(hwnd), 0);
            assert!(corner.update_for_edge(DockEdge::Bottom, mon.clone(), 48.0, false, false));
            assert_eq!(IsWindowVisible(hwnd), 0);
            assert!(corner.set_visible(true));
            assert_ne!(IsWindowVisible(hwnd), 0);
        }
        drop(corner);
        // SAFETY: verifies Drop destroyed the Win32 HWND cleanly.
        assert_eq!(unsafe { IsWindow(hwnd) }, 0);
    }
}
