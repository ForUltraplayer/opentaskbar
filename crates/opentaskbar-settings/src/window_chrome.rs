#![allow(clippy::not_unsafe_ptr_arg_deref)] // `HWND` parameters are opaque Win32 handles, not Rust pointers.
#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::manual_midpoint)]
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context as TaskContext, Poll, Waker};

use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GWL_STYLE, GetPropW, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, HTBORDER, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
    HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, ICON_BIG, ICON_SMALL, IMAGE_ICON,
    IsIconic, IsWindowVisible, IsZoomed, LR_DEFAULTCOLOR, LoadImageW, PostMessageW, RemovePropW,
    SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SW_RESTORE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetPropW,
    SetWindowPos, ShowWindow, WM_APP, WM_DISPLAYCHANGE, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE,
    WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST, WM_SETICON, WM_SETTINGCHANGE, WM_THEMECHANGED,
    WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};

use opentaskbar_platform::win32_helpers::{set_window_long_ptr, wide};

pub(crate) fn is_remote_session() -> bool {
    // SAFETY: SM_REMOTESESSION is a read-only system metric with no pointer arguments.
    unsafe { GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_REMOTESESSION) != 0 }
}

/// Window property that marks the live Settings HWND (cross-process, via a global atom).
pub const SETTINGS_WINDOW_PROP: &str = "OpenTaskbarSettingsWindow";
/// Per-session named mutex owned by the running `--settings` process.
pub const SETTINGS_MUTEX_NAME: &str = r"Local\OpenTaskbar.SettingsWindow";
/// `SetWindowSubclass` id for the non-client subclass.
pub const NC_SUBCLASS_ID: usize = 0x4F54_4E43; // "OTNC"
/// Private message (WM_APP range; GPUI only uses WM_USER-based ids) that re-runs
/// WM_NCCALCSIZE from the message loop after the subclass is installed.
pub const WM_APP_REFRAME: u32 = WM_APP + 0x0A11;
/// Application icon resource id embedded in `OpenTaskBar.exe` (`1 ICON "OpenTaskBar.ico"`).
pub const APP_ICON_RESOURCE_ID: usize = 1;
pub const ERROR_ALREADY_EXISTS: u32 = 183;

// `windows-sys` gates `CreateMutexW` behind `Win32_Security` (not enabled), so bind it
// directly; a null `SECURITY_ATTRIBUTES` pointer is all we ever pass.
#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "CreateMutexW"]
    fn create_mutex_w(
        attributes: *const core::ffi::c_void,
        initial_owner: i32,
        name: *const u16,
    ) -> isize;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WindowChanges {
    pub display: bool,
    pub theme: bool,
}

#[derive(Default)]
struct WindowChangeState {
    pending: WindowChanges,
    closed: bool,
    waker: Option<Waker>,
}

/// Coalesced async signal woken by Windows broadcasts on the Settings HWND without
/// blocking any GPUI executor worker thread.
static WINDOW_CHANGE_STATE: Mutex<WindowChangeState> = Mutex::new(WindowChangeState {
    pending: WindowChanges {
        display: false,
        theme: false,
    },
    closed: false,
    waker: None,
});

/// Resets the signal when a new Settings window opens.
pub(crate) fn reset_window_change_signal() {
    if let Ok(mut state) = WINDOW_CHANGE_STATE.lock() {
        *state = WindowChangeState::default();
    }
}

/// Resolves with accumulated changes or None once the Settings window closes.
pub(crate) fn next_window_change() -> impl Future<Output = Option<WindowChanges>> {
    struct NextWindowChange;

    impl Future for NextWindowChange {
        type Output = Option<WindowChanges>;

        fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
            let Ok(mut state) = WINDOW_CHANGE_STATE.lock() else {
                return Poll::Ready(None);
            };
            if state.closed {
                return Poll::Ready(None);
            }
            if state.pending.display || state.pending.theme {
                return Poll::Ready(Some(std::mem::take(&mut state.pending)));
            }
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }

    NextWindowChange
}

pub(crate) fn notify_window_change(change: WindowChanges) {
    let waker = WINDOW_CHANGE_STATE.lock().ok().and_then(|mut state| {
        if state.closed {
            return None;
        }
        state.pending.display |= change.display;
        state.pending.theme |= change.theme;
        state.waker.take()
    });
    if let Some(waker) = waker {
        waker.wake();
    }
}

pub(crate) fn clear_window_change_subscriber() {
    let waker = WINDOW_CHANGE_STATE.lock().ok().and_then(|mut state| {
        state.closed = true;
        state.waker.take()
    });
    if let Some(waker) = waker {
        waker.wake();
    }
}

/// `RtlGetVersion` build >= 22000 (manifest-independent), cached for the process.
pub fn is_windows_11() -> bool {
    opentaskbar_platform::win32_helpers::is_windows_11()
}

/// GPUI creates non-resizable `WindowKind::Normal` HWNDs with `WS_SYSMENU | WS_MINIMIZEBOX`
/// (and on Windows 10 can leave native `WS_CAPTION` chrome active), which causes Windows 11
/// DWM to ignore `DWMWCP_ROUND` and causes Windows 10 to paint faint native `— □ ×` caption
/// buttons behind GPUI's custom titlebar. Switching the fixed-size borderless dialog to
/// `WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX` (clearing `WS_CAPTION | WS_THICKFRAME | WS_BORDER
/// | WS_DLGFRAME` while preserving `WS_VISIBLE` and GPUI's `WS_EX_APPWINDOW |
/// WS_EX_NOREDIRECTIONBITMAP`) suppresses native caption bleed-through on Windows 10 and
/// enables native Win11 `DWMWCP_ROUND` corner clipping and drop shadow while keeping taskbar,
/// Alt-Tab, minimize, and titlebar drag working cleanly just like `menu.rs`.
pub fn ensure_roundable_style(hwnd: HWND) {
    // SAFETY: reading and updating the style flags of our own live window.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let updated = (style & !(WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME))
        | WS_POPUP
        | WS_SYSMENU
        | WS_MINIMIZEBOX;
    if updated != style {
        set_window_long_ptr(hwnd, GWL_STYLE, updated as isize);
    }
}

/// Applies Windows 11 rounded corners, suppresses the DWM border, and extends the glass
/// frame across the whole client area so transparent swapchain corners never turn black.
pub fn apply_dwm_chrome(hwnd: HWND) {
    if !is_windows_11() {
        return;
    }
    let corner = DWMWCP_ROUND;
    let border = DWMWA_COLOR_NONE;
    // No frame extension into the client area: with -1 sheet-of-glass margins DWM
    // paints its frame band inside the window (an inset ~frame-thickness outline
    // around the content, most visible at the rounded corners). The accent policy
    // is already disabled above, so transparent corner pixels composite over the
    // desktop instead of turning black.
    let margins = MARGINS {
        cxLeftWidth: 0,
        cxRightWidth: 0,
        cyTopHeight: 0,
        cyBottomHeight: 0,
    };
    // SAFETY: plain DWM attribute writes on a live HWND with correctly sized values.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corner as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&border as *const u32).cast(),
            size_of::<u32>() as u32,
        );
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

/// GPUI's `WM_NCCALCSIZE` handler insets `frame_thickness` (~8 px) on the left, right and
/// bottom even for non-resizable windows, exposing the class' black background brush as a
/// sharp skirt around the rounded surface. Returning 0 without touching `rgrc[0]` (when not
/// maximized) makes the client area cover the full window rect; `WM_NCHITTEST` suppresses
/// `WS_THICKFRAME` resize borders so the dialog stays fixed-size.
unsafe extern "system" fn nc_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        // SAFETY: `hwnd` is a live window on this thread.
        WM_NCCALCSIZE if wparam != 0 && unsafe { IsZoomed(hwnd) } == 0 => 0,
        WM_NCHITTEST => {
            // SAFETY: forwarding to GPUI's window proc first preserves HTCAPTION drag
            // regions while stripping resize edge hit-tests introduced by WS_THICKFRAME.
            let hit = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            if matches!(
                hit as u32,
                HTLEFT
                    | HTRIGHT
                    | HTTOP
                    | HTTOPLEFT
                    | HTTOPRIGHT
                    | HTBOTTOM
                    | HTBOTTOMLEFT
                    | HTBOTTOMRIGHT
                    | HTBORDER
            ) {
                HTCLIENT as LRESULT
            } else {
                hit
            }
        }
        WM_APP_REFRAME => {
            // Runs from the Win32 message loop (outside any GPUI `App` borrow), so the
            // WM_SIZE this triggers reaches GPUI's resize callback and the viewport grows
            // to the full window rect. Re-apply DWM attributes right after SWP_FRAMECHANGED
            // so DWM picks up `DWMWCP_ROUND` against the updated `GWL_STYLE`.
            // SAFETY: frame-only SetWindowPos on our own live window.
            unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                // GPUI caches its logical viewport size from creation-time WM_SIZE
                // messages. The frame change above grows the client area without a
                // window-size change, so no WM_SIZE follows and GPUI keeps the
                // smaller inset viewport, leaving a frame-thickness skirt on the
                // right/bottom edges. A 1 px size nudge forces real WM_SIZE
                // messages so GPUI adopts the full client size.
                let mut rect = RECT::default();
                if GetWindowRect(hwnd, &mut rect) != 0 {
                    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        rect.left,
                        rect.top,
                        w + 1,
                        h + 1,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        rect.left,
                        rect.top,
                        w,
                        h,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
            apply_dwm_chrome(hwnd);
            0
        }
        WM_DISPLAYCHANGE => {
            notify_window_change(WindowChanges {
                display: true,
                theme: false,
            });
            // SAFETY: forwarding to GPUI's window proc so its own display metrics update.
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            // GPUI tracks app appearance, which can differ from the taskbar mode.
            notify_window_change(WindowChanges {
                display: false,
                theme: true,
            });
            // SAFETY: forwarding to GPUI's window proc for its own appearance handling.
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        // GPUI's `handle_size_move_loop` starts a 10ms Win32 timer that forces a full
        // layout + D3D11 redraw on every tick during `SC_MOVE`. Because Settings is
        // fixed-size (`is_resizable: false`), moving never changes layout; swallowing
        // these messages lets DWM move the composited surface at native refresh rate.
        WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE => 0,
        WM_NCDESTROY => {
            clear_window_change_subscriber();
            let prop = wide(SETTINGS_WINDOW_PROP);
            // SAFETY: `hwnd` is still valid during WM_NCDESTROY; removing a missing
            // property / our own subclass is a harmless no-op.
            unsafe {
                RemovePropW(hwnd, prop.as_ptr());
                RemoveWindowSubclass(hwnd, Some(nc_subclass_proc), id);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        // SAFETY: forwarding to the next handler in the subclass chain.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

/// Installs the non-client subclass once per HWND (must run on the window's UI thread).
pub fn install_nc_subclass(hwnd: HWND) {
    let mut ref_data = 0usize;
    // SAFETY: `hwnd` is a live window owned by the calling (GPUI) thread.
    unsafe {
        if GetWindowSubclass(hwnd, Some(nc_subclass_proc), NC_SUBCLASS_ID, &mut ref_data) != 0 {
            return;
        }
        if SetWindowSubclass(hwnd, Some(nc_subclass_proc), NC_SUBCLASS_ID, 0) == 0 {
            return;
        }
        // Re-run WM_NCCALCSIZE once (SWP_FRAMECHANGED) so the full-window client rect takes
        // effect. It is posted rather than called here: this runs inside GPUI's view
        // construction / render (the `App` is borrowed), where the synchronous WM_SIZE
        // could not update GPUI's viewport and the layout would stay at the inset size.
        PostMessageW(hwnd, WM_APP_REFRAME, 0, 0);
    }
}

/// Applies the outer window chrome. Safe to call repeatedly (every glass transition):
/// `configure_host_backdrop_window` resets the DWM frame margins, so this must run after it.
pub fn apply_window_chrome(hwnd: usize) {
    if hwnd == 0 {
        return;
    }
    let hwnd = hwnd as HWND;
    // No accent-policy call here: the Settings window is created with
    // `WindowBackgroundAppearance::Opaque`, so GPUI itself applies
    // ACCENT_DISABLED (see `ui/settings.rs`). The previous explicit
    // `SetWindowCompositionAttribute` override duplicated that documented
    // GPUI path with an undocumented user32 export.
    ensure_roundable_style(hwnd);
    install_nc_subclass(hwnd);
    // Windows 10: square corners, no DWM border attribute; GPUI uses radius 0.
    apply_dwm_chrome(hwnd);
}

/// Sets the embedded OpenTaskbar icon (resource id 1) as the window's big and small icon.
/// A missing resource is a silent no-op (the GPUI class icon stays).
pub fn apply_app_icon(hwnd: usize) {
    if hwnd == 0 {
        return;
    }
    let hwnd = hwnd as HWND;
    // SAFETY: loading an icon resource from our own module and sending it to our window.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        if module.is_null() {
            return;
        }
        let dpi = GetDpiForWindow(hwnd);
        let metric = |index| {
            if dpi > 0 {
                GetSystemMetricsForDpi(index, dpi)
            } else {
                GetSystemMetrics(index)
            }
        };
        for (which, cx, cy) in [
            (ICON_BIG, metric(SM_CXICON), metric(SM_CYICON)),
            (ICON_SMALL, metric(SM_CXSMICON), metric(SM_CYSMICON)),
        ] {
            // MAKEINTRESOURCEW(1). Not LR_SHARED: the shared cache ignores the requested
            // size, which would hand the big icon to ICON_SMALL.
            let icon = LoadImageW(
                module,
                APP_ICON_RESOURCE_ID as *const u16,
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR,
            );
            if icon.is_null() {
                continue;
            }
            SendMessageW(hwnd, WM_SETICON, which as WPARAM, icon as LPARAM);
        }
    }
}

/// Marks `hwnd` as the live Settings window so other processes can find and focus it.
pub fn mark_settings_window(hwnd: usize) {
    if hwnd == 0 {
        return;
    }
    let prop = wide(SETTINGS_WINDOW_PROP);
    // SAFETY: the property is removed again in `nc_subclass_proc` on WM_NCDESTROY.
    unsafe {
        SetPropW(
            hwnd as HWND,
            prop.as_ptr(),
            std::ptr::dangling_mut::<core::ffi::c_void>(),
        );
    }
}

/// Finds a live Settings window owned by another process.
pub fn find_settings_window() -> Option<HWND> {
    struct Search {
        prop: Vec<u16>,
        own_pid: u32,
        found: HWND,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` points at the live `Search` for the duration of EnumWindows.
        unsafe {
            let search = &mut *(lparam as *mut Search);
            if GetPropW(hwnd, search.prop.as_ptr()).is_null() {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == search.own_pid {
                return 1;
            }
            search.found = hwnd;
        }
        0
    }
    let mut search = Search {
        prop: wide(SETTINGS_WINDOW_PROP),
        // SAFETY: trivial process id query.
        own_pid: unsafe { GetCurrentProcessId() },
        found: std::ptr::null_mut(),
    };
    // SAFETY: the callback only touches `search`, which outlives the enumeration.
    unsafe {
        EnumWindows(Some(visit), &mut search as *mut Search as LPARAM);
    }
    (!search.found.is_null()).then_some(search.found)
}

/// Restores (if minimized) and focuses an existing Settings window. Returns `true` when one
/// was found, in which case no second Settings process/window must be created.
pub fn focus_existing_settings_window() -> bool {
    let Some(hwnd) = find_settings_window() else {
        return false;
    };
    // SAFETY: plain show/focus calls on a window that was alive during enumeration;
    // a window that closed in between makes these calls fail harmlessly.
    unsafe {
        if IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
    }
    true
}

/// Per-session ownership of the Settings window, held for the `--settings` process lifetime.
pub struct SettingsInstanceLock {
    _handle: isize,
}

/// Acquires the Settings single-instance lock. `None` means another `--settings` process
/// already owns it; that process' window has then been focused (it may still be starting,
/// so the lookup is retried briefly).
pub fn acquire_settings_instance() -> Option<SettingsInstanceLock> {
    let name = wide(SETTINGS_MUTEX_NAME);
    // SAFETY: named mutex with a NUL-terminated name; the handle stays open (and owned) for
    // the rest of the process, released by the OS on exit.
    let (handle, already_exists) = unsafe {
        let handle = create_mutex_w(std::ptr::null(), 0, name.as_ptr());
        (handle, GetLastError() == ERROR_ALREADY_EXISTS)
    };
    if handle == 0 {
        // Cannot coordinate: fall back to the window lookup only.
        return if focus_existing_settings_window() {
            None
        } else {
            Some(SettingsInstanceLock { _handle: 0 })
        };
    }
    if !already_exists {
        return Some(SettingsInstanceLock { _handle: handle });
    }
    for _ in 0..30 {
        if focus_existing_settings_window() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // Keep the handle open: closing it would let a racing third launch believe it owns
    // Settings. It is released when this (exiting) process ends.
    None
}

fn work_area_from_monitor_info(
    info: &MONITORINFO,
    display: gpui::Bounds<gpui::Pixels>,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    let mon_w = (info.rcMonitor.right - info.rcMonitor.left) as f32;
    let mon_h = (info.rcMonitor.bottom - info.rcMonitor.top) as f32;
    let dip_w = f32::from(display.size.width);
    let dip_h = f32::from(display.size.height);
    if mon_w <= 0.0 || mon_h <= 0.0 || dip_w <= 0.0 || dip_h <= 0.0 {
        return None;
    }
    let sx = dip_w / mon_w;
    let sy = dip_h / mon_h;
    let left = f32::from(display.origin.x) + (info.rcWork.left - info.rcMonitor.left) as f32 * sx;
    let top = f32::from(display.origin.y) + (info.rcWork.top - info.rcMonitor.top) as f32 * sy;
    let width = (info.rcWork.right - info.rcWork.left) as f32 * sx;
    let height = (info.rcWork.bottom - info.rcWork.top) as f32 * sy;
    Some(gpui::Bounds {
        origin: gpui::point(gpui::px(left), gpui::px(top)),
        size: gpui::size(gpui::px(width), gpui::px(height)),
    })
}

/// Primary monitor work area in DIP, derived from GPUI's logical display bounds and the
/// physical monitor/work rectangles (so taskbars and docks are excluded).
pub fn primary_work_area(
    display: gpui::Bounds<gpui::Pixels>,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    // SAFETY: querying the primary monitor into a correctly sized MONITORINFO.
    let ok = unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0
    };
    if !ok {
        return None;
    }
    work_area_from_monitor_info(&info, display)
}

/// Active (cursor) monitor work area in DIP for multi-monitor setups, falling back to
/// `primary_work_area` if the cursor monitor cannot be matched to a GPUI display.
pub fn active_work_area(
    displays: &[gpui::Bounds<gpui::Pixels>],
    primary_display: Option<gpui::Bounds<gpui::Pixels>>,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    let mut cursor = POINT { x: 0, y: 0 };
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    // SAFETY: read-only Win32 cursor and monitor queries into initialized buffers.
    let ok = unsafe {
        if windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor) == 0 {
            false
        } else {
            let monitor = MonitorFromPoint(
                cursor,
                windows_sys::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
            );
            !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0
        }
    };
    if ok && !displays.is_empty() {
        // Match the cursor's physical monitor to its GPUI logical display using
        // aspect-ratio + relative position (or direct containment when at 100% DPI).
        let mon_x = info.rcMonitor.left as f32;
        let mon_y = info.rcMonitor.top as f32;
        let mon_w = (info.rcMonitor.right - info.rcMonitor.left) as f32;
        let mon_h = (info.rcMonitor.bottom - info.rcMonitor.top) as f32;
        if mon_w > 0.0 && mon_h > 0.0 {
            let target_aspect = mon_w / mon_h;
            let matched = displays.iter().copied().min_by(|a, b| {
                let score = |d: gpui::Bounds<gpui::Pixels>| {
                    let dw = f32::from(d.size.width).max(1.0);
                    let dh = f32::from(d.size.height).max(1.0);
                    let sx = dw / mon_w;
                    let sy = dh / mon_h;
                    let dx = (f32::from(d.origin.x) - mon_x * sx).abs();
                    let dy = (f32::from(d.origin.y) - mon_y * sy).abs();
                    let aspect_diff = ((dw / dh) - target_aspect).abs() * 500.0;
                    dx + dy + aspect_diff
                };
                score(*a).total_cmp(&score(*b))
            });
            if let Some(display) = matched
                && let Some(work) = work_area_from_monitor_info(&info, display)
            {
                return Some(work);
            }
        }
    }
    primary_display.and_then(primary_work_area)
}
