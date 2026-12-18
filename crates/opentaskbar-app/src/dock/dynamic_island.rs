//! Native Win32 + DirectComposition Dynamic Island window & multi-display manager.
//!
//! Mirrors `Views/Windows/DynamicIslandManager.cs` and `DynamicIslandWindow.xaml.cs`:
//! - One top-edge island per connected display with assigned widgets, either a `Notch`
//!   (flush with the monitor top, rounded bottom corners) or a `Floating` capsule
//! - `Paged` (one widget per page) or `Strip` (several widgets side by side) layouts with
//!   symmetric `‹`/`›` navigation, clickable page dots, pointer drag/swipe, horizontal
//!   wheel / `Shift`+wheel paging and Left/Right keys when hovered
//! - A rich, live expanded detail card for every widget (`WidgetRuntime::island_detail_spec`)
//! - Per-display widget ordering (`DynamicIslandWidgetOrders`), placement context menus,
//!   desktop-only visibility mode, and fullscreen app suppression.
//!
//! The island shares the dock's single `WidgetRuntime` (see [`SharedRuntime`]): no second
//! set of GPU/stats/audio/SMTC/HTTP/Bluetooth/AI pollers runs per monitor, and timer
//! widgets (Stopwatch, Countdown, Focus) show one state in dock and island alike.
//! Surfaces are cached per page/chrome/detail key, hidden islands do no rendering work,
//! and an idle island issues zero DirectComposition commits.
//!
//! Smart behavior (N4): `DynamicIslandIdleMode` `Full`, `Minimal` (a slim resting capsule with
//! the `DynamicIslandClosedDisplay` line, live waveform and privacy dots) or `Closed` (hidden
//! until an edge hover, the global toggle hotkey, a file drag or a transient overlay), hover
//! expand, auto-close, pinning (`Ctrl+P` / pin button), follow-mouse (one window relocated
//! between monitors) and `DynamicIslandScale`. One lazily allocated overlay node shows the
//! transient N1 system HUDs and O5 notification pills, in that
//! priority. The services behind them (HUD monitor, notification mirror, privacy probe,
//! to-do polls) ride the visibility timer of a single owner island; disabled
//! features arm no timers.

#![allow(unused_imports)]

use crate::platform::win32_helpers::set_window_long_ptr;
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use opentaskbar_core::dynamic_island as policy;
use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{
    self, DockSettings, DynamicIslandClosedDisplay, DynamicIslandIdleMode, DynamicIslandLayout,
    DynamicIslandStyle,
};
use windows::Win32::Graphics::DirectComposition::IDCompositionRectangleClip;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    MONITOR_DEFAULTTONEAREST, MonitorFromPoint, ScreenToClient,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE,
    TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK, VK_CONTROL, VK_END, VK_ESCAPE, VK_HOME, VK_LBUTTON,
    VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows_sys::Win32::UI::Shell::DragAcceptFiles;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GWLP_USERDATA, GetCursorPos,
    GetWindowLongPtrW, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM,
    IsIconic, IsWindow, KillTimer, LoadCursorW, MA_ACTIVATE, MA_NOACTIVATE, RegisterClassExW,
    RegisterWindowMessageW, SW_HIDE, SW_RESTORE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
    WM_CAPTURECHANGED, WM_CHAR, WM_DESTROY, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_RBUTTONUP,
    WM_SETCURSOR, WM_TIMER, WM_TOUCH, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::dcomp::{
    ChipChrome, DcompEngine, IslandButton, IslandChromeRender, IslandDetailRender,
    IslandOverlayButton, IslandOverlayContent, IslandOverlayRender, VisualNode, WidgetChipSpec,
    WidgetInteraction, capsule_clip_inset_px,
};
use super::layout::{
    ISLAND_ANIM_MS, WheelDedup, WheelSource, cubic_ease_out, effective_animations_enabled,
};
use crate::design::{self, Rgb};
use crate::platform::hud_monitor::{HudEvent, HudMonitor};
use crate::platform::notification_listener::{IslandNotification, NotificationMirror};
use crate::platform::privacy_dots::PrivacyProbe;
use crate::platform::win32::{self, ForegroundProbe, MonitorInfo, WidgetContextAction};
use crate::ui::settings as settings_ui;
use crate::widgets::{self, IslandDetailSpec, WidgetRuntime, registry};

// All geometry comes from the reference vectors in `opentaskbar_core::dynamic_island::geometry`.
use opentaskbar_core::dynamic_island::geometry as island_geo;

use opentaskbar_core::wide;

thread_local! {
    /// Reference-counted depth of modal flyouts currently pumping a nested Win32
    /// message loop on this UI thread while a caller holds `&mut WidgetRuntime`
    /// (or `&mut DockState` / `&mut DynamicIslandWindow`).
    static MODAL_FLYOUT_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Re-entrancy guard for `island_wnd_proc`, preventing nested Win32 callbacks
    /// (modal flyouts, context menus, `SetWindowPos`, `ReleaseCapture`) from
    /// creating a second `&mut DynamicIslandWindow`.
    static IN_ISLAND_WNDPROC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// N9 privacy bitmask published by the owner island (`bit 0` mic, `bit 1` camera).
    static PRIVACY_BITS: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

mod accessible;
mod atmosphere;
pub(crate) mod card_kit;
mod detail_model;
mod geometry;
mod input;
mod model;
pub(crate) mod motion;
mod render;
mod strip;
mod suspension;
mod tooltip;

pub(crate) use self::accessible::*;
pub use self::atmosphere::*;
pub(crate) use self::detail_model::*;
pub use self::geometry::*;
pub use self::input::*;
pub use self::model::*;
pub use self::render::*;
pub use self::strip::*;

#[cfg(test)]
mod tests;
