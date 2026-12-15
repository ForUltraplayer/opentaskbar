//! Portable, per-sign-in UAC consent. The existing scheduler task stays at
//! normal privilege and the Run registration remains the source of truth.

use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use opentaskbar_core::single_instance::{MUTEX_NAME, SingleInstance};
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::System::Registry::RegCloseKey;
use windows_sys::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForMultipleObjects,
};
use windows_sys::Win32::UI::Shell::{
    IsUserAnAdmin, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::{
    MAX_COMMAND_LENGTH, RUN_KEY, VALUE_NAME, is_valid_startup_executable, open_key,
    parse_run_command, read_string, try_normalize_path, write_string,
};
use crate::app_identity::{self, StartupPolicy};
use crate::win32_helpers::{current_user_sid, wide};

/// Marks the Explorer fallback. Manual launches never ask for elevation.
pub const PROMPT_ARG: &str = "--prompt-at-logon";
const PROMPT_MUTEX: &str = r"Local\OpenTaskbar.LogonPrompt";
const HANDOFF_PREFIX: &str = "--logon-handoff=";
const HANDOFF_TIMEOUT_MS: u32 = 15_000;

pub(super) fn prompt_requested(command: &str) -> bool {
    let (target, args) = parse_run_command(command);
    target.is_some() && args == PROMPT_ARG
}

pub(super) fn run_command(path: &str, prompt: bool) -> String {
    if prompt {
        format!("\"{path}\" {PROMPT_ARG}")
    } else {
        format!("\"{path}\"")
    }
}

pub fn supports_elevated_startup() -> bool {
    !cfg!(feature = "store") && app_identity::startup_policy() == StartupPolicy::RunKey
}

/// This is a Windows startup preference, never an imported dock setting.
pub fn elevated() -> bool {
    if !supports_elevated_startup() {
        return false;
    }
    let Some(key) = open_key(RUN_KEY, false) else {
        return false;
    };
    let command = read_string(key, VALUE_NAME);
    // SAFETY: the command is an owned copy and we own the key.
    unsafe { RegCloseKey(key) };
    command.as_deref().is_some_and(prompt_requested)
}

/// Only an explicit change to active portable startup can enable the prompt.
pub fn set_elevated(enabled: bool) -> Option<&'static str> {
    if !supports_elevated_startup() || !super::read().0 {
        return Some("StartupWriteError");
    }
    let Some(path) = std::env::current_exe()
        .ok()
        .and_then(|path| try_normalize_path(path.to_str()?))
        .filter(|path| is_valid_startup_executable(path, None))
    else {
        return Some("StartupPathError");
    };
    let command = run_command(&path, enabled);
    if command.len() > MAX_COMMAND_LENGTH {
        return Some("StartupPathError");
    }
    let Some(key) = open_key(RUN_KEY, true) else {
        return Some("StartupWriteError");
    };
    let written = write_string(key, VALUE_NAME, &command);
    // SAFETY: the write has completed and we own the key.
    unsafe { RegCloseKey(key) };
    if !written {
        return Some("StartupWriteError");
    }
    // Settings can run independently of the dock, including after an update.
    crate::logon_task::register(&path);
    None
}

/// Serialize the task and Explorer fallback while the consent dialog is up.
/// Let the child take the dock mutex and reclaim it on cancellation.
fn hand_off<T, G>(
    acquire: impl Fn() -> Option<T>,
    guard: impl FnOnce() -> Option<G>,
    request: impl FnOnce() -> bool,
) -> Option<T> {
    let _guard = guard()?;
    // Do not prompt when a dock is already running.
    drop(acquire()?);
    if request() { None } else { acquire() }
}

/// Called after checking startup state and waiting for Explorer. Helpers
/// and already elevated launches must not show a second prompt.
pub fn acquire_dock(is_startup: bool, args: &[String]) -> Option<SingleInstance> {
    let acquire = || SingleInstance::acquire(MUTEX_NAME);
    if let [arg] = args
        && let Some(parent) = arg.strip_prefix(HANDOFF_PREFIX)
    {
        let event = open_ready_event(parent.parse().ok()?)?;
        let lock = acquire()?;
        // SAFETY: the event is open for signalling and the dock lock is held.
        return (unsafe { SetEvent(event.as_raw_handle()) } != 0).then_some(lock);
    }
    if !is_startup || !elevated() {
        return acquire();
    }
    // SAFETY: reads the calling process's effective administrator membership.
    if unsafe { IsUserAnAdmin() } != 0 {
        return acquire();
    }
    hand_off(
        acquire,
        || SingleInstance::acquire(PROMPT_MUTEX),
        request_consent,
    )
}

// Both processes derive the name from their own Windows account. If UAC
// runs the child as a different user, it cannot complete this handoff.
fn ready_name(parent: u32) -> Option<Vec<u16>> {
    let sid = current_user_sid()?;
    Some(wide(&format!(
        r"Local\OpenTaskbar.LogonReady.{sid}.{parent}"
    )))
}

fn create_ready_event(parent: u32) -> Option<OwnedHandle> {
    let name = ready_name(parent)?;
    // SAFETY: the name is NUL-terminated. Adopt the returned handle once.
    unsafe {
        let raw = CreateEventW(std::ptr::null(), 1, 0, name.as_ptr());
        if raw.is_null() {
            return None;
        }
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        let event = OwnedHandle::from_raw_handle(raw);
        (!existed).then_some(event)
    }
}

fn open_ready_event(parent: u32) -> Option<OwnedHandle> {
    let name = ready_name(parent)?;
    // SAFETY: the name lives through the call. Adopt only a valid handle.
    unsafe {
        let raw = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        (!raw.is_null()).then(|| OwnedHandle::from_raw_handle(raw))
    }
}

fn request_consent() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(directory) = exe.parent() else {
        return false;
    };
    let file: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let cwd: Vec<u16> = directory.as_os_str().encode_wide().chain(Some(0)).collect();
    let Some(_com) = crate::com::ComApartment::sta() else {
        return false;
    };
    let parent = std::process::id();
    let Some(ready) = create_ready_event(parent) else {
        return false;
    };
    let parameters = wide(&format!("{HANDOFF_PREFIX}{parent}"));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: windows_sys::w!("runas"),
        lpFile: file.as_ptr(),
        lpParameters: parameters.as_ptr(),
        lpDirectory: cwd.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: all strings are owned and NUL-terminated. No registry paths
    // or arguments are forwarded. Both handles outlive the bounded wait.
    unsafe {
        if ShellExecuteExW(&raw mut info) == 0 || info.hProcess.is_null() {
            return false;
        }
        let child = OwnedHandle::from_raw_handle(info.hProcess);
        let handles = [ready.as_raw_handle(), child.as_raw_handle()];
        WaitForMultipleObjects(2, handles.as_ptr(), 0, HANDOFF_TIMEOUT_MS) == WAIT_OBJECT_0
    }
}

#[cfg(test)]
#[path = "../../tests/unit/startup_consent_tests.rs"]
mod tests;
