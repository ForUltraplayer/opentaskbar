//! Transient, click-through visual feedback for a cross-surface widget drag.
//!
//! The ghost is deliberately independent from `DockState` and the Dynamic
//! Island renderer. It is a small layered popup owned by the current UI
//! thread, so starting a drag does not create a worker, timer, or compositor
//! surface. Callers provide the already-localized widget label and update the
//! popup with physical screen coordinates from the mouse hook.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]

use std::cell::RefCell;

use opentaskbar_core::wide;
use opentaskbar_design as design;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, FF_DONTCARE, FW_SEMIBOLD,
    GetTextExtentPoint32W, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, HWND_TOPMOST, MA_NOACTIVATE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SetWindowPos, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_SETCURSOR, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const CLASS_NAME: &str = "OpenTaskBarWidgetDragGhost";
const MAX_LABEL_CHARS: usize = 96;
const MIN_WIDTH_DIPS: f32 = 64.0;
const MAX_WIDTH_DIPS: f32 = 240.0;
const HEIGHT_DIPS: f32 = 30.0;
const HORIZONTAL_PADDING_DIPS: f32 = 12.0;
const CORNER_RADIUS_DIPS: f32 = 9.0;
const BORDER_WIDTH_DIPS: f32 = 1.0;
const TEXT_SIZE_DIPS: f32 = 12.0;
const POINTER_OFFSET_DIPS: f32 = 14.0;
const SURFACE_ALPHA: u8 = 232;

thread_local! {
    static GHOST: RefCell<Option<WidgetDragGhost>> = const { RefCell::new(None) };
}

/// Starts or refreshes the pointer ghost for a widget drag.
///
/// `label` must already be localized by the caller. The first call on a UI
/// thread creates the popup lazily. The popup is shown without activation and
/// is clamped to the monitor containing `point` so a translated label remains
/// visible at a monitor edge.
pub(crate) fn begin(point: POINT, label: &str, is_dark: bool, dpi: f32) -> bool {
    let label = label.chars().take(MAX_LABEL_CHARS).collect::<String>();
    if label.trim().is_empty() {
        return false;
    }

    GHOST.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return false;
        };
        if slot.is_none() {
            *slot = WidgetDragGhost::create();
        }
        let Some(ghost) = slot.as_mut() else {
            return false;
        };
        ghost.label.clone_from(&label);
        ghost.is_dark = is_dark;
        if !ghost.render(&label, is_dark, dpi) {
            return false;
        }
        ghost.position(point)
    })
}

/// Moves the existing ghost to a physical screen point without rebuilding its
/// bitmap. Returns `false` when no ghost is active or the native move fails.
pub(crate) fn update(point: POINT) -> bool {
    GHOST.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return false;
        };
        slot.as_mut().is_some_and(|ghost| ghost.position(point))
    })
}

/// Destroys the transient popup and releases its native HWND.
pub(crate) fn end() {
    GHOST.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            slot.take();
        }
    });
}

struct WidgetDragGhost {
    hwnd: HWND,
    size: SIZE,
    dpi: f32,
    origin: POINT,
    monitor: usize,
    label: String,
    is_dark: bool,
}

impl WidgetDragGhost {
    fn create() -> Option<Self> {
        let class_name = wide(CLASS_NAME);
        let title = wide("");
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        crate::ui::register_popup_class(CLASS_NAME, widget_drag_ghost_wnd_proc, instance, 0);
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        if window.is_null() {
            opentaskbar_core::log::debug("Widget drag ghost window could not be created.");
            return None;
        }
        Some(Self {
            hwnd: window,
            size: SIZE { cx: 1, cy: 1 },
            dpi: 1.0,
            origin: POINT {
                x: i32::MIN,
                y: i32::MIN,
            },
            monitor: 0,
            label: String::new(),
            is_dark: false,
        })
    }

    fn render(&mut self, label: &str, is_dark: bool, dpi: f32) -> bool {
        let dpi = dpi.max(0.5);
        let text = wide(label);
        let text_len = text.len().saturating_sub(1).min(i32::MAX as usize) as i32;
        let font_size = (TEXT_SIZE_DIPS * dpi).round().max(1.0) as i32;
        let font_name = wide("Segoe UI");
        let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
        if dc.is_null() {
            return false;
        }
        let font = unsafe {
            CreateFontW(
                -font_size,
                0,
                0,
                0,
                FW_SEMIBOLD as i32,
                0,
                0,
                0,
                u32::from(DEFAULT_CHARSET),
                u32::from(OUT_DEFAULT_PRECIS),
                u32::from(CLIP_DEFAULT_PRECIS),
                u32::from(CLEARTYPE_QUALITY),
                u32::from(DEFAULT_PITCH | FF_DONTCARE),
                font_name.as_ptr(),
            )
        };
        if font.is_null() {
            unsafe { DeleteDC(dc) };
            return false;
        }
        let old_font = unsafe { SelectObject(dc, font as _) };
        if old_font.is_null() {
            unsafe {
                DeleteObject(font as _);
                DeleteDC(dc);
            }
            return false;
        }

        let mut measured = SIZE { cx: 0, cy: 0 };
        let measured_ok =
            unsafe { GetTextExtentPoint32W(dc, text.as_ptr(), text_len, &raw mut measured) != 0 };
        if !measured_ok {
            unsafe {
                SelectObject(dc, old_font);
                DeleteObject(font as _);
                DeleteDC(dc);
            }
            return false;
        }

        let padding = (HORIZONTAL_PADDING_DIPS * dpi).round().max(1.0) as i32;
        let min_width = (MIN_WIDTH_DIPS * dpi).ceil().max(1.0) as i32;
        let max_width = (MAX_WIDTH_DIPS * dpi).ceil().max(min_width as f32) as i32;
        let width = measured
            .cx
            .saturating_add(padding.saturating_mul(2))
            .clamp(min_width, max_width);
        let height = (HEIGHT_DIPS * dpi).ceil().max(1.0) as i32;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..unsafe { std::mem::zeroed() }
            },
            ..unsafe { std::mem::zeroed() }
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bitmap = unsafe {
            CreateDIBSection(
                dc,
                &bmi,
                DIB_RGB_COLORS,
                &raw mut bits,
                std::ptr::null_mut(),
                0,
            )
        };
        if bitmap.is_null() || bits.is_null() {
            unsafe {
                SelectObject(dc, old_font);
                DeleteObject(font as _);
                if !bitmap.is_null() {
                    DeleteObject(bitmap as _);
                }
                DeleteDC(dc);
            }
            return false;
        }
        let old_bitmap = unsafe { SelectObject(dc, bitmap as _) };
        if old_bitmap.is_null() {
            unsafe {
                DeleteObject(bitmap as _);
                SelectObject(dc, old_font);
                DeleteObject(font as _);
                DeleteDC(dc);
            }
            return false;
        }

        let palette = design::active_palette(is_dark);
        let radius = (CORNER_RADIUS_DIPS * dpi).round().max(1.0);
        let border = (BORDER_WIDTH_DIPS * dpi).round().max(1.0);
        let pixels_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4));
        let Some(pixels_len) = pixels_len else {
            unsafe {
                SelectObject(dc, old_bitmap);
                DeleteObject(bitmap as _);
                SelectObject(dc, old_font);
                DeleteObject(font as _);
                DeleteDC(dc);
            }
            return false;
        };
        {
            let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), pixels_len) };
            pixels.fill(0);
            for y in 0..height {
                for x in 0..width {
                    if !rounded_contains(
                        x as f32 + 0.5,
                        y as f32 + 0.5,
                        width as f32,
                        height as f32,
                        radius,
                    ) {
                        continue;
                    }
                    let inner = rounded_contains(
                        x as f32 + 0.5 - border,
                        y as f32 + 0.5 - border,
                        width as f32 - border * 2.0,
                        height as f32 - border * 2.0,
                        (radius - border).max(0.0),
                    );
                    let color = if inner {
                        palette.dock_pill
                    } else {
                        palette.border_rgb
                    };
                    let offset = ((y as usize) * width as usize + x as usize) * 4;
                    pixels[offset] = color.2;
                    pixels[offset + 1] = color.1;
                    pixels[offset + 2] = color.0;
                    pixels[offset + 3] = u8::MAX;
                }
            }
        }

        unsafe {
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, design::gdi_rgb(palette.text_primary));
        }
        let mut text_rect = RECT {
            left: padding,
            top: 0,
            right: width.saturating_sub(padding),
            bottom: height,
        };
        unsafe {
            let _ = windows_sys::Win32::Graphics::Gdi::DrawTextW(
                dc,
                text.as_ptr(),
                text_len,
                &raw mut text_rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            // Complete batched GDI drawing before accessing the DIB directly.
            windows_sys::Win32::Graphics::Gdi::GdiFlush();
        }
        // GDI leaves the alpha byte undefined on some DIB implementations.
        // Restore the opaque mask after text rasterization; SourceConstantAlpha
        // below supplies the ghost's uniform translucency.
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), pixels_len) };
        for y in 0..height {
            for x in 0..width {
                let offset = ((y as usize) * width as usize + x as usize) * 4;
                if rounded_contains(
                    x as f32 + 0.5,
                    y as f32 + 0.5,
                    width as f32,
                    height as f32,
                    radius,
                ) {
                    pixels[offset + 3] = u8::MAX;
                } else {
                    pixels[offset + 3] = 0;
                }
            }
        }

        let size = SIZE {
            cx: width,
            cy: height,
        };
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: SURFACE_ALPHA,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let present = unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                std::ptr::null_mut(),
                std::ptr::null(),
                &size,
                dc,
                &source,
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        };
        unsafe {
            SelectObject(dc, old_bitmap);
            DeleteObject(bitmap as _);
            SelectObject(dc, old_font);
            DeleteObject(font as _);
            DeleteDC(dc);
        }
        if !present {
            return false;
        }
        self.size = size;
        self.dpi = dpi;
        self.origin = POINT {
            x: i32::MIN,
            y: i32::MIN,
        };
        true
    }

    fn position(&mut self, point: POINT) -> bool {
        let bounds = monitor_bounds(point);
        if let Some((monitor, _)) = bounds
            && monitor != self.monitor
        {
            let (mut x, mut y) = (0, 0);
            // SAFETY: the monitor is live and both DPI outputs are local.
            if unsafe { GetDpiForMonitor(monitor as _, MDT_EFFECTIVE_DPI, &raw mut x, &raw mut y) }
                == 0
                && x > 0
            {
                let dpi = x as f32 / 96.0;
                if (dpi - self.dpi).abs() > f32::EPSILON {
                    let label = self.label.clone();
                    self.render(&label, self.is_dark, dpi);
                }
            }
            self.monitor = monitor;
        }
        let offset = (POINTER_OFFSET_DIPS * self.dpi).round().max(1.0) as i32;
        let mut origin = POINT {
            x: point.x.saturating_add(offset),
            y: point.y.saturating_add(offset),
        };
        if let Some((_, monitor)) = bounds {
            let right = monitor.right.saturating_sub(self.size.cx);
            let bottom = monitor.bottom.saturating_sub(self.size.cy);
            origin.x = origin.x.clamp(monitor.left, right.max(monitor.left));
            origin.y = origin.y.clamp(monitor.top, bottom.max(monitor.top));
        }
        if origin.x == self.origin.x && origin.y == self.origin.y {
            return true;
        }
        let moved = unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                origin.x,
                origin.y,
                self.size.cx,
                self.size.cy,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            ) != 0
        };
        if moved {
            self.origin = origin;
            unsafe {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        moved
    }
}

impl Drop for WidgetDragGhost {
    fn drop(&mut self) {
        if !self.hwnd.is_null() {
            unsafe {
                DestroyWindow(self.hwnd);
            }
            self.hwnd = std::ptr::null_mut();
        }
    }
}

fn monitor_bounds(point: POINT) -> Option<(usize, RECT)> {
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    if monitor.is_null() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    (unsafe { GetMonitorInfoW(monitor, &raw mut info) } != 0)
        .then_some((monitor as usize, info.rcMonitor))
}

fn rounded_contains(x: f32, y: f32, width: f32, height: f32, radius: f32) -> bool {
    if width <= 0.0 || height <= 0.0 || x < 0.0 || y < 0.0 || x >= width || y >= height {
        return false;
    }
    let radius = radius.min(width * 0.5).min(height * 0.5);
    let nearest_x = x.clamp(radius, width - radius);
    let nearest_y = y.clamp(radius, height - radius);
    let dx = x - nearest_x;
    let dy = y - nearest_y;
    dx * dx + dy * dy <= radius * radius
}

unsafe extern "system" fn widget_drag_ghost_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_SETCURSOR => 1,
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
