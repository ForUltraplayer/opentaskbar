//! Transient, click-through visual feedback for a cross-surface widget drag.
//!
//! The ghost is deliberately independent from `DockState` and the Dynamic
//! Island renderer. It is a small layered popup owned by the current UI
//! thread, so starting a drag does not create a worker, timer, or compositor
//! surface. The widget snapshot is painted once at drag start with the same
//! chip renderers as the source surface (see
//! [`DcompEngine::render_widget_drag_bitmap`]); pointer moves only reposition
//! the already-painted window.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]

use std::cell::RefCell;

use opentaskbar_core::settings::DockSettings;
use opentaskbar_core::wide;
use opentaskbar_design as design;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, HWND_TOPMOST, MA_NOACTIVATE,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SetWindowPos, ShowWindow,
    ULW_ALPHA, UpdateLayeredWindow, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_SETCURSOR, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::dcomp::{ChipChrome, DcompEngine, WidgetChipSpec};
use crate::widgets::island_system::SystemPill;

const CLASS_NAME: &str = "OpenTaskBarWidgetDragGhost";
/// The snapshot is presented opaque so the source widget's colours, theme
/// surface and text keep their exact values over any backdrop.
const SURFACE_ALPHA: u8 = 255;

thread_local! {
    static GHOST: RefCell<Option<WidgetDragGhost>> = const { RefCell::new(None) };
}

/// What the ghost depicts for a dragged widget.
#[derive(Clone)]
pub(crate) enum WidgetGhostContent {
    /// The chip painter used by the Dock (horizontal or side strip) and the Island.
    Chip {
        spec: WidgetChipSpec,
        vertical: bool,
    },
    /// The Island's compact System & Controls capsule.
    SystemPill(SystemPill),
}

/// Everything needed to repaint the dragged widget at another monitor DPI.
#[derive(Clone)]
pub(crate) struct WidgetGhostFrame {
    pub(crate) widget_id: String,
    pub(crate) content: WidgetGhostContent,
    /// Surface box in DIPs, before the horizontal Dock fit scale.
    pub(crate) size_dips: (f32, f32),
    /// Effective DPI of the source surface (monitor scale × user scale).
    pub(crate) dpi: f32,
    /// Raw monitor scale at the source, so another monitor's effective DPI can
    /// be derived from the same user scale.
    pub(crate) raw_dpi: f32,
    /// Horizontal Dock chip fit scale; `1.0` for the Island and vertical Docks.
    pub(crate) fit: f32,
    pub(crate) is_dark: bool,
    pub(crate) chrome: ChipChrome,
    pub(crate) border_rgb: Option<design::Rgb>,
    pub(crate) border_width_dips: f32,
    /// Only the vertical chip needs the settings for its icon resolution.
    pub(crate) settings: DockSettings,
}

/// Starts the pointer ghost for a widget drag from `frame`'s snapshot.
///
/// The first call on a UI thread creates the popup lazily and paints the
/// snapshot. The popup is never activated; the caller decides when it becomes
/// visible ([`set_visible`]) and it is clamped to the monitor containing `point`.
pub(crate) fn begin(point: POINT, engine: &DcompEngine, frame: WidgetGhostFrame) -> bool {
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
        let dpi = frame.dpi;
        let raw_dpi = frame.raw_dpi;
        ghost.frame = Some(frame);
        ghost.monitor_dpi = raw_dpi;
        if !ghost.render(engine, dpi) {
            ghost.frame = None;
            return false;
        }
        // Place before showing so the popup never flashes at a stale origin.
        // The caller decides initial visibility from the pointer's surface.
        ghost.position(point, Some(engine))
    })
}

/// Moves the existing ghost to a physical screen point without rebuilding its
/// bitmap, unless the pointer entered a monitor with another DPI. Returns
/// `false` when no ghost is active or the native move fails.
pub(crate) fn update(point: POINT, engine: Option<&DcompEngine>) -> bool {
    GHOST.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return false;
        };
        slot.as_mut()
            .is_some_and(|ghost| ghost.position(point, engine))
    })
}

/// Shows or hides the ghost while keeping its snapshot for the next surface.
pub(crate) fn set_visible(visible: bool) {
    GHOST.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut()
            && let Some(ghost) = slot.as_mut()
        {
            ghost.set_visible(visible);
        }
    });
}

/// Destroys the transient popup and releases its native HWND and bitmap.
pub(crate) fn end() {
    GHOST.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            slot.take();
        }
    });
}

struct WidgetDragGhost {
    hwnd: HWND,
    image: Option<super::dcomp::ChipDragBitmap>,
    size: SIZE,
    /// Raw monitor scale of the current bitmap, before the user's Dock/Island scale.
    monitor_dpi: f32,
    /// Raw scale whose repaint already failed; retried only on another monitor.
    failed_dpi: Option<f32>,
    origin: POINT,
    monitor: usize,
    frame: Option<WidgetGhostFrame>,
    visible: bool,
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
            image: None,
            size: SIZE { cx: 1, cy: 1 },
            monitor_dpi: 0.0,
            failed_dpi: None,
            origin: POINT {
                x: i32::MIN,
                y: i32::MIN,
            },
            monitor: 0,
            frame: None,
            visible: false,
        })
    }

    fn render(&mut self, engine: &DcompEngine, surface_dpi: f32) -> bool {
        let Some(frame) = self.frame.as_ref() else {
            return false;
        };
        let Ok(image) = engine.render_widget_drag_bitmap(frame, surface_dpi) else {
            return false;
        };
        let (width, height) = image.size();
        let size = SIZE {
            cx: width.min(i32::MAX as u32) as i32,
            cy: height.min(i32::MAX as u32) as i32,
        };
        // Present first: a failed upload must keep the previous bitmap/size
        // pair so the window never resizes around stale content.
        if !self.present(&image, size) {
            return false;
        }
        self.image = Some(image);
        self.size = size;
        self.origin = POINT {
            x: i32::MIN,
            y: i32::MIN,
        };
        true
    }

    fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        unsafe {
            ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    fn present(&self, image: &super::dcomp::ChipDragBitmap, size: SIZE) -> bool {
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: SURFACE_ALPHA,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: the DIB DC and its selected bitmap are owned by `image` and
        // stay alive for this call; `size` is their exact pixel size.
        unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                std::ptr::null_mut(),
                std::ptr::null(),
                &size,
                image.hdc(),
                &source,
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }

    fn position(&mut self, point: POINT, engine: Option<&DcompEngine>) -> bool {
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
                let raw = x as f32 / 96.0;
                // Sub-pixel tolerance: the stored raw scale can differ from the
                // monitor query by float rounding, but real DPI steps never do.
                if (raw - self.monitor_dpi).abs() <= 0.01 {
                    self.monitor = monitor;
                } else if let Some(engine) = engine {
                    if self.failed_dpi == Some(raw) {
                        // Already failed for this monitor: keep the last good
                        // bitmap instead of repainting on every pointer move.
                        self.monitor = monitor;
                    } else if let Some(frame) = self.frame.as_ref() {
                        // Keep the user's Dock/Island scale: effective DPI is
                        // the raw monitor scale times the source multiplier.
                        let user_scale = frame.dpi / frame.raw_dpi.max(0.01);
                        if self.render(engine, raw * user_scale) {
                            self.monitor_dpi = raw;
                            self.failed_dpi = None;
                            self.monitor = monitor;
                        } else {
                            self.failed_dpi = Some(raw);
                            self.monitor = monitor;
                        }
                    }
                }
                // Without an engine (release path) the monitor stays unmarked,
                // so a later move retries when an engine is available.
            } else {
                self.monitor = monitor;
            }
        }
        // The pointer stays at the widget's center, matching the lifted item it
        // replaces, and the popup never leaves the monitor under the pointer.
        let mut origin = POINT {
            x: point.x.saturating_sub(self.size.cx / 2),
            y: point.y.saturating_sub(self.size.cy / 2),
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
        // SAFETY: the popup belongs to this thread; the size is its bitmap's.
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
        }
        moved
    }
}

impl Drop for WidgetDragGhost {
    fn drop(&mut self) {
        self.image = None;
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
