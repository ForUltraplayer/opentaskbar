//! Bounded, local-only crash and hang diagnostics for the Dock process.
//!
//! Writes at most [`MAX_DUMPS`] minidumps under
//! `%LOCALAPPDATA%\OpenTaskbar\crashes`:
//!
//! - one from the unhandled-exception filter for native faults (a reserved
//!   stack guarantee keeps a stack overflow writable),
//! - one from a guard thread when the Dock UI thread stops answering messages.
//!
//! Dumps use `MiniDumpNormal | MiniDumpWithThreadInfo`: thread stacks and the
//! module list, never full process memory. Stacks can contain window titles or
//! file paths that were in memory, so the files stay inside the user profile
//! with its inherited ACL and are never uploaded. The guard thread also stays
//! silent during shutdown, where long AppBar waits are expected.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]

use std::fs;
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Diagnostics::Debug::{
    EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, MINIDUMP_EXCEPTION_INFORMATION, MiniDumpNormal,
    MiniDumpWithThreadInfo, MiniDumpWriteDump, SetUnhandledExceptionFilter,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, SetThreadStackGuarantee,
};
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SMTO_BLOCK, SendMessageTimeoutW, WM_NULL};

/// How often the guard probes the UI thread, how long one probe may take, and
/// how many consecutive failures mean a real hang (not a rebuild or a busy pass).
const PROBE_INTERVAL: Duration = Duration::from_secs(5);
const PROBE_TIMEOUT_MS: u32 = 4_000;
const HANG_MISSES: u32 = 2;
/// Total dumps kept on disk; older ones are pruned before a new one is written.
const MAX_DUMPS: usize = 2;
const DUMP_DIR: &str = "crashes";

static INSTALLED: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static DUMPED: AtomicBool = AtomicBool::new(false);

/// Installs the exception filter and starts the UI-thread guard. Call once on
/// the Dock UI thread before the message loop; other entry modes never call it.
pub(crate) fn install() {
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    // SAFETY: called on the UI thread before any Dock work. The guarantee gives
    // the stack-overflow exception handler enough stack to write a dump.
    unsafe {
        let mut guarantee = 256 * 1024;
        let _ = SetThreadStackGuarantee(&raw mut guarantee);
        SetUnhandledExceptionFilter(Some(exception_filter));
    }
    let spawned = std::thread::Builder::new()
        .name("opentaskbar-crash-guard".into())
        .spawn(guard_loop);
    if let Err(error) = spawned {
        opentaskbar_core::log::warn(format!("Crash guard thread could not start: {error}"));
    }
}

/// Ends the guard before shutdown work that can legitimately block the UI
/// thread for seconds (AppBar calls, taskbar restore).
pub(crate) fn stop() {
    STOP.store(true, Ordering::SeqCst);
}

unsafe extern "system" fn exception_filter(exception: *const EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the exception pointers are supplied by the OS for this handler
    // and only read here; the dump write is best effort.
    unsafe {
        if !DUMPED.swap(true, Ordering::SeqCst) {
            let mut code = 0i32;
            let mut address = 0usize;
            if !exception.is_null() {
                let record = (*exception).ExceptionRecord;
                if !record.is_null() {
                    code = (*record).ExceptionCode.0;
                    address = (*record).ExceptionAddress as usize;
                }
            }
            let dump = write_dump("exception", (!exception.is_null()).then_some(exception));
            opentaskbar_core::log::error(format!(
                "FATAL EXCEPTION code={code:#010x} address={address:#x} dump={}",
                dump.as_ref().map_or_else(
                    || "unavailable".to_owned(),
                    |path| path.display().to_string()
                )
            ));
        }
    }
    EXCEPTION_CONTINUE_SEARCH
}

/// Wakes every [`PROBE_INTERVAL`] and asks the current primary Dock whether it
/// is still dispatching messages. A nested flyout loop still answers, so only
/// a genuinely stuck UI thread produces a dump.
fn guard_loop() {
    let mut misses = 0u32;
    let mut last_hwnd = 0usize;
    while !STOP.load(Ordering::SeqCst) {
        std::thread::sleep(PROBE_INTERVAL);
        if STOP.load(Ordering::SeqCst) {
            return;
        }
        let hwnd = crate::dock::run::active_dock_hwnds()
            .first()
            .copied()
            .unwrap_or(0);
        if hwnd == 0 {
            misses = 0;
            last_hwnd = 0;
            continue;
        }
        if hwnd != last_hwnd {
            last_hwnd = hwnd;
            misses = 0;
        }
        let mut result = 0usize;
        // SAFETY: WM_NULL is a no-op probe; the timeout bounds a hung target.
        let replied = unsafe {
            SendMessageTimeoutW(
                HWND(hwnd as *mut _),
                WM_NULL,
                WPARAM(0),
                LPARAM(0),
                SMTO_BLOCK,
                PROBE_TIMEOUT_MS,
                Some(&raw mut result),
            )
        };
        if STOP.load(Ordering::SeqCst) {
            return;
        }
        // The Dock can be rebuilt between the probe and now: only a timeout on
        // the same live window counts as a hang.
        let same_window = unsafe { IsWindow(Some(HWND(hwnd as *mut _))).as_bool() }
            && crate::dock::run::active_dock_hwnds().first() == Some(&hwnd);
        if replied != LRESULT(0) && same_window {
            misses = 0;
            continue;
        }
        if !same_window {
            misses = 0;
            continue;
        }
        misses += 1;
        if misses >= HANG_MISSES && !DUMPED.swap(true, Ordering::SeqCst) {
            let dump = write_dump("hang", None);
            opentaskbar_core::log::error(format!(
                "UI THREAD UNRESPONSIVE for at least {} ms; dump={}",
                u64::from(HANG_MISSES) * u64::from(PROBE_TIMEOUT_MS),
                dump.as_ref().map_or_else(
                    || "unavailable".to_owned(),
                    |path| path.display().to_string()
                )
            ));
            return;
        }
    }
}

/// Writes one dump and prunes older files. `exception` is set only when called
/// from the exception filter.
fn write_dump(kind: &str, exception: Option<*const EXCEPTION_POINTERS>) -> Option<PathBuf> {
    let dir = opentaskbar_core::paths::shared_app_data_dir().join(DUMP_DIR);
    fs::create_dir_all(&dir).ok()?;
    prune_dumps(&dir);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    // SAFETY: process id has no preconditions.
    let pid = unsafe { GetCurrentProcessId() };
    let path = dir.join(format!("OpenTaskBar-{kind}-{pid}-{stamp}.dmp"));
    let file = fs::File::create(&path).ok()?;
    let exception_info = MINIDUMP_EXCEPTION_INFORMATION {
        // SAFETY: thread id query has no preconditions.
        ThreadId: unsafe { GetCurrentThreadId() },
        ExceptionPointers: exception
            .map_or(std::ptr::null_mut(), <*const EXCEPTION_POINTERS>::cast_mut),
        ClientPointers: windows_core::BOOL(0),
    };
    // SAFETY: the file handle and process handle are valid for this call; the
    // exception info (when present) outlives it; the dump type excludes full
    // memory so it stays small and bounded.
    let written = unsafe {
        MiniDumpWriteDump(
            GetCurrentProcess(),
            pid,
            HANDLE(file.as_raw_handle() as _),
            MiniDumpNormal | MiniDumpWithThreadInfo,
            exception.map(|_| &raw const exception_info),
            None,
            None,
        )
    };
    drop(file);
    if written.is_ok() {
        Some(path)
    } else {
        let _ = fs::remove_file(&path);
        None
    }
}

/// Keeps the dump directory bounded: only the newest `MAX_DUMPS - 1` remain
/// before a new file is written.
fn prune_dumps(dir: &std::path::Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut dumps: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dmp"))
        })
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    dumps.sort_by_key(|(modified, _)| *modified);
    let keep = MAX_DUMPS.saturating_sub(1);
    for (_, path) in dumps.into_iter().rev().skip(keep) {
        let _ = fs::remove_file(path);
    }
}
