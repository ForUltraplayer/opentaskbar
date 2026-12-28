//! Store-safe forwarding of a user-initiated tray right-click to Explorer's
//! real notification area through Microsoft UI Automation.
//!
//! This path needs no `Shell_NotifyIcon` observer, so it is the tray menu route
//! for Microsoft Store builds (where `live_tray`'s `Shell_TrayWnd` spy is
//! compiled out) and a fallback in community builds when `live_tray` holds no
//! registration for an app. It never creates windows, intercepts messages,
//! reads another process's memory or changes UIPI message filters.
//!
//! 1. Explorer's tray hosts are located read-only: the primary `Shell_TrayWnd`
//!    (verified to belong to `explorer.exe` and to be visible), its classic
//!    `TrayNotifyWnd` child, and an *open* overflow flyout
//!    (`TopLevelWindowForOverflowXamlIsland` on Windows 11,
//!    `NotifyIconOverflowWindow` on Windows 10).
//! 2. One cached `FindAll` per host lists the tray buttons. Windows 11 XAML
//!    hosts contribute only `SystemTray.*` buttons (never taskbar app buttons);
//!    classic hosts contribute their toolbar buttons.
//! 3. A button is chosen only when it is the *unique* best match for the app's
//!    tooltip, display name or executable stem, so an ambiguous tray never
//!    receives a click meant for another icon.
//! 4. The click is forwarded only when the button is on screen:
//!    - XAML buttons get `IUIAutomationElement3::ShowContextMenu`, the same
//!      route as the keyboard context-menu key. Synthesized `WM_RBUTTON*`
//!      messages are not used there: XAML islands take pointer input through
//!      their `InputSite` window, and a posted click on `Shell_TrayWnd` itself
//!      could open the taskbar's own menu instead of the icon's.
//!    - Classic `ToolbarWindow32` buttons get a targeted
//!      `WM_RBUTTONDOWN`/`WM_RBUTTONUP` pair in the toolbar's client
//!      coordinates, which the Win32 toolbar hit-tests like a real click.
//!
//! A hidden taskbar, a closed overflow flyout, an off-screen or empty button
//! rectangle, or a missing match returns a non-forwarded outcome so the
//! caller's framework callbacks and Dock fallback menu can run. If UIA times
//! out before dispatch starts, the worker is cancelled before fallback; if
//! dispatch already started, the caller suppresses its fallback to avoid a
//! second menu. All UIA work happens on a short-lived MTA worker bounded by
//! [`FORWARD_TIMEOUT`], so a hung Explorer can never freeze the dock.
#![cfg(windows)]

use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationElement3,
    IUIAutomationInvokePattern, TreeScope_Descendants, UIA_BoundingRectanglePropertyId,
    UIA_ButtonControlTypeId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
    UIA_InvokePatternId, UIA_IsOffscreenPropertyId, UIA_NamePropertyId,
};
use windows::core::Interface;
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, MONITOR_DEFAULTTONULL, MonitorFromPoint};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput,
    VK_CONTROL, VK_LBUTTON, VK_MENU, VK_RBUTTON, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumChildWindows, FindWindowExW, GetClassNameW, GetClientRect,
    GetCursorPos, GetSystemMetrics, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WindowFromPoint,
};

use crate::com::ComApartment;
use crate::live_tray::process_image_path;
use crate::win32_helpers::{pt_in_rect, wide};

/// Upper bound the caller waits for the UIA worker before falling back.
pub const FORWARD_TIMEOUT: Duration = Duration::from_millis(2_500);
/// UIA connection/transaction timeout, kept below [`FORWARD_TIMEOUT`].
const UIA_TIMEOUT_MS: u32 = 1_500;
/// Minimum name length; exact non-Latin tooltips can be shorter.
const MIN_KEY_CHARS: usize = 3;
/// `MK_RBUTTON` key-state flag for the synthesized `WM_RBUTTONDOWN`.
const MK_RBUTTON: usize = 0x0002;
const MK_LBUTTON: usize = 0x0001;
/// Identifies the mouse input forwarded to a verified native tray icon so
/// the originating app's outside-click observer can ignore its own input.
pub const NATIVE_TRAY_INPUT_TAG: usize = 0x4f54_5452;

const TASKBAR_CLASS: &str = "Shell_TrayWnd";
const TRAY_NOTIFY_CLASS: &str = "TrayNotifyWnd";
const XAML_OVERFLOW_CLASS: &str = "TopLevelWindowForOverflowXamlIsland";
const CLASSIC_OVERFLOW_CLASS: &str = "NotifyIconOverflowWindow";
const TOOLBAR_CLASS: &str = "ToolbarWindow32";
const XAML_BRIDGE_CLASS: &str = "Windows.UI.Composition.DesktopWindowContentBridge";
/// Class prefix of Windows 11 XAML notification-area buttons
/// (`SystemTray.NormalButton` and friends).
const XAML_TRAY_BUTTON_PREFIX: &str = "SystemTray.";

/// Identity hints of the tray icon whose Explorer button should be right-clicked.
#[derive(Clone, Copy, Debug)]
pub struct ExplorerTrayTarget<'a> {
    /// Current or registered tooltip text.
    pub tooltip: Option<&'a str>,
    /// Stable display name (PE description or file stem).
    pub name: &'a str,
    /// Executable path; its file stem is a secondary match key.
    pub exe_path: &'a str,
    /// Owning process, granted foreground rights for its popup menu (`0` if unknown).
    pub pid: u32,
    /// Shell-confirmed notification icon owner and identifier, if available.
    pub hwnd: usize,
    pub uid: Option<u32>,
    pub guid: Option<&'a str>,
}

struct RegisteredTrayIcon {
    hwnd: usize,
    uid: Option<u32>,
    guid: Option<String>,
}

/// Outcome of [`forward_explorer_tray_context_menu`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplorerTrayForward {
    /// Explorer received a UIA `ShowContextMenu` request for the matched XAML button.
    MenuRequested,
    /// A matched tray button received a targeted activation or mouse click.
    ClickPosted,
    /// The matched target began handling the request before the wait expired.
    /// The caller must keep the flyout and must not open a competing fallback.
    DispatchPending,
    /// No unique, on-screen Explorer tray button matched the target.
    NotFound,
    /// Explorer's tray or UI Automation was unavailable, or the request timed out.
    Unavailable,
}

impl ExplorerTrayForward {
    /// Whether Explorer took over the right-click (callers must not open a second menu).
    #[must_use]
    pub fn is_forwarded(self) -> bool {
        matches!(
            self,
            Self::MenuRequested | Self::ClickPosted | Self::DispatchPending
        )
    }
}

const FORWARD_PENDING: u8 = 0;
const FORWARD_CANCELLED: u8 = 1;
const FORWARD_DISPATCHING: u8 = 2;

#[derive(Clone, Copy)]
enum TrayAction {
    ContextMenu,
    Primary,
    DoubleClick(POINT),
}

fn begin_forward_dispatch(state: &AtomicU8) -> bool {
    state
        .compare_exchange(
            FORWARD_PENDING,
            FORWARD_DISPATCHING,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_ok()
}

fn cancel_forward_or_detect_dispatch(state: &AtomicU8) -> bool {
    match state.compare_exchange(
        FORWARD_PENDING,
        FORWARD_CANCELLED,
        Ordering::AcqRel,
        Ordering::Acquire,
    ) {
        Ok(_) => false,
        Err(FORWARD_DISPATCHING) => true,
        Err(_) => false,
    }
}

/// UI framework of an Explorer tray host window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrayHostKind {
    /// Windows 11 22H2+ XAML island taskbar or overflow flyout.
    Xaml,
    /// Win32 `ToolbarWindow32` notification area (Windows 10 / 11 21H2).
    Classic,
}

impl TrayHostKind {
    /// Whether a UIA button with `class_name` under this host is a notification icon.
    fn accepts_button(self, class_name: &str) -> bool {
        let xaml_tray_button = class_name.starts_with(XAML_TRAY_BUTTON_PREFIX);
        match self {
            Self::Xaml => xaml_tray_button,
            Self::Classic => !xaml_tray_button,
        }
    }
}

/// Strength of a label match; higher variants win.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum MatchRank {
    /// A name key appears as a standalone word (or CJK substring) inside the
    /// button label (`"Microsoft PowerToys"` for `powertoys`, `"火绒安全"` for `火绒`).
    Contains,
    /// The button's first line starts with a name key at a word boundary
    /// (`"Steam - Online"` for `steam`).
    Prefix,
    /// The button's first line (or full label) equals a name key.
    Name,
    /// The full button label equals the app's tooltip.
    Tooltip,
}

/// Normalized match keys derived from an [`ExplorerTrayTarget`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct MatchKeys {
    tooltip: Option<String>,
    names: Vec<String>,
}

impl MatchKeys {
    fn new(target: &ExplorerTrayTarget<'_>) -> Self {
        let tooltip = target
            .tooltip
            .map(normalize_label)
            .filter(|key| is_specific(key) || is_short_localized_tooltip(key));
        let stem = Path::new(target.exe_path)
            .file_stem()
            .and_then(OsStr::to_str)
            .unwrap_or_default();
        let mut names = Vec::new();
        for raw in [target.name, stem] {
            let key = normalize_label(raw);
            if is_specific(&key) && !names.contains(&key) {
                names.push(key);
            }
        }
        Self { tooltip, names }
    }

    fn is_empty(&self) -> bool {
        self.tooltip.is_none() && self.names.is_empty()
    }

    fn rank(&self, button_label: &str) -> Option<MatchRank> {
        let full = normalize_label(button_label);
        if full.is_empty() {
            return None;
        }
        if self.tooltip.as_deref() == Some(full.as_str()) {
            return Some(MatchRank::Tooltip);
        }
        let head = normalize_label(first_line(button_label));
        if self.names.iter().any(|key| *key == head || *key == full) {
            return Some(MatchRank::Name);
        }
        if self.names.iter().any(|key| starts_with_word(&head, key)) {
            return Some(MatchRank::Prefix);
        }
        self.names
            .iter()
            .any(|key| contains_word(&full, key))
            .then_some(MatchRank::Contains)
    }
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x30FF // Hiragana / Katakana
            | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xAC00..=0xD7AF // Hangul Syllables
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
    )
}

fn has_cjk(key: &str) -> bool {
    key.chars().any(is_cjk)
}

fn is_specific(key: &str) -> bool {
    let len = key.chars().count();
    len >= MIN_KEY_CHARS || (len >= 2 && has_cjk(key))
}

fn is_short_localized_tooltip(key: &str) -> bool {
    key.chars().count() == 2 && key.chars().all(|ch| !ch.is_ascii() && ch.is_alphanumeric())
}

/// Case-folded label with all whitespace runs (including newlines) collapsed.
fn normalize_label(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
}

fn starts_with_word(text: &str, prefix: &str) -> bool {
    let Some(rest) = text.strip_prefix(prefix) else {
        return false;
    };
    let Some(next) = rest.chars().next() else {
        return false;
    };
    !next.is_alphanumeric() || is_cjk(next) || prefix.chars().last().is_some_and(is_cjk)
}

fn contains_word(text: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    if has_cjk(needle) {
        return text.contains(needle);
    }
    let mut start = 0;
    while let Some(offset) = text[start..].find(needle) {
        let idx = start + offset;
        let end = idx + needle.len();
        let left_ok = text[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric() || is_cjk(c));
        let right_ok = text[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() || is_cjk(c));
        if left_ok && right_ok {
            return true;
        }
        start = idx + needle.chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Index of the single best-ranked candidate; `None` when nothing matched or
/// the best rank is shared (ambiguous tray, never guess).
fn select_unique_match(ranks: &[Option<MatchRank>]) -> Option<usize> {
    let best = ranks.iter().flatten().max()?;
    let mut hits = ranks
        .iter()
        .enumerate()
        .filter(|(_, rank)| rank.as_ref() == Some(best));
    let (index, _) = hits.next()?;
    hits.next().is_none().then_some(index)
}

/// Pure snapshot of one Explorer tray button read through UIA.
struct TrayButton {
    label: String,
    rect: RECT,
    offscreen: bool,
    kind: TrayHostKind,
}

impl TrayButton {
    /// Screen centre of a visible, non-empty button; `None` for hidden buttons
    /// (collapsed overflow, auto-hidden or `SW_HIDE` taskbar).
    fn visible_center(&self) -> Option<POINT> {
        if self.offscreen {
            return None;
        }
        rect_center(self.rect)
    }
}

fn rect_center(rect: RECT) -> Option<POINT> {
    let width = rect.right.checked_sub(rect.left)?;
    let height = rect.bottom.checked_sub(rect.top)?;
    (width > 0 && height > 0).then_some(POINT {
        x: rect.left + width / 2,
        y: rect.top + height / 2,
    })
}

/// Converts a screen point to client coordinates of a host whose client area
/// covers `client_on_screen`; `None` when the point lies outside that host.
fn screen_to_client(point: POINT, client_on_screen: RECT) -> Option<POINT> {
    pt_in_rect(&client_on_screen, point.x, point.y).then_some(POINT {
        x: point.x - client_on_screen.left,
        y: point.y - client_on_screen.top,
    })
}

/// `MAKELPARAM(x, y)` for client-coordinate mouse messages.
fn pack_client_lparam(point: POINT) -> LPARAM {
    let x = usize::from(point.x as i16 as u16);
    let y = usize::from(point.y as i16 as u16);
    ((y << 16) | x) as LPARAM
}

/// An Explorer window that hosts notification-area buttons.
#[derive(Clone, Copy, Debug)]
struct TrayHost {
    hwnd: usize,
    kind: TrayHostKind,
}

/// Read-only discovery result for Explorer's notification area.
#[derive(Default)]
struct ExplorerTray {
    pid: u32,
    hosts: Vec<TrayHost>,
    /// Classic `ToolbarWindow32` hosts eligible for a targeted right-click.
    toolbars: Vec<usize>,
}

fn class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 64];
    // SAFETY: bounded UTF-16 buffer with its explicit length.
    let length = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    usize::try_from(length).map_or_else(
        |_| String::new(),
        |length| String::from_utf16_lossy(&buffer[..length]),
    )
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: Win32 validates the handle; `pid` is a valid out parameter.
    unsafe { GetWindowThreadProcessId(hwnd, &raw mut pid) };
    pid
}

fn is_visible(hwnd: HWND) -> bool {
    // SAFETY: read-only visibility query; Win32 validates the handle.
    unsafe { IsWindowVisible(hwnd) != 0 }
}

fn is_explorer_process(pid: u32) -> bool {
    Path::new(&process_image_path(pid))
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"))
}

/// First window of `class` under `parent` (top-level when null) that
/// belongs to `pid`, optionally requiring visibility.
fn find_owned_window(parent: HWND, class: &str, pid: u32, require_visible: bool) -> Option<HWND> {
    let class = wide(class);
    let mut candidate: HWND = std::ptr::null_mut();
    loop {
        // SAFETY: NUL-terminated class name; `candidate` continues the search.
        candidate = unsafe { FindWindowExW(parent, candidate, class.as_ptr(), std::ptr::null()) };
        if candidate.is_null() {
            return None;
        }
        if window_pid(candidate) == pid && (!require_visible || is_visible(candidate)) {
            return Some(candidate);
        }
    }
}

fn collect_toolbars(parent: HWND, out: &mut Vec<usize>) {
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `lparam` points at the caller's Vec for this synchronous enumeration.
        let out = unsafe { &mut *(lparam as *mut Vec<usize>) };
        if class_name(hwnd) == TOOLBAR_CLASS {
            out.push(hwnd as usize);
        }
        1
    }
    // SAFETY: synchronous enumeration; `out` outlives the callback.
    unsafe { EnumChildWindows(parent, Some(visit), std::ptr::from_mut(out) as LPARAM) };
}

/// Explorer's primary taskbar as `(hwnd, pid)`. Other processes (such as a
/// community build's `live_tray` observer) may own a window of the same class,
/// so every candidate must belong to `explorer.exe`.
fn find_explorer_taskbar() -> Option<(HWND, u32)> {
    let class = wide(TASKBAR_CLASS);
    let own_pid = std::process::id();
    let mut candidate: HWND = std::ptr::null_mut();
    loop {
        // SAFETY: NUL-terminated class name; `candidate` continues the search.
        candidate = unsafe {
            FindWindowExW(
                std::ptr::null_mut(),
                candidate,
                class.as_ptr(),
                std::ptr::null(),
            )
        };
        if candidate.is_null() {
            return None;
        }
        let pid = window_pid(candidate);
        if pid != 0 && pid != own_pid && is_explorer_process(pid) {
            return Some((candidate, pid));
        }
    }
}

fn discover_explorer_tray() -> Option<ExplorerTray> {
    let (taskbar_hwnd, pid) = find_explorer_taskbar()?;
    let mut tray = ExplorerTray {
        pid,
        ..ExplorerTray::default()
    };
    // When Explorer's top-level XAML window is hidden, its UIA tree can be
    // empty even though the content bridge still exposes the notification icons.
    // Use one root per island to avoid counting the same button twice.
    let xaml_root =
        find_owned_window(taskbar_hwnd, XAML_BRIDGE_CLASS, pid, false).unwrap_or(taskbar_hwnd);
    tray.hosts.push(TrayHost {
        hwnd: xaml_root as usize,
        kind: TrayHostKind::Xaml,
    });
    if let Some(notify) = find_owned_window(taskbar_hwnd, TRAY_NOTIFY_CLASS, pid, false) {
        tray.hosts.push(TrayHost {
            hwnd: notify as usize,
            kind: TrayHostKind::Classic,
        });
        collect_toolbars(notify, &mut tray.toolbars);
    }
    for (class, kind, require_visible) in [
        (XAML_OVERFLOW_CLASS, TrayHostKind::Xaml, false),
        (CLASSIC_OVERFLOW_CLASS, TrayHostKind::Classic, true),
    ] {
        if let Some(hwnd) = find_owned_window(std::ptr::null_mut(), class, pid, require_visible) {
            let root = if kind == TrayHostKind::Xaml {
                find_owned_window(hwnd, XAML_BRIDGE_CLASS, pid, false).unwrap_or(hwnd)
            } else {
                hwnd
            };
            tray.hosts.push(TrayHost {
                hwnd: root as usize,
                kind,
            });
            if kind == TrayHostKind::Classic {
                collect_toolbars(hwnd, &mut tray.toolbars);
            }
        }
    }
    (!tray.hosts.is_empty()).then_some(tray)
}

/// Lists the notification-area buttons of every host with one cached UIA
/// `FindAll` per host (a single cross-process round trip each).
fn collect_buttons(
    automation: &IUIAutomation,
    hosts: &[TrayHost],
) -> Option<Vec<(IUIAutomationElement, TrayButton)>> {
    // SAFETY: every call below is a UIA COM call on this thread's apartment;
    // all returned interfaces are owned locally and released on drop.
    unsafe {
        let cache = automation.CreateCacheRequest().ok()?;
        for property in [
            UIA_NamePropertyId,
            UIA_ClassNamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsOffscreenPropertyId,
        ] {
            cache.AddProperty(property).ok()?;
        }
        let condition = automation.CreateTrueCondition().ok()?;
        let mut buttons = Vec::new();
        for host in hosts {
            let Ok(root) = automation.ElementFromHandle(WinHwnd(host.hwnd as *mut _)) else {
                continue;
            };
            let Ok(found) = root.FindAllBuildCache(TreeScope_Descendants, &condition, &cache)
            else {
                continue;
            };
            for index in 0..found.Length().unwrap_or(0) {
                let Ok(element) = found.GetElement(index) else {
                    continue;
                };
                if element.CachedControlType().ok() != Some(UIA_ButtonControlTypeId) {
                    continue;
                }
                let class = element
                    .CachedClassName()
                    .map(|name| name.to_string())
                    .unwrap_or_default();
                if !host.kind.accepts_button(&class) {
                    continue;
                }
                let Ok(rect) = element.CachedBoundingRectangle() else {
                    continue;
                };
                let button = TrayButton {
                    label: element
                        .CachedName()
                        .map(|name| name.to_string())
                        .unwrap_or_default(),
                    rect: RECT {
                        left: rect.left,
                        top: rect.top,
                        right: rect.right,
                        bottom: rect.bottom,
                    },
                    offscreen: element
                        .CachedIsOffscreen()
                        .map_or(true, windows::core::BOOL::as_bool),
                    kind: host.kind,
                };
                buttons.push((element, button));
            }
        }
        Some(buttons)
    }
}

fn is_on_a_monitor(point: POINT) -> bool {
    // SAFETY: pure monitor lookup by value.
    !unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) }.is_null()
}

fn request_context_menu(element: &IUIAutomationElement) -> ExplorerTrayForward {
    let Ok(element) = element.cast::<IUIAutomationElement3>() else {
        return ExplorerTrayForward::Unavailable;
    };
    // SAFETY: UIA call on a live element owned by this apartment.
    if unsafe { element.ShowContextMenu() }.is_ok() {
        ExplorerTrayForward::MenuRequested
    } else {
        ExplorerTrayForward::Unavailable
    }
}

fn client_rect_on_screen(hwnd: HWND) -> Option<RECT> {
    let mut client = RECT::default();
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: valid out parameters; Win32 validates the handle.
    let ok = unsafe {
        GetClientRect(hwnd, &raw mut client) != 0 && ClientToScreen(hwnd, &raw mut origin) != 0
    };
    ok.then_some(RECT {
        left: origin.x,
        top: origin.y,
        right: origin.x + client.right,
        bottom: origin.y + client.bottom,
    })
}

fn post_toolbar_click(toolbars: &[usize], center: POINT, primary: bool) -> ExplorerTrayForward {
    let (down, up, key) = if primary {
        (WM_LBUTTONDOWN, WM_LBUTTONUP, MK_LBUTTON)
    } else {
        (WM_RBUTTONDOWN, WM_RBUTTONUP, MK_RBUTTON)
    };
    for &toolbar in toolbars {
        let toolbar = toolbar as HWND;
        let Some(local) =
            client_rect_on_screen(toolbar).and_then(|rect| screen_to_client(center, rect))
        else {
            continue;
        };
        let lparam = pack_client_lparam(local);
        // SAFETY: plain same-integrity message posts to Explorer's verified
        // tray toolbar; no pointers cross the process boundary.
        let posted = unsafe {
            PostMessageW(toolbar, down, key, lparam) != 0
                && PostMessageW(toolbar, up, 0, lparam) != 0
        };
        return if posted {
            ExplorerTrayForward::ClickPosted
        } else {
            ExplorerTrayForward::Unavailable
        };
    }
    ExplorerTrayForward::Unavailable
}

/// Picks a unique best-ranked button, preferring Windows 11 XAML buttons over
/// legacy Classic toolbar buttons so a duplicate hidden `ToolbarWindow32` entry
/// cannot tie with and suppress the live XAML button.
fn select_preferred_button<'a>(
    buttons: impl IntoIterator<Item = &'a TrayButton>,
    keys: &MatchKeys,
) -> Option<usize> {
    let items: Vec<&TrayButton> = buttons.into_iter().collect();
    let xaml_ranks: Vec<_> = items
        .iter()
        .map(|button| {
            (button.kind == TrayHostKind::Xaml)
                .then(|| keys.rank(&button.label))
                .flatten()
        })
        .collect();
    if let Some(index) = select_unique_match(&xaml_ranks) {
        return Some(index);
    }
    if xaml_ranks.iter().any(Option::is_some) {
        return None;
    }
    let classic_ranks: Vec<_> = items
        .iter()
        .map(|button| {
            (button.kind == TrayHostKind::Classic)
                .then(|| keys.rank(&button.label))
                .flatten()
        })
        .collect();
    select_unique_match(&classic_ranks)
}

fn pointer_still_at(source: POINT) -> bool {
    let mut current = POINT::default();
    // SAFETY: current is a valid cursor position out parameter; key state is read-only.
    unsafe {
        GetCursorPos(&raw mut current) != 0
            && current.x == source.x
            && current.y == source.y
            && [VK_LBUTTON, VK_RBUTTON, VK_CONTROL, VK_SHIFT, VK_MENU]
                .iter()
                .all(|&key| GetAsyncKeyState(i32::from(key)) >= 0)
    }
}

fn absolute_mouse_position(point: POINT, desktop: RECT) -> Option<(i32, i32)> {
    if !pt_in_rect(&desktop, point.x, point.y) {
        return None;
    }
    let width = i64::from(desktop.right) - i64::from(desktop.left);
    let height = i64::from(desktop.bottom) - i64::from(desktop.top);
    if width <= 0 || height <= 0 {
        return None;
    }
    let x = i64::from(point.x) - i64::from(desktop.left);
    let y = i64::from(point.y) - i64::from(desktop.top);
    Some((
        (((2 * x + 1) * 32_768) / width).min(65_535) as i32,
        (((2 * y + 1) * 32_768) / height).min(65_535) as i32,
    ))
}

/// UIA Invoke is a single activation, not a double-click. When a registration
/// is unavailable, forward the user's explicit double-click to a visible,
/// uniquely matched native Explorer button with its documented clickable point.
fn double_click_native_button(
    automation: &IUIAutomation,
    element: &IUIAutomationElement,
    source: POINT,
    explorer_pid: u32,
    is_current: &impl Fn() -> bool,
) -> ExplorerTrayForward {
    let mut clickable = windows::Win32::Foundation::POINT::default();
    // SAFETY: UIA interfaces are confined to the initialized worker apartment,
    // and clickable is a valid out parameter.
    if !unsafe { element.GetClickablePoint(&raw mut clickable) }
        .is_ok_and(windows::core::BOOL::as_bool)
    {
        return ExplorerTrayForward::NotFound;
    }
    let point = POINT {
        x: clickable.x,
        y: clickable.y,
    };
    let hit_matches = || {
        // SAFETY: both hit tests are read-only UI queries on this apartment.
        unsafe {
            window_pid(WindowFromPoint(point)) == explorer_pid
                && automation
                    .ElementFromPoint(clickable)
                    .and_then(|hit| automation.CompareElements(element, &hit))
                    .is_ok_and(windows::core::BOOL::as_bool)
        }
    };
    click_native_point(point, source, hit_matches, is_current, true)
}

/// Forward only while the actual Windows notification button remains at the
/// verified point; the first click may dismiss the native overflow.
fn click_native_point(
    point: POINT,
    source: POINT,
    hit_matches: impl Fn() -> bool,
    is_current: &impl Fn() -> bool,
    double_click: bool,
) -> ExplorerTrayForward {
    if !hit_matches() {
        return ExplorerTrayForward::NotFound;
    }
    // SAFETY: screen metrics and the window hit-test are read-only.
    let desktop = unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        RECT {
            left,
            top,
            right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    };
    let Some(destination) = absolute_mouse_position(point, desktop) else {
        return ExplorerTrayForward::NotFound;
    };
    let Some(origin) = absolute_mouse_position(source, desktop) else {
        return ExplorerTrayForward::Unavailable;
    };
    if !is_current() || !pointer_still_at(source) {
        return ExplorerTrayForward::Unavailable;
    }
    let mouse_input = |(dx, dy), dw_flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                dwFlags: dw_flags,
                dwExtraInfo: NATIVE_TRAY_INPUT_TAG,
                ..MOUSEINPUT::default()
            },
        },
    };
    let move_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    // SendInput inserts events in order and may deliver a short prefix of the
    // batch. Callers must compare the count and release a delivered LEFTDOWN
    // so a partial injection cannot leave the button held or be reported as a
    // completed click.
    let send_batch = |inputs: &[INPUT]| -> u32 {
        // SAFETY: the caller verified the target; every batch is a short stack
        // array of INPUT values passed with their exact size.
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        }
    };
    let release_left_button = |mouse_input: &dyn Fn((i32, i32), u32) -> INPUT| {
        let release = [mouse_input((0, 0), MOUSEEVENTF_LEFTUP)];
        send_batch(&release);
    };
    let restore_pointer = |mouse_input: &dyn Fn((i32, i32), u32) -> INPUT| {
        if pointer_still_at(point) {
            let restore = [mouse_input(origin, move_flags)];
            // SAFETY: restore the original pointer only if the user has not moved it.
            send_batch(&restore);
        }
    };
    let first_click = [
        mouse_input(destination, move_flags),
        mouse_input((0, 0), MOUSEEVENTF_LEFTDOWN),
        mouse_input((0, 0), MOUSEEVENTF_LEFTUP),
    ];
    let sent = send_batch(&first_click);
    if sent == 0 {
        return ExplorerTrayForward::Unavailable;
    }
    if sent < first_click.len() as u32 {
        // A prefix was delivered: 1 = pointer move only, 2 = move + LEFTDOWN
        // with the button still held. Release any held button before leaving;
        // only a completed down/up pair counts as a delivered click.
        let delivered_click = sent >= 2;
        if delivered_click {
            release_left_button(&mouse_input);
        }
        restore_pointer(&mouse_input);
        return if delivered_click {
            ExplorerTrayForward::ClickPosted
        } else {
            ExplorerTrayForward::Unavailable
        };
    }
    if !double_click {
        restore_pointer(&mouse_input);
        return ExplorerTrayForward::ClickPosted;
    }
    // The first click may open a window and make the tray disappear. Never
    // send the second click to whatever happens to be underneath it.
    std::thread::sleep(Duration::from_millis(30));
    if pointer_still_at(point)
        && is_current()
        && hit_matches()
        && pointer_still_at(point)
        && is_current()
    {
        let second_click = [
            mouse_input((0, 0), MOUSEEVENTF_LEFTDOWN),
            mouse_input((0, 0), MOUSEEVENTF_LEFTUP),
        ];
        // SAFETY: the target and pointer were checked again immediately above.
        let sent_second = send_batch(&second_click);
        if sent_second == 1 {
            // LEFTDOWN was delivered without its LEFTUP; release it now.
            release_left_button(&mouse_input);
        }
    }
    restore_pointer(&mouse_input);
    // A click was already delivered. Do not dispatch a second route on failure.
    ExplorerTrayForward::ClickPosted
}

/// Only open native overflow hosts may receive a registered-icon `SendInput`
/// click. `Shell_TrayWnd` is excluded because `Shell_NotifyIconGetRect` can
/// return `S_FALSE` with the overflow chevron's rect inside the taskbar.
fn is_registered_overflow_host_class(class: &str) -> bool {
    matches!(class, XAML_OVERFLOW_CLASS | CLASSIC_OVERFLOW_CLASS)
}

fn registered_overflow_point(
    icon: &RegisteredTrayIcon,
    target_pid: u32,
    explorer_pid: u32,
) -> Option<POINT> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor};
    if icon.hwnd != 0 && window_pid(icon.hwnd as HWND) != target_pid {
        return None;
    }
    let rect = crate::tray_host::notification_icon_rect(icon.hwnd, icon.uid, icon.guid.as_deref())?;
    let point = rect_center(rect)?;
    // SAFETY: read-only hit test. The collapsed chevron, taskbar, other windows
    // and offscreen buttons must never receive the forwarded mouse gesture.
    let root = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
    if root.is_null()
        || !is_visible(root)
        || window_pid(root) != explorer_pid
        || !is_registered_overflow_host_class(&class_name(root))
    {
        return None;
    }
    Some(point)
}

struct IconTarget<'a> {
    keys: &'a MatchKeys,
    pid: u32,
    registration: &'a RegisteredTrayIcon,
}

fn find_and_forward(
    tray: &ExplorerTray,
    target: IconTarget<'_>,
    dispatch_state: &AtomicU8,
    action: TrayAction,
    source: POINT,
    is_current: &impl Fn() -> bool,
) -> ExplorerTrayForward {
    let keys = target.keys;
    let target_pid = target.pid;
    let registration = target.registration;
    let try_registered_click = |click_source: POINT, double_click: bool, already_claimed: bool| {
        if !pointer_still_at(click_source) {
            return None;
        }
        let point = registered_overflow_point(registration, target_pid, tray.pid)?;
        if !is_current()
            || !pointer_still_at(click_source)
            || (!already_claimed && !begin_forward_dispatch(dispatch_state))
        {
            return Some(ExplorerTrayForward::Unavailable);
        }
        // SAFETY: Explorer and the application own the verified notification icon.
        unsafe {
            AllowSetForegroundWindow(tray.pid);
            if target_pid != 0 {
                AllowSetForegroundWindow(target_pid);
            }
        }
        Some(click_native_point(
            point,
            click_source,
            || {
                registered_overflow_point(registration, target_pid, tray.pid)
                    .is_some_and(|current| current.x == point.x && current.y == point.y)
            },
            is_current,
            double_click,
        ))
    };
    let primary_fallback = |already_claimed: bool, fallback: ExplorerTrayForward| {
        if matches!(action, TrayAction::Primary) {
            try_registered_click(source, false, already_claimed).unwrap_or(fallback)
        } else {
            fallback
        }
    };
    // Double-click cannot use UIA Invoke, so check a verified overflow icon
    // directly by registration identity first. Primary activation prefers
    // non-intrusive UIA Invoke below and only falls back to SendInput if
    // Invoke is unavailable or fails.
    if let TrayAction::DoubleClick(double_source) = action
        && let Some(outcome) = try_registered_click(double_source, true, false)
    {
        return outcome;
    }
    let Some(_apartment) = ComApartment::mta() else {
        return primary_fallback(false, ExplorerTrayForward::Unavailable);
    };
    // SAFETY: COM is initialized on this worker thread by `_apartment`.
    let automation: windows::core::Result<IUIAutomation> =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) };
    let Ok(automation) = automation else {
        return primary_fallback(false, ExplorerTrayForward::Unavailable);
    };
    if let Ok(bounded) = automation.cast::<IUIAutomation2>() {
        // SAFETY: plain UIA client configuration calls. Failure keeps the
        // default timeouts, which the caller's own deadline still bounds.
        unsafe {
            let _: windows::core::Result<()> = bounded.SetConnectionTimeout(UIA_TIMEOUT_MS);
            let _: windows::core::Result<()> = bounded.SetTransactionTimeout(UIA_TIMEOUT_MS);
        }
    }
    let Some(buttons) = collect_buttons(&automation, &tray.hosts) else {
        return primary_fallback(false, ExplorerTrayForward::Unavailable);
    };
    let Some((element, button)) =
        select_preferred_button(buttons.iter().map(|(_, button)| button), keys)
            .and_then(|index| buttons.get(index))
    else {
        return primary_fallback(false, ExplorerTrayForward::NotFound);
    };
    if matches!(action, TrayAction::DoubleClick(_)) && button.visible_center().is_none() {
        return ExplorerTrayForward::NotFound;
    }
    // XAML buttons invoke `IUIAutomationElement3::ShowContextMenu` directly and
    // do not need an on-screen click point (important when `Shell_TrayWnd` is
    // hidden via `SW_HIDE` and UIA marks its buttons as offscreen). Only
    // Classic `ToolbarWindow32` hosts require screen-to-client coordinates.
    let classic_center = match button.kind {
        TrayHostKind::Xaml => None,
        TrayHostKind::Classic => {
            let Some(center) = button
                .visible_center()
                .filter(|point| is_on_a_monitor(*point))
            else {
                return primary_fallback(false, ExplorerTrayForward::NotFound);
            };
            Some(center)
        }
    };
    if !is_current() || dispatch_state.load(Ordering::Acquire) != FORWARD_PENDING {
        return ExplorerTrayForward::Unavailable;
    }
    // Explorer forwards the click to the app, which then opens its popup menu;
    // both need the foreground right the user's click gave this process.
    // SAFETY: grants foreground permission to the verified Explorer process
    // and the target app only.
    if !begin_forward_dispatch(dispatch_state) {
        return ExplorerTrayForward::Unavailable;
    }
    unsafe {
        AllowSetForegroundWindow(tray.pid);
        if target_pid != 0 {
            AllowSetForegroundWindow(target_pid);
        }
    }
    if let TrayAction::DoubleClick(double_source) = action {
        return double_click_native_button(
            &automation,
            element,
            double_source,
            tray.pid,
            is_current,
        );
    }
    let primary = matches!(action, TrayAction::Primary);
    match button.kind {
        TrayHostKind::Xaml if primary => {
            // SAFETY: The matched button and pattern are owned by this COM apartment.
            let invoked = unsafe {
                element
                    .GetCurrentPattern(UIA_InvokePatternId)
                    .and_then(|pattern| pattern.cast::<IUIAutomationInvokePattern>())
                    .and_then(|pattern| pattern.Invoke())
            };
            if invoked.is_ok() {
                ExplorerTrayForward::ClickPosted
            } else {
                primary_fallback(true, ExplorerTrayForward::Unavailable)
            }
        }
        TrayHostKind::Xaml => request_context_menu(element),
        TrayHostKind::Classic => {
            let Some(center) = classic_center else {
                return primary_fallback(true, ExplorerTrayForward::NotFound);
            };
            post_toolbar_click(&tray.toolbars, center, primary)
        }
    }
}

/// Forwards a user-initiated right-click on a Dock tray row to the matching
/// button in Explorer's real notification area, so the app opens its own tray
/// menu exactly as for a click on the Windows taskbar.
///
/// Uses bounded UI Automation requests and may reveal the native overflow
/// once if the target is unavailable in the initial search.
pub fn forward_explorer_tray_context_menu(target: &ExplorerTrayTarget<'_>) -> ExplorerTrayForward {
    forward_with_overflow_retry(target, TrayAction::ContextMenu, None, || true)
}

/// Invokes the uniquely matched native Explorer notification icon.
pub fn forward_explorer_tray_primary_activation(
    target: &ExplorerTrayTarget<'_>,
    source: POINT,
    is_current: impl Fn() -> bool + Send + Sync + 'static,
) -> ExplorerTrayForward {
    forward_with_overflow_retry(target, TrayAction::Primary, Some(source), is_current)
}

/// Forward an explicit double-click to Explorer's actual tray button. If the
/// overflow has not been opened yet, reveal it once and retry discovery.
pub fn forward_explorer_tray_double_click(
    target: &ExplorerTrayTarget<'_>,
    source: POINT,
    is_current: impl Fn() -> bool + Send + Sync + 'static,
) -> ExplorerTrayForward {
    forward_with_overflow_retry(
        target,
        TrayAction::DoubleClick(source),
        Some(source),
        is_current,
    )
}

fn current_cursor_pos() -> Option<POINT> {
    let mut source = POINT::default();
    // SAFETY: source is a valid cursor position out parameter.
    (unsafe { GetCursorPos(&raw mut source) } != 0).then_some(source)
}

fn forward_with_overflow_retry(
    target: &ExplorerTrayTarget<'_>,
    action: TrayAction,
    source: Option<POINT>,
    is_current: impl Fn() -> bool + Send + Sync + 'static,
) -> ExplorerTrayForward {
    // A target without any matchable identity can never match in the taskbar
    // or overflow; fail fast before querying pointer state or touching Explorer.
    let keys = MatchKeys::new(target);
    if keys.is_empty() {
        return ExplorerTrayForward::NotFound;
    }
    let Some(source) = source.or_else(current_cursor_pos) else {
        return ExplorerTrayForward::Unavailable;
    };
    let current = Arc::new(is_current);
    let check = Arc::clone(&current);
    let outcome = forward_explorer_tray(target, keys.clone(), action, source, move || check());
    let retryable = outcome == ExplorerTrayForward::NotFound
        || (matches!(action, TrayAction::DoubleClick(_))
            && outcome == ExplorerTrayForward::Unavailable);
    if !retryable || !current() || !pointer_still_at(source) {
        return outcome;
    }
    let Some((_, pid)) = find_explorer_taskbar() else {
        return ExplorerTrayForward::Unavailable;
    };
    let visible_overflow = || {
        [XAML_OVERFLOW_CLASS, CLASSIC_OVERFLOW_CLASS]
            .iter()
            .any(|class| find_owned_window(std::ptr::null_mut(), class, pid, true).is_some())
    };
    if !visible_overflow() {
        opentaskbar_shell::taskbar::open_tray_overflow();
        let start = Instant::now();
        while !visible_overflow() {
            if start.elapsed() >= Duration::from_millis(700)
                || !current()
                || !pointer_still_at(source)
            {
                return ExplorerTrayForward::Unavailable;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    forward_explorer_tray(target, keys, action, source, move || current())
}

fn forward_explorer_tray(
    target: &ExplorerTrayTarget<'_>,
    keys: MatchKeys,
    action: TrayAction,
    source: POINT,
    is_current: impl Fn() -> bool + Send + 'static,
) -> ExplorerTrayForward {
    let Some(tray) = discover_explorer_tray() else {
        return ExplorerTrayForward::Unavailable;
    };
    let dispatch_state = Arc::new(AtomicU8::new(FORWARD_PENDING));
    let worker_dispatch_state = Arc::clone(&dispatch_state);
    let target_pid = target.pid;
    let registration = RegisteredTrayIcon {
        hwnd: target.hwnd,
        uid: target.uid,
        guid: target.guid.map(str::to_owned),
    };
    let (sender, receiver) = mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new()
        .name("opentaskbar-explorer-tray".to_owned())
        .spawn(move || {
            let outcome = find_and_forward(
                &tray,
                IconTarget {
                    keys: &keys,
                    pid: target_pid,
                    registration: &registration,
                },
                &worker_dispatch_state,
                action,
                source,
                &is_current,
            );
            // The caller may have stopped waiting; a closed channel is expected then.
            let _: Result<(), _> = sender.send(outcome);
        });
    if spawned.is_err() {
        return ExplorerTrayForward::Unavailable;
    }
    match receiver.recv_timeout(FORWARD_TIMEOUT) {
        Ok(outcome) => outcome,
        Err(_) if cancel_forward_or_detect_dispatch(&dispatch_state) => {
            ExplorerTrayForward::DispatchPending
        }
        Err(_) => ExplorerTrayForward::Unavailable,
    }
}

#[cfg(test)]
#[path = "../tests/unit/explorer_tray_tests.rs"]
mod tests;
