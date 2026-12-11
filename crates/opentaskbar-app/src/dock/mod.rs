//! Native Win32 + DirectComposition floating dock window (Hybrid Architecture):
//! - Dock strip runs on pure DirectComposition visual transforms (0-1% GPU at 60-180 FPS)
//! - Settings window runs on demand in GPUI (`--settings`), freeing 100% of GPUI RAM on close
//! - Full multi-monitor support (per-monitor DPI + signed coordinates for left-of-primary screens)
//! - Auto-Hide (`Always` & `Smart` overlap detection) with smooth VSync slide-in/out
//! - Native live DWM window thumbnail previews (`DwmRegisterThumbnail`)
//! - Per-app / Task View / Dock context menus, Shift+Click / Ctrl+Shift+Click / Middle-click / Wheel
//! - File drag-and-drop (`WM_DROPFILES`), Dark/Light/System theme, Clock & CPU/RAM widgets, Show Desktop
//!
//! Edge parity (WS-D): `layout::window_rect_for_edge` places Left/Right docks along the
//! monitor's Y axis, and scroll, magnification, auto-hide, resize, show-desktop strip and
//! edge trigger all follow `DockEdge`. The DirectComposition visual tree is still laid out
//! along X, so a full 90-degree visual rotation of the pill contents remains a follow-up.
//!
//! Integration notes:
//! - Multi-window app clicks activate/cycle windows directly (no picker screen).
//! - `settings::{effective_width, effective_height, effective_top_gap,
//!   effective_bottom_gap, widget_density_for}` are resolved once per settings
//!   load into `EffectiveMetrics` so the mouse hot path never re-reads disk.

#![allow(unused_imports)]

use crate::platform::win32_helpers::set_window_long_ptr;
use std::borrow::Cow;
use std::cmp::Ordering as CmpOrdering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{
    self, AppTheme, AutoHideMode, DockContentAlignment, DockEdge, DockHeightMode, DockSettings,
    DockWidthMode, IconAnimationSettings, IconEffect, MiddleClickAction, StartButtonAction,
    StartButtonPlacement, SurfaceBackground,
};
use opentaskbar_shell::flyout_reposition::FlyoutKind;
use opentaskbar_shell::tracker::{self, RunningWindow};
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionRectangleClip, IDCompositionSurface,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmFlush, DwmGetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MonitorFromWindow, ScreenToClient,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{
    HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
    UnregisterPowerSettingNotification,
};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, UnregisterHotKey, VK_CONTROL, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LBUTTON,
    VK_LEFT, VK_LWIN, VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::Shell::DragAcceptFiles;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CREATESTRUCTW, CS_DBLCLKS, CallNextHookEx,
    ChangeWindowMessageFilterEx, CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW,
    DeregisterShellHookWindow, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, HHOOK, HTCLIENT, HTTRANSPARENT, HWND_BROADCAST, IDC_ARROW, IDC_HAND,
    IDC_SIZEWE, IsIconic, IsWindow, IsWindowVisible, IsZoomed, KillTimer, LoadCursorW, MSG,
    MSGFLT_ALLOW, MSLLHOOKSTRUCT, PBT_POWERSETTINGCHANGE, PostMessageW, PostQuitMessage,
    RegisterClassExW, RegisterShellHookWindow, RegisterWindowMessageW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_CREATE, WM_DESTROY, WM_DROPFILES, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCHITTEST, WM_POWERBROADCAST, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_TIMER, WM_TOUCH, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE, WindowFromPoint,
};

pub mod dcomp;
pub mod dynamic_island;
pub mod layout;
pub mod preview;
pub mod show_desktop;
pub mod tray;
pub mod window_picker;

use self::dcomp::{DcompEngine, PillNodes, ShellGlyph, VisualNode, WidgetInteraction};
use self::dynamic_island::{InputDisposition, IslandInput, IslandState};
use self::layout::{
    BufferedWinKey, CONTENT_EDGE_PAD_DIPS, MAX_FISHEYE_SCALE, SPRING_HIDE_REVEAL, SPRING_HIDE_TUCK,
    SPRING_INDICATOR_ACTIVE, SPRING_INDICATOR_PRESENCE, SPRING_PRESS_DOWN, SPRING_PRESS_RELEASE,
    SPRING_SLIDE, SPRING_TRAILING_HOVER, WinTapAction, WinTapContext, WinTapEvent,
    anchor_from_window_rect, bounce_direction, capture_expansion_budget, centered_shell_rect,
    compute_preview_clearance, compute_safe_lift, compute_slot_extras, content_alignment_offset,
    content_strip_width, cubic_ease_out, drop_targets_recycle_bin, effective_animations_enabled,
    effective_edge, escape_cancels_drag, escape_closes_transient, first_escape_keydown,
    fisheye_enabled, fisheye_target_scale, group_reorder, has_scroll_overflow, hide_offset,
    is_full_screen_on_monitor, is_injected_key_event, keyboard_escape_owns_foreground,
    keyboard_escape_should_route, keyboard_next_index, launch_bounce_dips,
    magnification_expands_dock, restore_hop_dips, revealed_guard_should_hide, section_width,
    shell_gap, show_search_button, show_task_view_button, slot_gap, start_menu_hide_fallback,
    step_scalar_spring, step_shell_spring, use_hover_icon, vsync_tick_allowed, wheel_scroll_step,
    wheel_to_axis_delta, widget_gap, win_key_modifier_pressed, win_key_reveal_allowed,
    win_key_reveal_enabled, win_tap_decide,
};
use self::preview::{PreviewItem, PreviewPopup};
use self::show_desktop::ShowDesktopCorner;
use crate::design;
use crate::platform::icon_cache::{self, RawIcon};
use crate::platform::pins::{self, PinnedApp};
use crate::platform::shell_files;
use crate::platform::tray_host;
use crate::platform::win32::{
    self, AppContextAction, ContextAction, MonitorInfo, RecycleBinAction, TaskViewAction,
    WidgetContextAction,
};
use crate::ui::flyout::{
    FlyoutBlock, FlyoutEdge, FlyoutIcon, FlyoutOptions, FlyoutSpec, LiveEvent, LiveOutcome,
    LiveUpdateHandle,
};
use crate::ui::menu::{self, BorderStyle, MenuEntry};
use crate::ui::settings as settings_ui;
use crate::widgets::{self, HOVER_INTENT_MS, HoverChange, HoverPhase, WidgetRuntime, registry};

use opentaskbar_core::wide;

// Imported names above are shared with the submodules via `use crate::dock::*`.

mod autohide;
pub(crate) mod clipboard_history;
mod effects;
mod flyouts;
mod genie;
mod messages;
mod metrics;
mod monitors;
mod run;
mod shell_buttons;
mod slots;
mod stacks;
mod state;
mod sync;
mod visual;

pub use self::effects::*;
pub use self::messages::*;
pub use self::metrics::*;
pub use self::monitors::*;
pub use self::run::*;
pub use self::shell_buttons::*;
pub use self::slots::*;
pub use self::stacks::*;
pub use self::state::*;

// Shared constants/statics/extern declarations used from several modules.
const VERTICAL_EDGE_GAP: f32 = 5.0;
const TOOLTIP_HEADROOM: f32 = 36.0;
const MAG_HEADROOM: f32 = 26.0;
// The magnification peak is read from `settings.fisheye_intensity.peak()`;
// WS-D's expansion budget trims it to the free pill space at runtime.
/// Stock new-icon and closing-icon lengths. The live values come from
/// `DockSettings::icon_animations` and ride on each slot.
#[cfg(test)]
const CLOSE_DURATION: Duration = Duration::from_millis(240);
const DRAG_THRESHOLD_PX: f32 = 6.0;
const DRAG_MERGE_HOLD_MS: u32 = 220;
const MERGE_TARGET_SCALE: f32 = 1.16;
/// Sentinel badge count rendered as a compact unread red dot (e.g. `• Discord`, `● Slack`).
const UNREAD_DOT_BADGE: u32 = u32::MAX;
/// Max inactive folder snapshots retained alongside active stack pins.
const FOLDER_SNAPSHOT_RECENT_CAP: usize = 8;

const TIMER_POLL: usize = 1;
const TIMER_PREVIEW_SHOW: usize = 2;
const TIMER_PREVIEW_HIDE: usize = 3;
const TIMER_WIDGETS: usize = 4;
const TIMER_PREVIEW_WATCH: usize = 5;
const TIMER_WINDOW_CLOSE: usize = 6;
/// Fast close-watcher cadence while a close animation or recent window transition is active.
const WINDOW_CLOSE_FAST_MS: u32 = 50;
/// Steady-state fallback close-watcher cadence (4 Hz); `HSHELL_WINDOWDESTROYED` handles instant closes.
const WINDOW_CLOSE_IDLE_MS: u32 = 250;
/// Hold `TIMER_WINDOW_CLOSE` at `WINDOW_CLOSE_FAST_MS` briefly after a window transition settles.
const WINDOW_CLOSE_FAST_HOLD: Duration = Duration::from_millis(600);
const TIMER_WIDGET_ANIM: usize = 7;
const TIMER_REVEALED_GUARD: usize = 8;
const TIMER_HOVER_INTENT: usize = 10;
/// `DockMetrics.AutoHideDelayMs`: delayed hide after the pointer leaves.
const TIMER_HIDE_DELAY: usize = 11;
/// Watchdog resuming suspended global hotkeys if the Settings hotkey recorder dies mid-capture.
const TIMER_HOTKEY_CAPTURE: usize = 12;
/// One-shot hold timer for dragging a pinned icon onto the center 40% merge zone of another pin.
const TIMER_DRAG_MERGE: usize = 13;
/// Runs the slow shell work once a live resize has stopped changing the size.
const TIMER_SIZE_SETTLE: usize = 14;
const SIZE_SETTLE_MS: u32 = 250;
/// One-shot follow-up scan after `HSHELL_WINDOWCREATED`: creation arrives
/// before the new window is visible/titled, so the immediate snapshot misses it.
const TIMER_WINDOW_CREATION: usize = 15;
/// One-shot repaint of a seconds clock at the next wall-clock second; the
/// general `TIMER_WIDGETS` refresh is too coarse (2 s) for a seconds display.
const TIMER_CLOCK_SECOND: usize = 16;
/// One-shot fullscreen recheck shortly after a fullscreen change notice: an exclusive
/// fullscreen app finishes its display mode switch after it is activated.
const TIMER_FULLSCREEN_RECHECK: usize = 17;
const FULLSCREEN_RECHECK_MS: u32 = 300;

/// `GUID_SESSION_DISPLAY_STATUS` (`{2B84C20E-AD23-4DDF-93DB-05FFBD7EFCA5}`).
const GUID_SESSION_DISPLAY_STATUS: windows_sys::core::GUID =
    windows_sys::core::GUID::from_u128(0x2b84c20e_ad23_4ddf_93db_05ffbd7efca5);
const HSHELL_WINDOWCREATED_CODE: usize = 0x0001;
const HSHELL_WINDOWDESTROYED_CODE: usize = 0x0002;
const HSHELL_WINDOWACTIVATED_CODE: usize = 0x0004;
const HSHELL_RUDEAPPACTIVATED_CODE: usize = 0x8004;
const HSHELL_REDRAW_CODE: usize = 0x0006;
/// Amber of the attention cue, after Windows' flashing taskbar button.
const ATTENTION_AMBER: design::Rgb = (0xff, 0x9f, 0x0a);
/// Opacity of the amber tile behind an icon that asks for attention.
const ATTENTION_TILE_ALPHA: f32 = 0.4;
const HSHELL_FLASH_CODE: usize = 0x8006;
const RESIZE_EDGE_DIPS: f32 = 8.0;
const SCROLL_EDGE_W_DIPS: f32 = 28.0;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_MOUSEHWHEEL: u32 = 0x020E;
const WM_APP_VSYNC: u32 = WM_APP + 1;
const WM_APP_ICONS: u32 = WM_APP + 2;
const WM_APP_PREVIEW_LEAVE: u32 = WM_APP + 3;
const WM_APP_WINKEY_REVEAL: u32 = WM_APP + 4;
/// Idle-side settings reload: keeps disk I/O and the full DComp rebuild out of
/// the hover/mouse/timer hot path.
const WM_APP_SETTINGS_RELOAD: u32 = WM_APP + 5;
/// `WH_MOUSE_LL` posts only the cursor point; the UI thread hit-tests it against
/// its own dock rects (no `WindowFromPoint` from a low-level hook).
const WM_APP_WHEEL_ROUTE: u32 = WM_APP + 6;
/// EVENT_SYSTEM_ALERT queue drain: refresh notification badges on every dock.
const WM_APP_NOTIFICATION_BADGE: u32 = WM_APP + 7;
/// Posted by Search / Control Center open paths. The UI thread resolves the
/// per-monitor anchor and schedules the reposition worker; the open path only
/// posts, so it never blocks on settings I/O or shell animation frames.
const WM_APP_SHELL_FLYOUT: u32 = WM_APP + 8;
/// Window enumeration reply ready; drain it without waiting for TIMER_POLL.
const WM_APP_WINDOW_SNAPSHOT: u32 = WM_APP + 9;

/// Owner messages that must continue to run while the tray flyout holds
/// the dock's mutable state in its nested message loop.
pub(crate) fn tray_flyout_owner_message(message: u32, wparam: usize) -> bool {
    matches!(
        message,
        WM_APP_WINDOW_SNAPSHOT | WM_APP_ICONS | WM_APP_VSYNC
    ) || (message == WM_TIMER && matches!(wparam, TIMER_POLL | TIMER_WINDOW_CREATION))
        || (message != 0 && message == SHELLHOOK_MSG.load(std::sync::atomic::Ordering::Relaxed))
}

pub(crate) fn tray_flyout_owner_activation_message(message: u32, wparam: usize) -> bool {
    message != 0
        && message == SHELLHOOK_MSG.load(std::sync::atomic::Ordering::Relaxed)
        && matches!(
            wparam,
            HSHELL_WINDOWACTIVATED_CODE | HSHELL_RUDEAPPACTIVATED_CODE
        )
}
/// Start-menu state change posted from the WinEvent hook (WS-D): wakes hidden
/// docks instantly on Start open/close and re-asserts the topmost Z-order.
const WM_APP_START_MENU_STATE: u32 = WM_APP + 10;
const WM_HOTKEY: u32 = 0x0312;
const WM_CLOSE: u32 = 0x0010;
const HOTKEY_LAUNCHER_ID: i32 = 0x4F01;
const HOTKEY_DOCK_ID: i32 = 0x4F02;
/// Optional global hotkeys, registered only when bound in `DockSettings::extra`.
const HOTKEY_ISLAND_TOGGLE: i32 = 0x4F03;
/// `(hotkey id, DockSettings::extra key)` of the optional global hotkeys.
const EXTRA_HOTKEYS: [(i32, &str); 1] = [(HOTKEY_ISLAND_TOGGLE, "IslandToggleHotkey")];
const ALL_HOTKEY_IDS: [i32; 3] = [HOTKEY_LAUNCHER_ID, HOTKEY_DOCK_ID, HOTKEY_ISLAND_TOGGLE];
/// Background folder snapshot scan finished; drained into `DockState::folder_snapshots`.
const WM_APP_FOLDER_SNAPSHOT: u32 = WM_APP + 0x22;
/// Recycle bin worker completed; redraw the cached icon immediately.
const WM_APP_RECYCLE_BIN_REFRESH: u32 = WM_APP + 0x25;
/// Posted by [`escape_cancel_hook`] on a real Escape key-down. The dock rarely
/// owns `WM_KEYDOWN` during a slot drag (`WM_MOUSEACTIVATE` returns
/// `MA_NOACTIVATE`), so this is the only reliable Escape delivery mid-drag.
/// `0x26` is the next free private slot (`0x20..=0x25` are taken).
const WM_APP_DOCK_ESCAPE: u32 = WM_APP + 0x26;
/// Alone Win-key tap intercepted by the LL hook (`wparam` = monitor handle
/// snapshotted at keydown): the dock on that monitor toggles Start through
/// the button path, so keyboard opens never take Explorer's centering path.
const WM_APP_WINKEY_START_TOGGLE: u32 = WM_APP + 0x30;
const WM_APP_TRAY_ACTIVATE: u32 = WM_APP + 0x2E;
/// Rebuild theme-dependent surfaces outside the synchronous Windows broadcast.
const WM_APP_SYSTEM_THEME_CHANGED: u32 = WM_APP + 0x2F;
/// Folder snapshot cache TTL for stack hover tooltips and instant stack flyout opens.
const FOLDER_SNAPSHOT_TTL: Duration = Duration::from_secs(15);
/// Maximum retries after an initial icon extraction miss (`1.5s -> 5s -> 15s -> 45s`).
const ICON_RETRY_MAX_ATTEMPTS: u8 = 4;
const ICON_RETRY_BACKOFF_MS: [u64; 4] = [1_500, 5_000, 15_000, 45_000];
/// Integration menu ids live above every dock/app menu id so a native command
/// can never be mistaken for a dock context action.
const NATIVE_APP_MENU_ID_BASE: u32 = 7000;
const GROUP_FLYOUT_ROW_ID_BASE: u32 = 100;
/// Folder-stack flyout: footer "Open in File Explorer" button and item rows.
const STACK_FLYOUT_OPEN_FOLDER_ID: u32 = 1;
const STACK_FLYOUT_ROW_ID_BASE: u32 = 100;
/// The scroll viewport sits 1 DIP inside each pill edge (`vp_left = pill_left + 1`).
/// The pill must include both insets or a dock that fits on screen reports a
/// bogus 2 DIP overflow (and a right scroll chevron) at rest.
const VIEWPORT_INSET_DIPS: f32 = 1.0;
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
/// Runtime-resolved settings applied once per settings load (never on the mouse
/// hot path). The core `effective_*` functions own the resolution; the dock
/// caches their answers so a 1000 Hz mouse stream never re-reads disk.
/// Registered `WM_APP_SETTINGS_RELOAD` value, shared by every dock window.
static RELOAD_MSG: AtomicU32 = AtomicU32::new(0);
/// Registered `OpenTaskBarHotkeyCapture` broadcast message (Settings hotkey recorder).
static HOTKEY_CAPTURE_MSG: AtomicU32 = AtomicU32::new(0);
/// Registered Win32 `"SHELLHOOK"` message for `HSHELL_FLASH` / `HSHELL_WINDOWACTIVATED`.
static SHELLHOOK_MSG: AtomicU32 = AtomicU32::new(0);
/// Set when monitor topology settings or native display/DPI notifications require
/// `dock::run()` to recreate dock windows without restarting.
static REBUILD_DOCKS: AtomicBool = AtomicBool::new(false);
thread_local! {
    /// HWND currently owning the global hotkeys (only the primary dock registers).
    static HOTKEY_OWNER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// True while the GPUI Settings hotkey recorder has suspended global hotkeys.
    static HOTKEYS_SUSPENDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
thread_local! {
    static WIN_KEY_ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Active `WH_KEYBOARD_LL` hook handle on the dock UI thread (null when Win-key reveal is off).
    pub(super) static KEYBOARD_HOOK: std::cell::Cell<HHOOK> =
        const { std::cell::Cell::new(std::ptr::null_mut()) };

    /// Physical left button must still be down when an Escape cancels a drag;
    /// the flag then survives until that release is answered and swallowed.
    static ESCAPE_DRAG_CANCELLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// One-shot latch swallowing exactly one follow-up click after an
    /// Escape-cancelled drag, including a release whose `WM_LBUTTONDOWN` was
    /// swallowed. Cleared by the next real press or window teardown.
    static ESCAPE_CLICK_LATCH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Prevents re-entrant `&mut DockState` aliasing when modal flyouts/menus or
    /// synchronous Win32 callbacks (`SetWindowPos`) dispatch messages back to the
    /// *same* dock window. HWND-keyed so a second dock on this UI thread is not
    /// blocked by the first one's modal loop.
    static DOCK_WNDPROC_ACTIVE: std::cell::RefCell<Vec<usize>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// A VSync tick re-entering the guard is re-posted at most once; a second
    /// re-entry must be dropped instead of ping-ponging forever, and recorded here
    /// so the outermost `DockWndProcGuard::drop` delivers one recovery tick and
    /// `tick_pending` can never wedge `true` after a modal menu or flyout.
    static VSYNC_REPOST_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static VSYNC_DROPPED_HWNDS: std::cell::RefCell<Vec<usize>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// Active dock window handles on this UI thread for `WH_MOUSE_LL` wheel routing.
    static DOCK_HWNDS: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Dynamic Island windows that also receive the hook's wheel route. Kept apart
    /// from `DOCK_HWNDS` so islands never get the dock's private `WM_APP` messages.
    static ISLAND_WHEEL_HWNDS: std::cell::RefCell<Vec<usize>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Registers a Dynamic Island window (created on this dock UI thread) for
/// `WH_MOUSE_LL` wheel routing, so wheel input reaches the `WS_EX_NOACTIVATE`
/// island even when Windows "scroll inactive windows" is off.
pub(super) fn register_island_wheel_hwnd(hwnd: usize) {
    ISLAND_WHEEL_HWNDS.with(|list| {
        let mut list = list.borrow_mut();
        if hwnd != 0 && !list.contains(&hwnd) {
            list.push(hwnd);
        }
    });
}

pub(super) fn unregister_island_wheel_hwnd(hwnd: usize) {
    ISLAND_WHEEL_HWNDS.with(|list| list.borrow_mut().retain(|&h| h != hwnd));
}

const EVENT_SYSTEM_ALERT: u32 = 0x0010;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;
const OBJID_WINDOW: i32 = 0;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
#[link(name = "user32")]
unsafe extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        hmod: HMODULE,
        callback: Option<WinEventProc>,
        id_process: u32,
        id_thread: u32,
        flags: u32,
    ) -> HANDLE;
    fn UnhookWinEvent(hook: HANDLE) -> i32;
}

/// Alert queue `(exe_path, hwnd)` and per-executable counts shared by the WinEvent
/// callback and the dock UI threads. The callback only records a path/hwnd and posts
/// a message; no badge surface is created off-thread.
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WTS_SESSION_LOGOFF: u32 = 2;
const WTS_SESSION_LOCK: u32 = 7;
const WTS_SESSION_UNLOCK: u32 = 8;

#[link(name = "wtsapi32")]
unsafe extern "system" {
    fn WTSRegisterSessionNotification(hWnd: HWND, dwFlags: u32) -> bool;
    fn WTSUnRegisterSessionNotification(hWnd: HWND) -> bool;
}

/// Chooses the `TIMER_WINDOW_CLOSE` cadence: off when suspended or no live windows,
/// 50 ms during close/open transitions (and briefly afterwards), 250 ms in steady state.
pub(crate) fn desired_window_close_timer_ms(
    suspended: bool,
    has_live_windows: bool,
    has_active_transition: bool,
    fast_until: Option<Instant>,
    now: Instant,
) -> Option<u32> {
    if suspended || (!has_live_windows && !has_active_transition) {
        return None;
    }
    if has_active_transition || fast_until.is_some_and(|deadline| now < deadline) {
        Some(WINDOW_CLOSE_FAST_MS)
    } else {
        Some(WINDOW_CLOSE_IDLE_MS)
    }
}

/// Minimum spacing between working-set trims. `K32EmptyWorkingSet` pages everything
/// out only for the pages to soft-fault back in, so repeated trims would churn CPU
/// for no RAM win; popups and settings rebuilds coalesce into one trim per interval.
pub(crate) const WORKING_SET_TRIM_INTERVAL: Duration = Duration::from_secs(45);

/// Process-wide timestamp of the last accepted working-set trim.
static LAST_WORKING_SET_TRIM: Mutex<Option<Instant>> = Mutex::new(None);

/// Pure decision core of [`maybe_trim_working_set`]: a trim requested at `now` is
/// due when no earlier trim happened within [`WORKING_SET_TRIM_INTERVAL`].
pub(crate) fn working_set_trim_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|previous| now.duration_since(previous) >= WORKING_SET_TRIM_INTERVAL)
}

/// Escape routing/cancel policy, kept testable next to the dock state.
#[cfg(test)]
mod escape_policy_tests {
    use crate::dock::layout::{
        cancel_state_after_drag, click_after_drag_cancel, escape_cancels_drag,
        first_escape_keydown, keyboard_escape_owns_foreground, keyboard_escape_should_route,
    };

    const VK_ESCAPE_CODE: u32 = 0x1B;

    #[test]
    fn escape_only_cancels_while_a_gesture_is_active() {
        assert!(escape_cancels_drag(true));
        assert!(!escape_cancels_drag(false));
    }

    #[test]
    fn click_suppression_latch_swallows_exactly_the_next_release() {
        assert!(!click_after_drag_cancel(true));
        assert!(click_after_drag_cancel(false));
    }

    #[test]
    fn cancel_restores_the_pre_drag_order_without_committing_the_preview() {
        let begin = vec![
            "app:b".to_owned(),
            "app:a".to_owned(),
            "widget:Clock".to_owned(),
        ];
        assert_eq!(cancel_state_after_drag(&begin), begin);
        // A preview-only order is never returned by the cancel helper.
        assert_ne!(
            cancel_state_after_drag(&begin),
            vec![
                "app:a".to_owned(),
                "app:b".to_owned(),
                "widget:Clock".to_owned()
            ]
        );
    }

    #[test]
    fn hook_routes_only_real_escape_keystrokes() {
        assert!(keyboard_escape_should_route(
            true,
            false,
            VK_ESCAPE_CODE,
            VK_ESCAPE_CODE,
            false,
            false
        ));
        assert!(!keyboard_escape_should_route(
            false,
            false,
            VK_ESCAPE_CODE,
            VK_ESCAPE_CODE,
            false,
            false
        ));
        assert!(!keyboard_escape_should_route(
            true,
            true,
            VK_ESCAPE_CODE,
            VK_ESCAPE_CODE,
            false,
            false
        ));
        assert!(!keyboard_escape_should_route(
            true,
            false,
            0x0D,
            VK_ESCAPE_CODE,
            false,
            false
        ));
        assert!(!keyboard_escape_should_route(
            true,
            false,
            VK_ESCAPE_CODE,
            VK_ESCAPE_CODE,
            true,
            false
        ));
        assert!(!keyboard_escape_should_route(
            true,
            false,
            VK_ESCAPE_CODE,
            VK_ESCAPE_CODE,
            false,
            true
        ));
        // Bounded burst scan: the first Escape in a multi-key burst wins.
        let burst = [VK_ESCAPE_CODE as u16; 6];
        assert_eq!(
            first_escape_keydown(&burst, VK_ESCAPE_CODE as u16, 16),
            Some(0)
        );
        assert_eq!(first_escape_keydown(&burst, VK_ESCAPE_CODE as u16, 0), None);
        assert_eq!(
            first_escape_keydown(&[0x41, 0x42, 0x1B, 0x1B], 0x1B, 16),
            Some(2)
        );
        assert_eq!(first_escape_keydown(&[0x41, 0x42], 0x1B, 16), None);
    }

    #[test]
    fn hook_never_duplicates_escape_for_same_thread_windows() {
        // Dock/island/settings windows pump on the hook thread itself.
        assert!(keyboard_escape_owns_foreground(7, 7, 42, 42));
        // A different thread (including another process) is not ours here.
        assert!(!keyboard_escape_owns_foreground(7, 8, 42, 42));
        assert!(!keyboard_escape_owns_foreground(7, 7, 43, 42));
        assert!(!keyboard_escape_owns_foreground(0, 7, 0, 42));
    }
}

/// Throttled working-set trim for popup teardown and settled settings rebuilds.
/// The transient D2D/DComp/GDI pages a flyout, context menu or full dock rebuild
/// touched are reclaimed once per [`WORKING_SET_TRIM_INTERVAL`] at most, so the
/// idle dock keeps its 0-FPS / zero-commit profile and never trim-thrashes.
/// Call sites: `dynamic_island::ModalFlyoutGuard` drop (flyout close),
/// `reassert_taskbar_hidden_after_modal` (context-menu close) and the tail of
/// `reload_settings_live` (rebuild settled).
pub(crate) fn maybe_trim_working_set() {
    // Hold the guard across the trim so concurrent dock UI threads cannot trim twice.
    let mut last = LAST_WORKING_SET_TRIM
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Instant::now();
    if !working_set_trim_due(*last, now) {
        return;
    }
    *last = Some(now);
    win32::trim_working_set();
    drop(last);
}

/// `CF_HDROP` is placed on the clipboard by Explorer's OLE file drag. Used by
/// the Dynamic Island shelf drag zone to recognise an external file drag.
/// (The dock's former 450 ms bring-to-front gesture was removed: it could
/// only fire during internal icon drags, where clipboard CF_HDROP presence
/// is sticky state from earlier copies.)
const CF_HDROP: u32 = 15;

#[link(name = "user32")]
unsafe extern "system" {
    fn IsClipboardFormatAvailable(format: u32) -> i32;
}
#[link(name = "shell32")]
unsafe extern "system" {
    fn SHFileOperationW(op: *mut ShFileOpStructW) -> i32;
}

#[cfg(test)]
mod tests;
