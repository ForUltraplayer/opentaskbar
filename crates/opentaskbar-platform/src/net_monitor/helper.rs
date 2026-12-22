//! Body of the elevated `--net-monitor` process: runs the trace, publishes the
//! counters once a second and exits when the dock asks or is gone.

use std::sync::Arc;

use opentaskbar_core::log;
use opentaskbar_core::single_instance::{MUTEX_NAME as DOCK_MUTEX_NAME, SingleInstance};
use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetExitCodeProcess, OpenMutexW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};

use super::etw::{Counters, Session};
use super::{
    Handle, INSTANCE_MUTEX_NAME, STOP_EVENT_NAME, STOP_EVENT_SDDL, SecurityDescriptor,
    SnapshotWriter, wide,
};

/// Command-line flag the scheduled task starts the helper with.
pub const HELPER_ARG: &str = "--net-monitor";

const PUBLISH_INTERVAL_MS: u32 = 1_000;
/// Ticks between checks that the dock still runs.
const DOCK_CHECK_TICKS: u32 = 5;
/// Ticks between dropping the counters of processes that have exited.
const PRUNE_TICKS: u32 = 30;
/// Idle poll while the dock is gone: one owner check per minute keeps the
/// watch effectively free (a mutex probe and two directory reads).
const OWNER_POLL_MS: u32 = 60_000;
/// Consecutive minute checks with no owner signal before self-cleanup.
/// Two absent checks (~2 minutes after the trace stops) cover a Store
/// update's transient package replacement and a portable exe being moved.
const OWNER_ABSENT_POLLS: u32 = 2;

fn dock_running() -> bool {
    let name = wide(DOCK_MUTEX_NAME);
    // SAFETY: null-terminated name; the handle is closed at once.
    let mutex = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) };
    if mutex.is_null() {
        return false;
    }
    drop(Handle(mutex));
    true
}

fn process_running(pid: u32) -> bool {
    // SAFETY: the handle, if any, is closed before returning.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut code = 0u32;
        let running =
            GetExitCodeProcess(process, &raw mut code) != 0 && code == STILL_ACTIVE as u32;
        CloseHandle(process);
        running
    }
}

/// Drops exited processes, checking them outside the lock the trace callback takes.
fn prune_exited(counters: &Counters) {
    let Some(pids) = counters.with_totals(|totals| totals.keys().copied().collect::<Vec<u32>>())
    else {
        return;
    };
    let exited: Vec<u32> = pids
        .into_iter()
        .filter(|&pid| !process_running(pid))
        .collect();
    counters.with_totals(|totals| {
        for pid in exited {
            totals.remove(&pid);
        }
    });
}

/// Runs the helper until stopped; returns the process exit code.
pub fn run() -> i32 {
    let Some(_instance) = SingleInstance::acquire(INSTANCE_MUTEX_NAME) else {
        return 0;
    };
    let Some(descriptor) = SecurityDescriptor::from_sddl(STOP_EVENT_SDDL) else {
        log::warn("Network monitor: the stop event descriptor is invalid.");
        return 1;
    };
    let attributes = descriptor.attributes();
    let name = wide(STOP_EVENT_NAME);
    // SAFETY: manual-reset, initially clear event with a valid descriptor.
    let stop = unsafe { CreateEventW(&raw const attributes, 1, 0, name.as_ptr()) };
    if stop.is_null() {
        log::warn("Network monitor: the stop event could not be created.");
        return 1;
    }
    let stop = Handle(stop);
    if !dock_running() && !super::setup::owner_present() {
        // Logon-triggered start with no dock owner (e.g. the dock was
        // uninstalled while the helper was not running). Watch briefly for
        // the dock or an update transient to reappear; if it never does,
        // self-cleanup without ever starting the ETW trace.
        let mut absent_polls = 0u32;
        loop {
            // SAFETY: `stop` is a live event handle.
            if unsafe { WaitForSingleObject(stop.0, OWNER_POLL_MS) } != WAIT_TIMEOUT {
                return 0;
            }
            if dock_running() || super::setup::owner_present() {
                break;
            }
            absent_polls += 1;
            if absent_polls >= OWNER_ABSENT_POLLS {
                log::info("Network monitor: no owner at startup; running self-cleanup.");
                super::setup::cleanup_if_unowned();
                return 0;
            }
        }
    }
    let Some(mut writer) = SnapshotWriter::create() else {
        log::warn("Network monitor: the shared section could not be created.");
        return 1;
    };
    let counters: Arc<Counters> = Arc::new(Counters::default());
    let mut session = match Session::start(Arc::clone(&counters)) {
        Ok(session) => Some(session),
        Err(status) => {
            log::warn(format!(
                "Network monitor: the trace did not start ({status})."
            ));
            return 1;
        }
    };
    log::info("Network monitor started.");
    writer.publish(&[]);
    let mut tick = 0u32;
    // SAFETY: `stop` is a live event handle.
    'outer: while unsafe { WaitForSingleObject(stop.0, PUBLISH_INTERVAL_MS) } == WAIT_TIMEOUT {
        tick = tick.wrapping_add(1);
        if tick.is_multiple_of(DOCK_CHECK_TICKS) && !dock_running() {
            // Dock closed or gone: stop the trace first (no idle ETW cost),
            // then watch for the owner before deciding anything.
            drop(session.take());
            writer.publish(&[]);
            let mut absent_polls = 0u32;
            loop {
                // SAFETY: `stop` is a live event handle.
                if unsafe { WaitForSingleObject(stop.0, OWNER_POLL_MS) } != WAIT_TIMEOUT {
                    // Explicit stop (disable/uninstall flow owns cleanup).
                    break 'outer;
                }
                if dock_running() || super::setup::owner_present() {
                    // The dock is back (or was never uninstalled): leave the
                    // task and files intact; the dock restarts us via the task.
                    break 'outer;
                }
                absent_polls += 1;
                if absent_polls >= OWNER_ABSENT_POLLS {
                    log::info("Network monitor: owner absent; running self-cleanup.");
                    super::setup::cleanup_if_unowned();
                    break 'outer;
                }
            }
        }
        if tick.is_multiple_of(PRUNE_TICKS) {
            prune_exited(&counters);
        }
        writer.publish(&counters.snapshot());
    }
    drop(session.take());
    log::info("Network monitor stopped.");
    0
}
