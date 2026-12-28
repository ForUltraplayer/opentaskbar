//! `--uninstall-cleanup`: invoked by the MSI before it removes the files.
//!
//! Closes a running dock gracefully (its `WM_CLOSE` path restores the Windows
//! taskbar and signals a clean exit to the watchdog), restores the taskbar from
//! the recovery journal as a backstop, and removes the per-user startup entries
//! (Run value, StartupApproved entry and the `OpenTaskbar-<user>` logon task)
//! so nothing tries to launch a deleted executable at the next sign-in.

use std::time::{Duration, Instant};

use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};

pub(crate) const UNINSTALL_CLEANUP_ARG: &str = "--uninstall-cleanup";

/// Window class registered by `dock::run`.
const DOCK_WINDOW_CLASS: &str = "OpenTaskBarDock";
/// Upper bound for the running dock to restore the taskbar and exit.
const DOCK_EXIT_TIMEOUT: Duration = Duration::from_secs(10);
const DOCK_EXIT_POLL: Duration = Duration::from_millis(100);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Asks a running dock to quit through its normal `WM_CLOSE` path.
fn request_dock_exit() -> bool {
    let class = wide(DOCK_WINDOW_CLASS);
    // SAFETY: `class` is a null-terminated UTF-16 class name; a null title
    // matches any window of that class.
    let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: posting to a window owned by another process is allowed and
    // fails harmlessly if the window has already been destroyed.
    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) != 0 }
}

/// Polls `acquire` until it yields a value or `timeout` elapses.
fn wait_for<T>(
    mut acquire: impl FnMut() -> Option<T>,
    timeout: Duration,
    poll: Duration,
) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = acquire() {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(poll);
    }
}

/// Only replays the taskbar recovery journal once the dock no longer owns
/// its single-instance mutex; otherwise the live dock could fight the restore.
fn restore_if_dock_stopped<T>(lock: Option<&T>, restore: impl FnOnce()) -> bool {
    if lock.is_some() {
        restore();
        true
    } else {
        false
    }
}

pub(crate) fn run() {
    use opentaskbar_core::single_instance::{MUTEX_NAME, SingleInstance};

    opentaskbar_core::log::init(opentaskbar_core::paths::rust_log_path());
    let requested = request_dock_exit();
    // Holding the single-instance mutex also keeps a concurrent launch from
    // hiding the taskbar again while the files are being removed.
    let lock = wait_for(
        || SingleInstance::acquire(MUTEX_NAME),
        DOCK_EXIT_TIMEOUT,
        DOCK_EXIT_POLL,
    );
    if !restore_if_dock_stopped(
        lock.as_ref(),
        opentaskbar_shell::taskbar::restore_from_journal,
    ) {
        opentaskbar_core::log::warn(format!(
            "Uninstall cleanup: OpenTaskbar did not exit within {} s (close requested: {requested}); skipping journal restore while the dock session is still active.",
            DOCK_EXIT_TIMEOUT.as_secs()
        ));
    }
    if let Some(error) = crate::platform::startup_registration::set_enabled(false) {
        opentaskbar_core::log::warn(format!(
            "Uninstall cleanup: startup registration not removed ({error})."
        ));
    }
    // The elevated network-monitor helper installs outside the package
    // (Program Files copy + scheduled task), so package removal alone
    // cannot clean it up; run its elevated uninstall while we can still
    // ask. When the helper is not installed this is a no-op without a
    // prompt. (MSIX uninstall has no equivalent hook; there the helper's
    // own owner-absence self-cleanup, including its logon trigger, is the
    // removal path.)
    if opentaskbar_platform::net_monitor::setup::is_installed()
        && !opentaskbar_platform::net_monitor::setup::request(
            opentaskbar_platform::net_monitor::setup::SetupAction::Uninstall,
        )
    {
        opentaskbar_core::log::warn(
            "Uninstall cleanup: network monitor helper uninstall was not completed.",
        );
    }
    #[cfg(not(feature = "store"))]
    if crate::platform::uri_protocol::is_registered()
        && let Err(error) = crate::platform::uri_protocol::unregister()
    {
        opentaskbar_core::log::warn(format!(
            "Uninstall cleanup: URI protocol registration not removed ({error})."
        ));
    }
    opentaskbar_core::log::info("Uninstall cleanup finished.");
    drop(lock);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_for_returns_as_soon_as_the_value_is_available() {
        let mut calls = 0;
        let value = wait_for(
            || {
                calls += 1;
                (calls == 3).then_some(calls)
            },
            Duration::from_secs(5),
            Duration::from_millis(1),
        );
        assert_eq!(value, Some(3));
    }

    #[test]
    fn restore_if_dock_stopped_skips_when_lock_is_absent() {
        let mut restored = 0;
        assert!(!restore_if_dock_stopped::<()>(None, || restored += 1));
        assert_eq!(restored, 0);

        assert!(restore_if_dock_stopped(Some(&()), || restored += 1));
        assert_eq!(restored, 1);
    }

    #[test]
    fn wait_for_gives_up_after_the_timeout() {
        let value: Option<()> =
            wait_for(|| None, Duration::from_millis(20), Duration::from_millis(5));
        assert!(value.is_none());
    }

    #[test]
    fn dock_window_class_matches_the_registered_class() {
        let source = include_str!("dock/run.rs");
        assert!(source.contains(&format!("wide(\"{DOCK_WINDOW_CLASS}\")")));
    }
}
