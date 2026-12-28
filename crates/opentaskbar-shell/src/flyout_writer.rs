//! Flyout position journal writer with a generation counter and PID-checked
//! restore. Mirrors `ShellFlyoutPositionRegistry` +
//! `ShellFlyoutPositionJournal`: the dock records where Windows placed Start,
//! Search and Control Center *before* it anchors them, and restores those
//! positions on shutdown or hard-kill recovery.
//!
//! The journal format is shared with the native C watchdog (`flyout-positions.txt`,
//! `<hwnd> <pid> <left> <top>` per line). Writing is gated by the
//! `native_flyout_reposition` flag (default **false**) because an incorrect
//! reposition loop can disturb Explorer; recovery reading always stays active.
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)] // best-effort filesystem/registration cleanup
#![allow(clippy::undocumented_unsafe_blocks)]
// legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments
// `serde_json` is only a transitive dependency here, so the method-call closure
// cannot be spelled as `serde_json::Value::as_bool`.
#![allow(clippy::redundant_closure_for_method_calls)]

use crate::flyout_journal;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI8, AtomicU64, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
};

/// -1 = follow `DockSettings.extra["native_flyout_reposition"]`, 0/1 = override.
static ENABLED_OVERRIDE: AtomicI8 = AtomicI8::new(-1);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static REGISTRY: Mutex<Registry> = Mutex::new(Registry::new());

const MAX_ENTRIES: usize = 16;
const FLAG_NAME: &str = "native_flyout_reposition";

/// Exact executable file names of each shell flyout host. Shared with the
/// reposition workers so discovery and journaling cannot drift apart.
pub const START_EXE: &str = "startmenuexperiencehost.exe";
pub const SEARCH_EXES: &[&str] = &["searchhost.exe", "searchapp.exe"];
pub const SHELL_EXPERIENCE_EXE: &str = "shellexperiencehost.exe";
/// Quick Settings hosts by Windows version: ShellExperienceHost up to
/// Windows 11 23H2, `ShellHost.exe` from 24H2 on, SystemSettings on
/// Windows 10. Missing the 24H2 host silently disables Control Center
/// anchoring and journaling there (discovery is exact-exe-match).
pub const CONTROL_CENTER_EXES: &[&str] =
    &[SHELL_EXPERIENCE_EXE, "shellhost.exe", "systemsettings.exe"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlyoutPosition {
    pub hwnd: usize,
    pub pid: u32,
    pub left: i32,
    pub top: i32,
}

#[derive(Default)]
struct Registry {
    positions: Vec<FlyoutPosition>,
}

impl Registry {
    const fn new() -> Self {
        Self {
            positions: Vec::new(),
        }
    }
}

fn journal_path() -> PathBuf {
    opentaskbar_core::paths::journal_path("flyout-positions.txt")
}

fn flag_enabled() -> bool {
    match ENABLED_OVERRIDE.load(Ordering::Relaxed) {
        0 => false,
        1 => true,
        _ => opentaskbar_core::settings::load_from(&opentaskbar_core::paths::settings_path())
            .extra
            .get(FLAG_NAME)
            .and_then(|value| value.as_bool())
            .unwrap_or(false),
    }
}

/// Overrides the settings flag; `None` returns to reading `DockSettings.extra`.
pub fn set_enabled(value: Option<bool>) {
    ENABLED_OVERRIDE.store(
        match value {
            Some(true) => 1,
            Some(false) => 0,
            None => -1,
        },
        Ordering::Relaxed,
    );
}

pub fn is_enabled() -> bool {
    flag_enabled()
}

/// Changes when the flyouts are restored; in-flight reposition loops capture it
/// before moving a window and must stop when it differs.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

pub fn is_current(captured: u64) -> bool {
    captured == generation()
}

/// Only a settled flyout (>= 100x100) is journalable; small entrance-animation
/// rects must never overwrite the original position.
#[must_use]
pub fn rect_is_journalable(width: i32, height: i32) -> bool {
    width >= 100 && height >= 100
}

/// Records the original position of a single flyout handle and persists the
/// journal. No-op when `native_flyout_reposition` is off or the rect is a
/// transient animation frame.
pub fn remember(hwnd: usize, pid: u32, left: i32, top: i32, width: i32, height: i32) {
    if hwnd == 0 || pid == 0 || !rect_is_journalable(width, height) || !flag_enabled() {
        return;
    }
    let Ok(mut registry) = REGISTRY.lock() else {
        return;
    };
    // Only the first position seen for a handle is trustworthy: after that the
    // dock itself may already have moved it.
    if registry
        .positions
        .iter()
        .any(|position| position.hwnd == hwnd)
    {
        return;
    }
    prune_dead(&mut registry);
    registry.positions.push(FlyoutPosition {
        hwnd,
        pid,
        left,
        top,
    });
    persist(&registry);
}

fn prune_dead(registry: &mut Registry) {
    registry.positions.retain(|position| {
        // SAFETY: checking liveness/ownership of a previously observed window.
        unsafe {
            let hwnd = position.hwnd as HWND;
            let mut current = 0u32;
            GetWindowThreadProcessId(hwnd, &mut current);
            IsWindow(hwnd) != 0 && current == position.pid
        }
    });
}

fn persist(registry: &Registry) {
    let path = journal_path();
    let Some(parent) = path.parent() else {
        return;
    };
    if let Err(err) = fs::create_dir_all(parent) {
        log_write_failure(&path, "create directory", &err);
        return;
    }
    let mut contents = String::new();
    for position in registry.positions.iter().take(MAX_ENTRIES) {
        let _ = writeln!(
            contents,
            "{} {} {} {}",
            position.hwnd, position.pid, position.left, position.top
        );
    }
    let tmp = temp_path(&path);
    if let Err(err) = fs::write(&tmp, contents) {
        log_write_failure(&path, "write temporary file", &err);
        return;
    }
    if fs::rename(&tmp, &path).is_err() {
        // Windows rename can fail on a locked destination; the guarded retry is
        // the last chance to keep the journal current.
        let retried = if path.exists() && fs::remove_file(&path).is_ok() {
            fs::rename(&tmp, &path)
        } else {
            Err(std::io::Error::other("destination still locked"))
        };
        if let Err(err) = retried {
            log_write_failure(&path, "atomic replace", &err);
            let _ = fs::remove_file(&tmp);
        }
    }
}

fn log_write_failure(path: &Path, operation: &str, err: &std::io::Error) {
    opentaskbar_core::log::warn(format!(
        "Flyout journal write failed ({operation}) at {}: {err}; crash recovery may be degraded",
        path.display()
    ));
}

/// Delegates to `flyout_journal::tmp_path` so both writers share one
/// unique-temp naming scheme (each write gets its own temp file, so racing
/// writers cannot clobber each other's in-flight journal).
#[must_use]
pub fn temp_path(path: &Path) -> PathBuf {
    flyout_journal::tmp_path(path)
}

/// Reads the on-disk journal (also used after a hard kill, when the in-process
/// registry is gone). Parsing lives in `flyout_journal` so the recovery reader
/// and the generation/seq writer can never drift apart: extended lines
/// (`... generation=N seq=M`) are accepted here too.
pub fn read() -> Vec<FlyoutPosition> {
    read_from(&journal_path()).unwrap_or_default()
}

fn read_from(path: &Path) -> Option<Vec<FlyoutPosition>> {
    let positions = flyout_journal::read_for_recovery(path)?
        .into_iter()
        .map(|(position, _)| FlyoutPosition {
            hwnd: position.handle,
            pid: position.pid,
            left: position.left,
            top: position.top,
        })
        .collect();
    Some(positions)
}

pub fn clear() {
    let _ = fs::remove_file(journal_path());
}

fn move_back(position: FlyoutPosition) -> bool {
    // SAFETY: restoring position of a window we previously recorded, without
    // resize/Z-order/focus side effects.
    unsafe {
        let mut pid = 0;
        if GetWindowThreadProcessId(position.hwnd as HWND, &raw mut pid) == 0 || pid != position.pid
        {
            return false;
        }
        let requested = SetWindowPos(
            position.hwnd as HWND,
            std::ptr::null_mut(),
            position.left,
            position.top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        ) != 0;
        let mut rect = RECT::default();
        pid = 0;
        requested
            && GetWindowThreadProcessId(position.hwnd as HWND, &raw mut pid) != 0
            && pid == position.pid
            && GetWindowRect(position.hwnd as HWND, &raw mut rect) != 0
            && rect.left == position.left
            && rect.top == position.top
    }
}

/// Recovery has three outcomes, not two. A flyout host that has not created its
/// window yet (watchdog runs at startup) must keep the journal just like a
/// foreign-owned handle: deleting it would permanently lose the only recovery
/// clue for a late-starting Start/Search host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JournalDisposition {
    Restored,
    Deferred,
    ForeignOwned,
}

/// Pure classifier: `None` = window not alive yet, `Some(true)` = restored,
/// `Some(false)` = recycled/foreign handle. Deferred wins over foreign-owned so
/// the journal survives until the late window can be restored.
fn classify_disposition(outcomes: impl IntoIterator<Item = Option<bool>>) -> JournalDisposition {
    let mut foreign = false;
    for outcome in outcomes {
        match outcome {
            None => return JournalDisposition::Deferred,
            Some(false) => foreign = true,
            Some(true) => {}
        }
    }
    if foreign {
        JournalDisposition::ForeignOwned
    } else {
        JournalDisposition::Restored
    }
}

fn restore_positions(positions: Vec<FlyoutPosition>) -> bool {
    let mut outcomes = Vec::with_capacity(positions.len());
    for position in positions {
        // SAFETY: PID check prevents a recycled HWND from moving an unrelated app.
        unsafe {
            if IsWindow(position.hwnd as HWND) == 0 {
                outcomes.push(None);
                continue;
            }
            let mut current = 0u32;
            GetWindowThreadProcessId(position.hwnd as HWND, &mut current);
            if current != position.pid {
                outcomes.push(Some(false));
                continue;
            }
        }
        // An asynchronous move may still be pending. Keep the journal until a
        // subsequent observation confirms the requested position.
        outcomes.push(move_back(position).then_some(true));
    }
    let disposition = classify_disposition(outcomes);
    if disposition == JournalDisposition::Restored {
        clear();
    }
    disposition == JournalDisposition::Restored
}

/// Stops any pending moves (bumping the generation) and returns every still-valid
/// window to its original position. Called on every taskbar shutdown path.
pub fn restore() -> bool {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    let positions = {
        let Ok(mut registry) = REGISTRY.lock() else {
            return false;
        };
        let positions = registry.positions.clone();
        registry.positions.clear();
        positions
    };
    let mut positions = if positions.is_empty() {
        let Some(saved) = read_from(&journal_path()) else {
            return false;
        };
        saved
    } else {
        positions
    };
    // A flyout host that closed its window since took the moved position with it. Counting
    // it as unrestored would make every later exit look like a crash to the watchdog.
    positions.retain(|position| still_owned(*position));
    restore_positions(positions)
}

/// Whether the recorded window still exists and belongs to the process it was recorded for.
fn still_owned(position: FlyoutPosition) -> bool {
    let mut pid = 0;
    // SAFETY: read-only query with a valid out pointer; a dead handle returns 0.
    let thread = unsafe { GetWindowThreadProcessId(position.hwnd as HWND, &raw mut pid) };
    thread != 0 && pid == position.pid
}

/// Recovery path for a hard kill: use only the journal, since the in-process
/// registry died with the app. Idempotent; a recycled handle keeps the journal
/// for a later recovery pass.
pub fn restore_from_journal() -> bool {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut registry) = REGISTRY.lock() {
        registry.positions.clear();
    }
    read_from(&journal_path()).is_some_and(restore_positions)
}

// ---- Window discovery -----------------------------------------------------------

/// Compares the UTF-16 executable basename against ASCII lowercase `names`
/// without allocating temporary `String`s.
fn utf16_exe_name_matches(exe: &[u16], names: &[&str]) -> bool {
    let start = exe
        .iter()
        .rposition(|&u| u == u16::from(b'\\') || u == u16::from(b'/'))
        .map_or(0, |idx| idx + 1);
    let mut base = &exe[start..];
    while let Some(&first) = base.first() {
        if first == u16::from(b' ') || first == u16::from(b'\t') {
            base = &base[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = base.last() {
        if last == u16::from(b' ') || last == u16::from(b'\t') {
            base = &base[..base.len() - 1];
        } else {
            break;
        }
    }
    names.iter().any(|candidate| {
        let bytes = candidate.as_bytes();
        base.len() == bytes.len()
            && base
                .iter()
                .copied()
                .zip(bytes.iter().copied())
                .all(|(u, b)| u <= 0x7f && (u as u8).eq_ignore_ascii_case(&b))
    })
}

fn process_matches_exe_names(pid: u32, names: &[&str]) -> bool {
    // SAFETY: limited query handle closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        use windows_sys::Win32::Foundation::CloseHandle;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        ok != 0 && len > 0 && utf16_exe_name_matches(&buffer[..len as usize], names)
    }
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    // SAFETY: reading one DWORD from a live window.
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            std::ptr::from_mut(&mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    hr == 0 && cloaked != 0
}

/// Exact executable file name (never a partial `ends_with`).
#[must_use]
pub fn exe_file_name(exe: &str) -> &str {
    exe.rsplit(['\\', '/']).next().unwrap_or(exe)
}

#[cfg(test)]
fn exe_name_matches(exe: &str, names: &[&str]) -> bool {
    let name = exe_file_name(exe).trim().to_ascii_lowercase();
    names.iter().any(|candidate| name == *candidate)
}

/// Finds visible, uncloaked shell flyout windows belonging to one of `exe_names`.
pub fn find_flyout_windows(exe_names: &[&str]) -> Vec<(usize, u32)> {
    struct VisitContext<'a> {
        names: &'a [&'a str],
        pid_cache: std::collections::HashMap<u32, bool>,
        output: Vec<(usize, u32)>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` carries a borrowed context alive for the enumeration.
        unsafe {
            let ctx = &mut *(lparam as *mut VisitContext<'_>);
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            // Check cheap window geometry before cross-process DWM RPC (`is_cloaked`).
            let mut rect: RECT = std::mem::zeroed();
            let got_rect =
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rect) != 0;
            if !got_rect
                || !rect_is_journalable(rect.right - rect.left, rect.bottom - rect.top)
                || is_cloaked(hwnd)
            {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 {
                return 1;
            }
            let matched = *ctx
                .pid_cache
                .entry(pid)
                .or_insert_with(|| process_matches_exe_names(pid, ctx.names));
            if matched {
                ctx.output.push((hwnd as usize, pid));
            }
            1
        }
    }

    let mut context = VisitContext {
        names: exe_names,
        pid_cache: std::collections::HashMap::new(),
        output: Vec::new(),
    };
    // SAFETY: synchronous enumeration; the context outlives every callback.
    unsafe {
        EnumWindows(Some(visit), std::ptr::from_mut(&mut context) as LPARAM);
    }
    context.output
}

/// Records Start's original position (Windows 10/11 `StartMenuExperienceHost`).
pub fn write_start() {
    for (hwnd, pid) in find_flyout_windows(&[START_EXE]) {
        if let Some((left, top, width, height)) = window_origin(hwnd) {
            remember(hwnd, pid, left, top, width, height);
        }
    }
}

/// Records Windows Search's original position (`SearchHost.exe` / SearchApp on
/// Windows 10).
pub fn write_search() {
    for (hwnd, pid) in find_flyout_windows(SEARCH_EXES) {
        if let Some((left, top, width, height)) = window_origin(hwnd) {
            remember(hwnd, pid, left, top, width, height);
        }
    }
}

/// Records Control Center / Quick Settings' original position. Windows 11 hosts
/// it in `ShellExperienceHost.exe`, Windows 10 in `SystemSettings.exe`.
pub fn write_control_center() {
    for (hwnd, pid) in find_flyout_windows(CONTROL_CENTER_EXES) {
        if let Some((left, top, width, height)) = window_origin(hwnd) {
            remember(hwnd, pid, left, top, width, height);
        }
    }
}

fn window_origin(hwnd: usize) -> Option<(i32, i32, i32, i32)> {
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    // SAFETY: reading the rect of a window discovered in this enumeration pass.
    if unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd as HWND, &mut rect)
    } != 0
    {
        Some((
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
        ))
    } else {
        None
    }
}

#[cfg(test)]
#[path = "../tests/unit/flyout_writer_tests.rs"]
mod tests;
