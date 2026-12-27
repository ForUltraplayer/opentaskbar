//! Locates Explorer's taskbar and secondary trays without ever mistaking a
//! fake `Shell_TrayWnd` (ours, another OpenTaskbar's or a test's) for the real
//! thing: only trays owned by the shell's own process count.
//!
//! Every returned handle is wrapped in a re-validated lease: a candidate can be
//! destroyed and its HWND recycled between `FindWindowExW` and the PID query, so
//! recovery code must verify liveness and ownership immediately before acting.
//! Creating a live tray host stays behind `enable_live_tray_host` (default off);
//! this module only *finds and leases* windows, it never creates one.
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers

use std::sync::Mutex;

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetPropW, GetShellWindow, GetWindowRect,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible,
};

const TRAY_WINDOW_CLASS: &str = "Shell_TrayWnd";
const SECONDARY_TRAY_WINDOW_CLASS: &str = "Shell_SecondaryTrayWnd";

use opentaskbar_core::wide;

use crate::appbar::{ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP};

fn process_id(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: querying the PID of a live window handle.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

fn class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 64];
    // SAFETY: bounded UTF-16 buffer with explicit length.
    let length = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if length <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..length as usize])
}

/// The shell's process (Explorer), or 0 while no shell runs.
fn shell_process_id() -> u32 {
    // SAFETY: no arguments; returns the shell's desktop window or null.
    let shell = unsafe { GetShellWindow() };
    if shell.is_null() {
        0
    } else {
        process_id(shell)
    }
}

/// Whether a tray window of process `pid` belongs to the shell. Other processes
/// can register `Shell_TrayWnd` too (a tray spy, a test, a second dock), and
/// sending AppBar or show/hide calls to theirs would desync Explorer's state.
#[must_use]
pub const fn is_shell_owned(pid: u32, shell_pid: u32) -> bool {
    pid != 0 && pid == shell_pid
}

/// True when `class` is a real Explorer tray class (primary or secondary),
/// compared case-insensitively the way window-class registration works.
fn is_tray_class(class: &str) -> bool {
    class.eq_ignore_ascii_case(TRAY_WINDOW_CLASS)
        || class.eq_ignore_ascii_case(SECONDARY_TRAY_WINDOW_CLASS)
}

fn matches_tray_class(class: &str, expected: Option<&str>) -> bool {
    match expected {
        Some(name) => class.eq_ignore_ascii_case(name),
        None => is_tray_class(class),
    }
}

/// A validated handle to a tray window owned by the shell (never by us).
#[derive(Clone, Copy, Debug)]
pub struct TaskbarLease {
    pub hwnd: usize,
    pub pid: u32,
}

impl TaskbarLease {
    /// Re-validates liveness, ownership **and window class**. False means the
    /// HWND was recycled (possibly reused by another window of the same shell
    /// process, which a PID check alone cannot tell apart) or destroyed, so
    /// callers must discard it and re-discover the taskbar.
    ///
    /// `expected_class` narrows the accepted class (`None` accepts any real
    /// Explorer tray class) without a second `GetClassNameW` call.
    fn is_valid_for_class(&self, expected_class: Option<&str>) -> bool {
        if self.hwnd == 0 || self.pid == 0 || self.pid == std::process::id() {
            return false;
        }
        let hwnd = self.hwnd as HWND;
        // SAFETY: HWND came from an earlier validated enumeration.
        let alive = unsafe { IsWindow(hwnd) != 0 && process_id(hwnd) == self.pid };
        if !alive || !is_shell_owned(self.pid, shell_process_id()) {
            return false;
        }
        matches_tray_class(&class_name(hwnd), expected_class)
    }

    pub fn is_valid(&self) -> bool {
        self.is_valid_for_class(None)
    }

    /// Like [`Self::is_valid`], but additionally requires the *primary* tray
    /// class. Restore verification acts on this lease over several rounds, so
    /// a recycled HWND that now hosts any other window must fail here even
    /// when the new window belongs to the same Explorer process.
    pub fn is_valid_primary(&self) -> bool {
        self.is_valid_for_class(Some(TRAY_WINDOW_CLASS))
    }

    pub(crate) fn is_valid_secondary(&self) -> bool {
        self.is_valid_for_class(Some(SECONDARY_TRAY_WINDOW_CLASS))
    }

    pub fn capture(hwnd: HWND) -> Option<Self> {
        Self::capture_for_class(hwnd, None)
    }

    fn capture_for_class(hwnd: HWND, expected_class: Option<&str>) -> Option<Self> {
        if hwnd.is_null() {
            return None;
        }
        let pid = process_id(hwnd);
        let lease = Self {
            hwnd: hwnd as usize,
            pid,
        };
        lease.is_valid_for_class(expected_class).then_some(lease)
    }
}

/// Whether a leased tray is actually presented to the user.
///
/// `IsWindowVisible` alone reports a taskbar that is DWM-cloaked (fullscreen
/// app, virtual desktop) or parked off its monitor as restored. Restore
/// verification uses this stronger observation so a visible-but-unusable
/// taskbar never authorizes deleting the journal or disarming the watchdog.
pub fn tray_is_presented(lease: &TaskbarLease) -> bool {
    lease.is_valid() && window_is_presented(lease.hwnd as HWND)
}

pub(crate) fn secondary_tray_is_presented(lease: &TaskbarLease) -> bool {
    lease.is_valid_secondary() && window_is_presented(lease.hwnd as HWND)
}

fn window_is_presented(hwnd: HWND) -> bool {
    let mut rect = RECT::default();
    let mut cloaked = 0u32;
    // SAFETY: the lease was just revalidated; each call only writes to local values.
    unsafe {
        if IsWindowVisible(hwnd) == 0 || GetWindowRect(hwnd, &raw mut rect) == 0 {
            return false;
        }
        let cloak_query = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        if cloak_query != 0 || cloaked != 0 {
            return false;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        if monitor.is_null() {
            return false;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &raw mut info) == 0 {
            return false;
        }
        let bounds = info.rcMonitor;
        // A non-empty rect must still intersect the display it belongs to:
        // Explorer sometimes parks a hidden tray outside every monitor.
        rect.right > rect.left
            && rect.bottom > rect.top
            && rect.right > bounds.left
            && rect.left < bounds.right
            && rect.bottom > bounds.top
            && rect.top < bounds.bottom
    }
}

/// The primary tray can be visible while Explorer's Start or task-list child
/// remains hidden. Remember only children that were visible before takeover.
pub const START_CONTENT: u32 = 1;
pub const TASK_LIST_CONTENT: u32 = 2;
pub const TASK_BAND_CONTENT: u32 = 4;
pub const XAML_START_CONTENT: u32 = 8;

#[must_use]
pub const fn content_is_ready_for_replacement(content: u32) -> bool {
    content & (START_CONTENT | XAML_START_CONTENT) != 0
        && content & (TASK_LIST_CONTENT | TASK_BAND_CONTENT) != 0
}

#[must_use]
pub const fn content_is_restored(expected: u32, visible: Option<u32>) -> bool {
    match visible {
        Some(visible) => {
            // Explorer can switch between classic and XAML Start after a restart.
            // Both representations are independently verified before setting their bit.
            let required = expected & !(START_CONTENT | XAML_START_CONTENT);
            content_is_ready_for_replacement(visible) && visible & required == required
        }
        None => false,
    }
}

fn content_bit(hwnd: HWND) -> u32 {
    let class = class_name(hwnd);
    if class.eq_ignore_ascii_case("Start") {
        START_CONTENT
    } else if class.eq_ignore_ascii_case("MSTaskListWClass") {
        TASK_LIST_CONTENT
    } else if class.eq_ignore_ascii_case("MSTaskSwWClass") {
        TASK_BAND_CONTENT
    } else {
        0
    }
}

/// XAML Start buttons have no classic Start HWND. Query UI Automation only
/// when the tray has a visible XAML host and task band. A timed-out provider
/// can delay the caller by at most 900 ms and cannot create unbounded workers.
fn xaml_start_present(lease: &TaskbarLease) -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    static QUERY_RUNNING: AtomicBool = AtomicBool::new(false);
    struct QueryGuard;
    impl Drop for QueryGuard {
        fn drop(&mut self) {
            QUERY_RUNNING.store(false, Ordering::Release);
        }
    }
    if QUERY_RUNNING.swap(true, Ordering::AcqRel) {
        return false;
    }
    let lease = *lease;
    let (sender, receiver) = mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .name("taskbar-start-query".into())
        .spawn(move || {
            let _guard = QueryGuard;
            sender.send(query_xaml_start(lease)).is_ok()
        })
        .is_err()
    {
        QUERY_RUNNING.store(false, Ordering::Release);
        return false;
    }
    receiver
        .recv_timeout(Duration::from_millis(900))
        .unwrap_or(false)
        && lease.is_valid_primary()
}

fn query_xaml_start(lease: TaskbarLease) -> bool {
    use std::mem::ManuallyDrop;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::System::Variant::{
        VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BSTR, VariantClear,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation8, IUIAutomation, IUIAutomation2, TreeScope_Descendants,
        UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId,
    };
    use windows::core::{BSTR, Interface};
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        SetThreadDpiAwarenessContext,
    };

    struct DpiContext(DPI_AWARENESS_CONTEXT);
    impl Drop for DpiContext {
        fn drop(&mut self) {
            // SAFETY: restore the context returned by SetThreadDpiAwarenessContext.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
    let previous =
        // SAFETY: the worker restores the previous DPI context before returning.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if previous.is_null() {
        return false;
    }
    let _dpi = DpiContext(previous);

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: this guard is created only after successful initialization.
            unsafe { CoUninitialize() };
        }
    }
    // SAFETY: this worker owns its COM apartment and all interfaces below.
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return false;
    }
    let _apartment = Apartment;
    // SAFETY: COM is initialized on this thread.
    let Ok(automation): windows::core::Result<IUIAutomation> =
        (unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) })
    else {
        return false;
    };
    let Ok(bounded) = automation.cast::<IUIAutomation2>() else {
        return false;
    };
    // SAFETY: configure bounded provider calls before querying the desktop.
    let timeouts_configured = unsafe {
        bounded.SetConnectionTimeout(500).is_ok() && bounded.SetTransactionTimeout(500).is_ok()
    };
    if !timeouts_configured {
        return false;
    }
    let mut value = VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_BSTR,
                Anonymous: VARIANT_0_0_0 {
                    bstrVal: ManuallyDrop::new(BSTR::from("StartButton")),
                },
                ..Default::default()
            }),
        },
    };
    // SAFETY: value owns a BSTR until VariantClear, including on failure.
    let condition =
        unsafe { automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &value) };
    // SAFETY: value was initialized above and has not been cleared.
    let cleared = unsafe { VariantClear(&raw mut value) }.is_ok();
    let Ok(condition) = condition else {
        return false;
    };
    if !cleared || !lease.is_valid_primary() {
        return false;
    }
    let mut tray = RECT::default();
    // SAFETY: the lease is revalidated before reading the tray rectangle.
    if unsafe { GetWindowRect(lease.hwnd as HWND, &raw mut tray) } == 0 {
        return false;
    }
    // SAFETY: all UIA interfaces remain in this apartment.
    let Ok(root) = (unsafe {
        automation.ElementFromHandle(windows::Win32::Foundation::HWND(lease.hwnd as *mut _))
    }) else {
        return false;
    };
    // SAFETY: root and condition belong to the current COM apartment.
    let Ok(elements) = (unsafe { root.FindAll(TreeScope_Descendants, &condition) }) else {
        return false;
    };
    // SAFETY: elements is the valid array returned by FindAll.
    let Ok(length) = (unsafe { elements.Length() }) else {
        return false;
    };
    (0..length.min(16)).any(|index| {
        // SAFETY: property reads are on an element returned by UIA.
        unsafe {
            let Ok(element) = elements.GetElement(index) else {
                return false;
            };
            if element.CurrentProcessId().ok() != Some(lease.pid as i32)
                || element.CurrentControlType().ok() != Some(UIA_ButtonControlTypeId)
                || !element
                    .CurrentIsOffscreen()
                    .is_ok_and(|value| !value.as_bool())
            {
                return false;
            }
            element.CurrentBoundingRectangle().is_ok_and(|rect| {
                rect.right > rect.left
                    && rect.bottom > rect.top
                    && rect.right > tray.left
                    && rect.left < tray.right
                    && rect.bottom > tray.top
                    && rect.top < tray.bottom
            })
        }
    })
}

/// Snapshot of Explorer's primary tray content, gathered in one synchronous
/// child enumeration.
struct Content {
    primary: usize,
    tray_rect: RECT,
    pid: u32,
    reveal: u32,
    /// Classes that are visible inside the tray rectangle.
    visible: u32,
    /// Classes that exist at all, regardless of visibility.
    present: u32,
    xaml_host: bool,
}

/// Enumerates the primary tray's content once. `reveal` re-shows only the
/// recorded classes (restore path); a zero mask is a pure observation.
fn enumerate_content(lease: &TaskbarLease, reveal: u32) -> Option<Content> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, IsChild, SW_SHOWNOACTIVATE, ShowWindow,
    };
    fn rect_visible_in_tray(child: HWND, tray: &RECT) -> bool {
        let mut rc = RECT::default();
        // SAFETY: `child` is a validated child HWND from the synchronous enumeration.
        if unsafe { GetWindowRect(child, &raw mut rc) } == 0 {
            return false;
        }
        rc.right > rc.left
            && rc.bottom > rc.top
            && rc.right > tray.left
            && rc.left < tray.right
            && rc.bottom > tray.top
            && rc.top < tray.bottom
    }
    unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> i32 {
        // SAFETY: EnumChildWindows is synchronous and the caller owns Content.
        let content = unsafe { &mut *(param as *mut Content) };
        // SAFETY: IsChild rejects handles recycled outside the primary tray.
        if unsafe { IsChild(content.primary as HWND, hwnd) } == 0 || process_id(hwnd) != content.pid
        {
            return 1;
        }
        let bit = content_bit(hwnd);
        // SAFETY: hwnd is a child from the current synchronous enumeration.
        let visible = unsafe { IsWindowVisible(hwnd) } != 0;
        if class_name(hwnd) == "Windows.UI.Composition.DesktopWindowContentBridge" {
            // The XAML host is Explorer's Start surface on Windows 11; its
            // existence counts for readiness even while it is hidden.
            content.present |= XAML_START_CONTENT;
            // Reveal only a host recorded as present before takeover.
            // SAFETY: hwnd is a validated child of the current Explorer tray.
            unsafe {
                if content.reveal & XAML_START_CONTENT != 0 && !visible {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                content.xaml_host |=
                    IsWindowVisible(hwnd) != 0 && rect_visible_in_tray(hwnd, &content.tray_rect);
            }
        }
        if bit != 0 {
            content.present |= bit;
            // SAFETY: the child belongs to the validated shell process.
            unsafe {
                if content.reveal & bit != 0 && IsWindowVisible(hwnd) == 0 {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                if IsWindowVisible(hwnd) != 0 && rect_visible_in_tray(hwnd, &content.tray_rect) {
                    content.visible |= bit;
                }
            }
        }
        1
    }
    if !lease.is_valid_primary() {
        return None;
    }
    let mut tray_rect = RECT::default();
    // SAFETY: the lease was just validated as the primary Explorer tray.
    if unsafe { GetWindowRect(lease.hwnd as HWND, &raw mut tray_rect) } == 0 {
        return None;
    }
    let mut content = Content {
        primary: lease.hwnd,
        tray_rect,
        pid: lease.pid,
        reveal,
        visible: 0,
        present: 0,
        xaml_host: false,
    };
    // SAFETY: the stack value remains live until the synchronous enumeration ends.
    unsafe {
        EnumChildWindows(
            lease.hwnd as HWND,
            Some(visit),
            (&raw mut content) as LPARAM,
        );
    }
    lease.is_valid_primary().then_some(content)
}

/// Returns the visible content classes under the current primary tray, and
/// optionally reveals only classes recorded before replacement.
pub fn primary_content(lease: &TaskbarLease, reveal: u32) -> Option<u32> {
    let mut content = enumerate_content(lease, reveal)?;
    if content.xaml_host
        && content.visible & START_CONTENT == 0
        && content.visible & (TASK_LIST_CONTENT | TASK_BAND_CONTENT) != 0
        && xaml_start_present(lease)
    {
        content.visible |= XAML_START_CONTENT;
    }
    Some(content.visible)
}

/// Content baseline to record before takeover.
///
/// Explorer hides the XAML Start host while an auto-hiding taskbar is slid off
/// screen, so waiting for it to be visible would defer the takeover forever.
/// For such a bar the existing host counts instead.
pub fn replacement_content(lease: &TaskbarLease, auto_hide: bool) -> Option<u32> {
    let content = enumerate_content(lease, 0)?;
    if auto_hide && !content.xaml_host {
        Some(auto_hidden_content(content.visible, content.present))
    } else {
        primary_content(lease, 0)
    }
}

/// Adds only the XAML host: hidden classic children are unused leftovers on
/// Windows 11 and must not be revealed by a later restore.
const fn auto_hidden_content(visible: u32, present: u32) -> u32 {
    visible | (present & XAML_START_CONTENT)
}

/// Returns the content classes that exist under the primary tray, regardless
/// of visibility. Used to sequence shell interception: Explorer creates these
/// windows before the taskbar is usable, and a fake `Shell_TrayWnd` installed
/// before them can intercept the shell's own window lookups.
pub fn primary_structure(lease: &TaskbarLease) -> Option<u32> {
    enumerate_content(lease, 0).map(|content| content.present)
}

/// Whether the taskbar's core content really exists. A `Shell_TrayWnd` handle
/// alone (or its response to `WM_NULL`) does not prove that Explorer finished
/// building the taskbar; the Start surface and the task list/band do.
#[must_use]
pub const fn structure_is_initialized(present: u32) -> bool {
    present & (START_CONTENT | XAML_START_CONTENT) != 0
        && present & (TASK_LIST_CONTENT | TASK_BAND_CONTENT) != 0
}

/// Whether Explorer's primary taskbar has its core content. Cheap and
/// visibility-independent: works while the native taskbar is hidden.
pub fn is_shell_initialized() -> bool {
    try_acquire()
        .and_then(|lease| primary_structure(&lease))
        .is_some_and(structure_is_initialized)
}

/// 100 ns ticks between the Windows FILETIME epoch (1601-01-01) and Unix epoch (1970-01-01).
const WINDOWS_TO_UNIX_EPOCH_100NS: u64 = 116_444_736_000_000_000;

/// Computes a process's age from its Windows `FILETIME` creation stamp and the
/// current Unix time. Returns `None` when the stamp is zero or predates Unix
/// epoch, and clamps clock skew to zero.
#[must_use]
pub fn filetime_age(
    created_100ns: u64,
    now_unix: std::time::Duration,
) -> Option<std::time::Duration> {
    let created_unix_100ns = created_100ns.checked_sub(WINDOWS_TO_UNIX_EPOCH_100NS)?;
    if created_100ns == 0 {
        return None;
    }
    let now_100ns = u64::try_from(now_unix.as_nanos() / 100).ok()?;
    let elapsed_100ns = now_100ns.saturating_sub(created_unix_100ns);
    Some(std::time::Duration::from_nanos(
        elapsed_100ns.saturating_mul(100),
    ))
}

/// Remaining settle time before touching `Shell_TrayWnd` during early sign-in.
/// Returns zero once Explorer has been alive at least `target`. When the age
/// cannot be queried, `fallback_on_unknown` chooses whether to wait the full
/// `target` (used for `--logon` launches) or skip waiting (manual launches).
#[must_use]
pub const fn startup_settle_remaining(
    explorer_age: Option<std::time::Duration>,
    target: std::time::Duration,
    fallback_on_unknown: bool,
) -> std::time::Duration {
    match explorer_age {
        Some(age) => target.saturating_sub(age),
        None if fallback_on_unknown => target,
        None => std::time::Duration::ZERO,
    }
}

/// Returns how long the current Explorer process owning `Shell_TrayWnd` has
/// been running, or `None` if it cannot be queried.
pub fn explorer_process_age() -> Option<std::time::Duration> {
    process_age(find()?.pid)
}

/// Returns how long process `pid` has been running, or `None` if it cannot be queried.
pub fn process_age(pid: u32) -> Option<std::time::Duration> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    if pid == 0 {
        return None;
    }
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: read-only limited-information handle; closed before returning.
    let ok = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let ok = GetProcessTimes(
            handle,
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        );
        CloseHandle(handle);
        ok != 0
    };
    if !ok {
        return None;
    }
    let created_100ns =
        (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    filetime_age(created_100ns, now_unix)
}

/// Explorer's primary taskbar, skipping any `Shell_TrayWnd` the shell does not own.
pub fn find() -> Option<TaskbarLease> {
    let mut cache = discovery_cache();
    cache
        .primary
        .resolve_one(TaskbarLease::is_valid_primary, discover_primary)
}

fn discover_primary() -> Option<TaskbarLease> {
    let class = wide(TRAY_WINDOW_CLASS);
    let mut candidate: HWND = std::ptr::null_mut();
    // SAFETY: top-level window iteration with null-terminated class name.
    unsafe {
        loop {
            candidate = FindWindowExW(
                std::ptr::null_mut(),
                candidate,
                class.as_ptr(),
                std::ptr::null(),
            );
            if candidate.is_null() {
                return None;
            }
            if let Some(lease) = TaskbarLease::capture(candidate) {
                return Some(lease);
            }
        }
    }
}

/// Acquires a re-validated lease. False means Explorer's taskbar is absent or
/// was replaced mid-scan (cold boot / shell restart).
pub fn try_acquire() -> Option<TaskbarLease> {
    find().filter(TaskbarLease::is_valid)
}

/// Finds the Explorer tray on the owner's display without confusing the main
/// dock with the Windows primary display. Tray handles are revalidated on use.
pub fn for_window(owner: usize) -> Option<TaskbarLease> {
    if owner == 0 {
        return None;
    }
    // SAFETY: MonitorFromWindow tolerates a destroyed HWND and returns null.
    let monitor = unsafe { MonitorFromWindow(owner as HWND, MONITOR_DEFAULTTONULL) };
    if monitor.is_null() {
        return None;
    }
    let matches = |lease: &TaskbarLease| {
        lease.is_valid()
            // SAFETY: the lease is validated and the query does not mutate it.
            && unsafe { MonitorFromWindow(lease.hwnd as HWND, MONITOR_DEFAULTTONULL) == monitor }
    };
    try_acquire()
        .filter(matches)
        .or_else(|| find_secondary_leases().into_iter().find(matches))
}

/// The strip a native taskbar takes from one display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeBar {
    /// `ABE_*` edge the bar is docked to.
    pub edge: u32,
    /// Physical pixels between that display edge and the bar's inner side.
    pub thickness_px: i32,
}

/// Explorer has no visible taskbar to measure right now (startup, restart).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeBarPending;

/// Reads edge and thickness from the bar's own window rectangle.
///
/// The work area is deliberately not used: it also contains the dock's own
/// reservation. An auto-hidden bar keeps its full size while it is parked
/// outside the display, so it measures the same hidden, sliding and shown.
#[must_use]
pub const fn native_bar_from_rects(bar: RECT, monitor: RECT) -> Option<NativeBar> {
    let (width, height) = (bar.right - bar.left, bar.bottom - bar.top);
    if width <= 0 || height <= 0 {
        return None;
    }
    let (edge, size, span, reach) = if width >= height {
        let span = monitor.bottom - monitor.top;
        if bar.top + bar.bottom >= monitor.top + monitor.bottom {
            (ABE_BOTTOM, height, span, monitor.bottom - bar.top)
        } else {
            (ABE_TOP, height, span, bar.bottom - monitor.top)
        }
    } else {
        let span = monitor.right - monitor.left;
        if bar.left + bar.right >= monitor.left + monitor.right {
            (ABE_RIGHT, width, span, monitor.right - bar.left)
        } else {
            (ABE_LEFT, width, span, bar.right - monitor.left)
        }
    };
    // A bar floating a little off its edge reaches further in than its own
    // size. A much larger reach is a stale position during a display change.
    let thickness_px = if reach > size && reach <= size * 2 {
        reach
    } else {
        size
    };
    if thickness_px * 2 >= span {
        return None;
    }
    Some(NativeBar { edge, thickness_px })
}

/// The visible native taskbar on `monitor`, or `None` when that display has none.
pub fn native_bar_on_monitor(monitor: usize) -> Result<Option<NativeBar>, NativeBarPending> {
    // A bar can be added on another display while the cached ones stay valid.
    invalidate_discovery_cache();
    // SAFETY: read-only query of a lease-validated window.
    let visible = |lease: &TaskbarLease| unsafe { IsWindowVisible(lease.hwnd as HWND) } != 0;
    let primary = try_acquire().filter(visible).ok_or(NativeBarPending)?;
    let Some(lease) = std::iter::once(primary)
        .chain(find_secondary_leases())
        .find(|lease| visible(lease) && tray_monitor(lease) == monitor)
    else {
        return Ok(None);
    };
    let mut bar = RECT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: both queries only write to the local values.
    let measured = unsafe {
        GetWindowRect(lease.hwnd as HWND, &raw mut bar) != 0
            && GetMonitorInfoW(monitor as _, &raw mut info) != 0
    };
    if !measured {
        return Err(NativeBarPending);
    }
    Ok(native_bar_from_rects(bar, info.rcMonitor))
}

/// Display a taskbar belongs to. An auto-hidden bar mostly lies on the
/// neighbouring display, so Explorer's own record is preferred to its position.
fn tray_monitor(lease: &TaskbarLease) -> usize {
    let name = wide("TaskbarMonitor");
    // SAFETY: read-only queries of a validated window with a null-terminated name.
    unsafe {
        let recorded = GetPropW(lease.hwnd as HWND, name.as_ptr()) as usize;
        if recorded == 0 {
            MonitorFromWindow(lease.hwnd as HWND, MONITOR_DEFAULTTONULL) as usize
        } else {
            recorded
        }
    }
}

/// Re-validated secondary taskbars; primary tray visibility alone is not enough
/// to confirm that Explorer's full taskbar is back after a restart.
pub fn find_secondary_leases() -> Vec<TaskbarLease> {
    find_secondary_leases_for_restore(0)
}

/// During restore Explorer may recreate trays one at a time, after the
/// session's window event hook has stopped invalidating the cache.
pub(crate) fn find_secondary_leases_for_restore(expected: usize) -> Vec<TaskbarLease> {
    discovery_cache().secondary.resolve(
        expected,
        TaskbarLease::is_valid_secondary,
        discover_secondary_leases,
    )
}

/// Enumerates only windows of the secondary-tray class instead of walking every
/// top-level window and reading each class name. Explorer recreates these
/// windows on shell restart and display changes, so the caller re-validates
/// cached results and retries an empty discovery.
fn discover_secondary_leases() -> Vec<TaskbarLease> {
    let class = wide(SECONDARY_TRAY_WINDOW_CLASS);
    let mut leases = Vec::new();
    let mut candidate: HWND = std::ptr::null_mut();
    // SAFETY: top-level window iteration with null-terminated class name.
    unsafe {
        loop {
            candidate = FindWindowExW(
                std::ptr::null_mut(),
                candidate,
                class.as_ptr(),
                std::ptr::null(),
            );
            if candidate.is_null() {
                return leases;
            }
            if let Some(lease) =
                TaskbarLease::capture_for_class(candidate, Some(SECONDARY_TRAY_WINDOW_CLASS))
            {
                leases.push(lease);
            }
        }
    }
}

/// Revalidated discovery results reused across calls.
///
/// A cached entry is never trusted blindly: every one is re-validated before
/// reuse, and one stale entry forces a fresh discovery. An empty result is
/// never cached, so a lookup during an Explorer restart retries instead of
/// reporting "no trays" for the rest of the process lifetime. Kept generic so
/// reuse and invalidation are unit-testable without a live shell.
#[derive(Debug)]
struct ValidatedCache<T> {
    entries: Vec<T>,
}

impl<T> Default for ValidatedCache<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<T: Clone> ValidatedCache<T> {
    fn resolve(
        &mut self,
        expected: usize,
        validate: impl Fn(&T) -> bool,
        discover: impl FnOnce() -> Vec<T>,
    ) -> Vec<T> {
        if self.entries.len() < expected.max(1) || !self.entries.iter().all(validate) {
            self.entries = discover();
        }
        self.entries.clone()
    }

    /// Single-entry variant for the primary tray: same reuse contract without
    /// a one-element `Vec` allocation on every lookup.
    fn resolve_one(
        &mut self,
        validate: impl Fn(&T) -> bool,
        discover: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        if let Some(entry) = self.entries.first()
            && validate(entry)
        {
            return Some(entry.clone());
        }
        self.entries.clear();
        let found = discover()?;
        self.entries.push(found.clone());
        Some(found)
    }

    fn invalidate(&mut self) {
        self.entries.clear();
    }
}

#[derive(Debug)]
struct DiscoveryCache {
    primary: ValidatedCache<TaskbarLease>,
    secondary: ValidatedCache<TaskbarLease>,
}

static DISCOVERY_CACHE: Mutex<DiscoveryCache> = Mutex::new(DiscoveryCache {
    primary: ValidatedCache {
        entries: Vec::new(),
    },
    secondary: ValidatedCache {
        entries: Vec::new(),
    },
});

fn discovery_cache() -> std::sync::MutexGuard<'static, DiscoveryCache> {
    DISCOVERY_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Drops cached tray discovery so the next lookup observes the current shell
/// instead of leases from a previous Explorer instance. Call on taskbar
/// restart / Explorer recovery, display changes and session changes; the
/// on-use validation remains the safety net for missed invalidation.
pub fn invalidate_discovery_cache() {
    let mut cache = discovery_cache();
    cache.primary.invalidate();
    cache.secondary.invalidate();
}

#[cfg(test)]
#[path = "../tests/unit/native_tray_tests.rs"]
mod tests;
