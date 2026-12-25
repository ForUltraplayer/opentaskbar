//! Shared reference parity `DockFlyout` window rendered with Slate Neutral + Aurora design tokens.
//!
//! Used across Background Apps (System Tray), Folder Stacks, App Groups, and the catalog widgets.
//! Supports:
//! - Exact `DockFlyout.cs` visuals (`#252B37` dark / `#FFFFFF` light, `14px` padding, 190ms ease-out)
//! - In-place live interactive updates (`show_flyout_live`) for Calendar month/year navigation,
//!   Audio Output/Input continuous slider drag & mute, and Focus/Stopwatch/Countdown timers
//! - Full reference widget blocks: `CalendarGrid`, `Slider`, `Sparkline`, `MetricTiles`, `BadgeRow`,
//!   `StatusHeader`, `Hero`, `ToggleGrid`, `ProgressBar`, `StatRow`, `ActionRow`, `AppRow`, `ButtonBar`
//! - Mouse-wheel vertical scrolling + thin scrollbar thumb + toggle-close suppression.

use opentaskbar_core::i18n as loc;
use opentaskbar_design::d2d::{
    D2dIconBitmapCache, DcD2d, DibBuffer, TextAlign, d2d_color as d2d_rgba, d2d_rect,
    paint_buffered_d2d,
};
use opentaskbar_platform::win32_helpers::{pt_in_rect, set_dwm_u32, set_window_long_ptr};

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE,
};
#[cfg(test)]
use windows_sys::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, DrawTextW, HDC,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_LBUTTON, VK_LEFT, VK_MBUTTON, VK_RBUTTON, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
    VK_UP,
};
use windows_sys::Win32::UI::Shell::DragAcceptFiles;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GWLP_USERDATA, GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, HC_ACTION, HHOOK, HWND_TOPMOST, IDC_ARROW, IDC_HAND,
    IsWindow, KillTimer, LWA_ALPHA, LoadCursorW, MSG, MSLLHOOKSTRUCT, PostMessageW,
    RegisterClassExW, SW_SHOW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetCursor,
    SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowPos, SetWindowsHookExW,
    ShowWindow, TranslateMessage, UnhookWindowsHookEx, WH_MOUSE_LL, WM_ACTIVATE, WM_CHAR, WM_CLOSE,
    WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WindowFromPoint,
};

use super::menu::BorderStyle;
use crate::text_input::{MAX_TEXT_CHARS, normalize_numeric, push_char};
use crate::win32;
use opentaskbar_design::spatial_glass::{
    DCompForeground, FrostedBody, SpatialGlassHost, configure_host_backdrop_window,
};
use opentaskbar_design::{self, Rgb};
use opentaskbar_widgets::telemetry;

use opentaskbar_core::placement::{
    PlacementRequest, PopupAlignment, PopupSide, ScreenRect, place_popup,
};
use opentaskbar_core::wide;

thread_local! {
    /// UI-thread-only cache: the low-level hook never touches this (it only
    /// posts coordinates), so a hung foreign window cannot stall system input.
    static MENU_CLASS_PROBE: RefCell<MenuClassProbe> = const { RefCell::new(MenuClassProbe::empty()) };
    /// Optional physical-pixel widget rect that opened the next flyout via hover.
    /// Consumed once by `show_flyout_impl` to arm hover-leave auto-dismiss.
    pub static NEXT_HOVER_ANCHOR: RefCell<Option<RECT>> = const { RefCell::new(None) };
    /// Optional async wakeup handle consumed once by the next live `show_flyout_impl`.
    static NEXT_LIVE_UPDATE_HANDLE: RefCell<Option<LiveUpdateHandle>> = const { RefCell::new(None) };
    pub static ACTIVE_FLYOUT_HWND: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
}

/// Returns `true` while a modal flyout is active on the dock's UI thread.
#[must_use]
pub fn is_active_flyout_open() -> bool {
    !ACTIVE_FLYOUT_HWND.get().is_null()
}

/// Ends the current modal flyout on the dock's UI thread.
pub fn dismiss_active_flyout() {
    let hwnd = ACTIVE_FLYOUT_HWND.replace(std::ptr::null_mut());
    if !hwnd.is_null() {
        // SAFETY: the modal flyout owns this HWND until its loop unwinds.
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
}

mod accessible;
mod calendar;
mod gallery;
mod input;
mod layout;
mod model;
mod power_mode;
mod render;
mod screen_time_anim;
mod spec;
mod wireless_battery_anim;

pub use self::calendar::CalendarWeeks;
pub use self::gallery::*;
pub use self::input::*;
pub use self::layout::*;
pub(crate) use self::layout::{paragraph_height_px, text_area_height_px};
pub use self::model::*;
pub use self::power_mode::*;
pub use self::render::*;
pub use self::screen_time_anim::*;
pub use self::spec::*;
pub use self::wireless_battery_anim::*;

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "flyout-perf"))]
mod perf_tests;
