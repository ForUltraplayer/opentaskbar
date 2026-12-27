//! Keeps the dock behind the user's other startup apps at sign-in.
//!
//! Explorer starts the Run entries and the Startup folder one after another, and the dock can
//! be one of those entries. Taking over the taskbar while Explorer still works through that
//! list can keep the remaining apps from starting (#684).

use std::collections::HashSet;
use std::mem::size_of;
use std::time::{Duration, Instant};

use opentaskbar_core::log;
use opentaskbar_shell::native_tray;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

/// An Explorer older than this has finished signing in; its launches are clicks.
const SIGN_IN_WINDOW: Duration = Duration::from_secs(300);
/// Explorer's startup list counts as finished once it started nothing for this long.
const QUIET_PERIOD: Duration = Duration::from_secs(10);
/// Upper bound, so an Explorer that keeps starting apps cannot hold the dock back.
const MAX_WAIT: Duration = Duration::from_secs(60);
const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Tracks when Explorer last started an app.
struct StartupQueue {
    seen: HashSet<u32>,
    /// How long Explorer had been quiet when the wait began.
    quiet_before: Duration,
    last_start: Duration,
}

impl StartupQueue {
    fn new(children: &[u32], quiet_before: Duration) -> Self {
        Self {
            seen: children.iter().copied().collect(),
            quiet_before,
            last_start: Duration::ZERO,
        }
    }

    /// Records Explorer's current child processes; `true` once the dock may start.
    fn is_finished(&mut self, elapsed: Duration, children: &[u32]) -> bool {
        for &pid in children {
            if self.seen.insert(pid) {
                self.quiet_before = Duration::ZERO;
                self.last_start = elapsed;
            }
        }
        let quiet = self.quiet_before + elapsed.saturating_sub(self.last_start);
        elapsed >= MAX_WAIT || quiet >= QUIET_PERIOD
    }
}

/// Whether this process was started by the logon task or by Explorer while the user signs in.
fn is_sign_in_launch(
    from_logon_task: bool,
    own_pid: u32,
    children: &[u32],
    explorer_age: Option<Duration>,
) -> bool {
    (from_logon_task || children.contains(&own_pid))
        && explorer_age.is_some_and(|age| age < SIGN_IN_WINDOW)
}

/// Waits until Explorer finished starting the user's other startup apps. Returns at once unless
/// this is a launch at sign-in.
pub fn wait_for_startup_apps(from_logon_task: bool) {
    let Some(explorer) = native_tray::find().map(|taskbar| taskbar.pid) else {
        return;
    };
    let children = child_processes(explorer);
    let explorer_age = native_tray::process_age(explorer);
    if !is_sign_in_launch(from_logon_task, std::process::id(), &children, explorer_age) {
        return;
    }
    // A child whose age is unknown counts as new.
    let youngest = children
        .iter()
        .map(|&pid| native_tray::process_age(pid).unwrap_or_default())
        .min();
    let start = Instant::now();
    let mut queue = StartupQueue::new(&children, youngest.unwrap_or(QUIET_PERIOD));
    while !queue.is_finished(start.elapsed(), &child_processes(explorer)) {
        std::thread::sleep(POLL_INTERVAL);
    }
    log::startup_mark(
        "StartupAppsWait",
        &[
            ("wait_ms", start.elapsed().as_millis().to_string()),
            ("children", queue.seen.len().to_string()),
        ],
    );
}

/// Running processes started by `parent`; empty when no snapshot could be taken.
fn child_processes(parent: u32) -> Vec<u32> {
    let mut children = Vec::new();
    // SAFETY: the snapshot handle is closed below and `entry` has `dwSize` set before
    // each call that fills it.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return children;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &raw mut entry) != 0;
        while more {
            if entry.th32ParentProcessID == parent {
                children.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &raw mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    children
}

#[cfg(test)]
#[path = "../../tests/unit/startup_apps_tests.rs"]
mod tests;
