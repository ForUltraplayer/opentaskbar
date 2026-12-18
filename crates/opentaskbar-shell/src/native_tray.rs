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

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetClassNameW, GetShellWindow, GetWindowRect,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible,
};

const TRAY_WINDOW_CLASS: &str = "Shell_TrayWnd";
const SECONDARY_TRAY_WINDOW_CLASS: &str = "Shell_SecondaryTrayWnd";

use opentaskbar_core::wide;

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
    pub fn is_valid(&self) -> bool {
        if self.hwnd == 0 || self.pid == 0 || self.pid == std::process::id() {
            return false;
        }
        let hwnd = self.hwnd as HWND;
        // SAFETY: HWND came from an earlier validated enumeration.
        let alive = unsafe { IsWindow(hwnd) != 0 && process_id(hwnd) == self.pid };
        alive && is_shell_owned(self.pid, shell_process_id()) && is_tray_class(&class_name(hwnd))
    }

    /// Like [`Self::is_valid`], but additionally requires the *primary* tray
    /// class. Restore verification acts on this lease over several rounds, so
    /// a recycled HWND that now hosts any other window must fail here even
    /// when the new window belongs to the same Explorer process.
    pub fn is_valid_primary(&self) -> bool {
        self.is_valid() && class_name(self.hwnd as HWND).eq_ignore_ascii_case(TRAY_WINDOW_CLASS)
    }

    pub fn capture(hwnd: HWND) -> Option<Self> {
        if hwnd.is_null() {
            return None;
        }
        let pid = process_id(hwnd);
        let lease = Self {
            hwnd: hwnd as usize,
            pid,
        };
        lease.is_valid().then_some(lease)
    }
}

/// Whether a leased tray is actually presented to the user.
///
/// `IsWindowVisible` alone reports a taskbar that is DWM-cloaked (fullscreen
/// app, virtual desktop) or parked off its monitor as restored. Restore
/// verification uses this stronger observation so a visible-but-unusable
/// taskbar never authorizes deleting the journal or disarming the watchdog.
pub fn tray_is_presented(lease: &TaskbarLease) -> bool {
    if !lease.is_valid() {
        return false;
    }
    let hwnd = lease.hwnd as HWND;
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
        if cloak_query == 0 && cloaked != 0 {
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

/// Explorer's primary taskbar, skipping any `Shell_TrayWnd` the shell does not own.
pub fn find() -> Option<TaskbarLease> {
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

/// Re-validated secondary taskbars; primary tray visibility alone is not enough
/// to confirm that Explorer's full taskbar is back after a restart.
pub fn find_secondary_leases() -> Vec<TaskbarLease> {
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` points at a Vec alive for the synchronous enumeration.
        unsafe {
            let output = &mut *(lparam as *mut Vec<TaskbarLease>);
            if class_name(hwnd).eq_ignore_ascii_case(SECONDARY_TRAY_WINDOW_CLASS)
                && let Some(lease) = TaskbarLease::capture(hwnd)
            {
                output.push(lease);
            }
            1
        }
    }

    let mut leases = Vec::new();
    // SAFETY: synchronous Win32 enumeration; the Vec outlives the callback.
    unsafe {
        EnumWindows(Some(visit), std::ptr::from_mut(&mut leases) as LPARAM);
    }
    leases
}

#[cfg(test)]
#[path = "../tests/unit/native_tray_tests.rs"]
mod tests;
