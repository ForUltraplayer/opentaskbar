//! Minimal zero-thread append-only logger with size-capped rotation.
//!
//! In addition to the level-tagged lines, this module hosts the structured
//! shell telemetry used by the recovery/shell integration layer:
//! `EVENT <name> seq=<n> key=value ...` and
//! `Result(reason/ok/verified/ms/error)` records.

// Logging is best-effort by design: a failed directory create, rename or write
// must never take down the dock, and there is nowhere to report the error.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 512 * 1024;
/// Check file size for rotation every N writes instead of calling `metadata()` on every line.
const ROTATE_CHECK_STRIDE: u64 = 16;
/// Rotation destination for the shared `log.txt`, matching the original build's naming.
pub const RUST_LOG_BACKUP_FILE_NAME: &str = "log.old.txt";
/// Short-lived Rust-only log name used before the shared `log.txt` path was restored.
const PRE_SHARED_LOG_FILE_NAME: &str = "opentaskbar.log";

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
/// Set by [`init_disabled`] for isolated preview processes so no log directory
/// creation, migration, rotation, or file append can happen.
static LOG_DISABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ROTATE_LOCK: Mutex<()> = Mutex::new(());
/// One append handle per process: log lines arrive in bursts, and the previous
/// open/write/close per line paid a `CreateFile` + `CloseHandle` for each.
static APPEND_HANDLE: Mutex<AppendHandle> = Mutex::new(AppendHandle { file: None });
static WRITE_COUNT: AtomicU64 = AtomicU64::new(0);
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
/// Cached opt-in state of the startup trace: `u8::MAX` = not read yet.
static STARTUP_TRACE: AtomicU8 = AtomicU8::new(u8::MAX);

/// The startup trace is opt-in: unset `OPENTASKBAR_STARTUP_TRACE` keeps it off,
/// so the default path does no formatting or allocation.
fn startup_trace_enabled() -> bool {
    let cached = STARTUP_TRACE.load(Ordering::Relaxed);
    if cached != u8::MAX {
        return cached == 1;
    }
    let enabled = std::env::var_os("OPENTASKBAR_STARTUP_TRACE").is_some();
    STARTUP_TRACE.store(u8::from(enabled), Ordering::Relaxed);
    enabled
}

/// If the default shared log does not exist yet but the former Rust-only log does,
/// move it over once so users only ever see a single diagnostics file.
fn migration_source(path: &Path) -> Option<PathBuf> {
    let is_shared_log = path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(crate::paths::RUST_LOG_FILE_NAME));
    if !is_shared_log || path.exists() {
        return None;
    }
    let legacy = path.with_file_name(PRE_SHARED_LOG_FILE_NAME);
    legacy.is_file().then_some(legacy)
}

/// Disables file logging for this process (used by isolated `--preview` mode)
/// so no directory creation, migration, rotation, or writes touch `%LOCALAPPDATA%`.
pub fn init_disabled() {
    LOG_DISABLED.store(true, Ordering::Release);
}

/// Returns whether file logging has been disabled via [`init_disabled`].
#[must_use]
pub fn is_disabled() -> bool {
    LOG_DISABLED.load(Ordering::Acquire)
}

pub fn init(path: PathBuf) {
    if is_disabled() {
        return;
    }
    // Honor the caller's path; only the default shared path gets the one-time migration.
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Some(legacy) = migration_source(&path) {
        let _ = fs::rename(legacy, &path);
    }
    match LOG_PATH.set(path.clone()) {
        Ok(()) => write_session_start(),
        Err(_) => {
            // Re-init with the same path is a no-op: every binary entry path
            // now inits up front, and later call sites keep their own init
            // calls without spamming stderr. A *different* path after the
            // first set is a programming error worth surfacing.
            if LOG_PATH.get() != Some(&path) {
                eprintln!("log: init called more than once; keeping the first log path");
            }
        }
    }
}

/// One `SessionStart` record per process. The shared log file is written by
/// the dock, Settings, worker helpers and watchdog-adjacent paths, so every
/// line that follows is attributable to the process (and, via `parent_pid`
/// and `args`, to whatever spawned it) instead of being an anonymous mix.
fn write_session_start() {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "?".to_owned());
    let args: Vec<String> = std::env::args().skip(1).collect();
    event(
        "SessionStart",
        &[
            ("parent_pid", parent_pid().to_string()),
            ("exe", exe),
            ("version", env!("CARGO_PKG_VERSION").to_owned()),
            ("args", sanitized_args(&args)),
        ],
    );
}

/// Parent process id on Windows (0 when unavailable or off-Windows). A
/// test-harness or launcher spawn is distinguishable from a logon launch by
/// its parent, which is exactly the ambiguity that made one incident's
/// broadcast sender unidentifiable from the shared log.
#[cfg(windows)]
fn parent_pid() -> u32 {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let own = std::process::id();
    // SAFETY: snapshot handle is closed on every path; the entry struct is
    // fully initialized with dwSize set before each fill call.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return 0;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut parent = 0;
        if Process32FirstW(snapshot, std::ptr::from_mut(&mut entry)) != 0 {
            loop {
                if entry.th32ProcessID == own {
                    parent = entry.th32ParentProcessID;
                    break;
                }
                if Process32NextW(snapshot, std::ptr::from_mut(&mut entry)) == 0 {
                    break;
                }
            }
        }
        windows_sys::Win32::Foundation::CloseHandle(snapshot);
        parent
    }
}

#[cfg(not(windows))]
fn parent_pid() -> u32 {
    0
}

/// Bounded, delimiter-safe rendering of a process's arguments for the
/// SessionStart record: at most the first 8 arguments, each truncated to 48
/// characters, joined with `|` so embedded spaces stay inside one field.
fn sanitized_args(args: &[String]) -> String {
    args.iter()
        .take(8)
        .map(|arg| arg.chars().take(48).collect::<String>().replace('|', "/"))
        .collect::<Vec<_>>()
        .join("|")
}

/// `[seconds.millis]` prefix payload. Millisecond resolution matters: the
/// shell-event bursts that precede failures (clear → remove → register →
/// degrade) all land inside a single wall-clock second.
fn format_timestamp(elapsed: std::time::Duration) -> String {
    format!("{}.{:03}", elapsed.as_secs(), elapsed.subsec_millis())
}

/// Rotation destination. The shared `log.txt` always rotates to `log.old.txt`;
/// a relocated/custom log path keeps its own name plus `.old`.
fn rotated_log_path(path: &Path) -> PathBuf {
    let is_shared_log = path.file_name().is_some_and(|name| {
        name.eq_ignore_ascii_case(crate::paths::RUST_LOG_FILE_NAME)
            || name.eq_ignore_ascii_case(crate::paths::LEGACY_RUST_LOG_FILE_NAME)
    });
    if is_shared_log {
        path.with_file_name(RUST_LOG_BACKUP_FILE_NAME)
    } else {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        path.with_file_name(format!("{name}.old"))
    }
}

/// Stable identity of an open file: device/volume plus file index/inode. The
/// path's identity changes when another process rotates the log, while the
/// already-open handle keeps pointing at the renamed file.
type FileId = (u64, u64);

/// Creation time cannot serve as the identity: a file recreated under a name
/// that was renamed or deleted seconds earlier inherits the old creation time
/// (name tunneling), which is exactly what a rotation by another process does.
#[cfg(windows)]
fn file_id(file: &fs::File) -> Option<FileId> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` owns a live handle for the duration of the call and `info`
    // is a writable structure of the type the API fills.
    let ok = unsafe {
        GetFileInformationByHandle(file.as_raw_handle(), std::ptr::from_mut(&mut info)) != 0
    };
    ok.then(|| {
        let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        (u64::from(info.dwVolumeSerialNumber), index)
    })
}

/// Identity of the file `path` names right now, or `None` when it is missing.
#[cfg(windows)]
fn path_id(path: &Path) -> Option<FileId> {
    use std::os::windows::fs::OpenOptionsExt;
    // Access 0 only queries attributes, so it never conflicts with a writer.
    let file = OpenOptions::new().access_mode(0).open(path).ok()?;
    file_id(&file)
}

#[cfg(not(windows))]
fn file_id(file: &fs::File) -> Option<FileId> {
    file.metadata().ok().as_ref().map(metadata_id)
}

#[cfg(not(windows))]
fn path_id(path: &Path) -> Option<FileId> {
    fs::metadata(path).ok().as_ref().map(metadata_id)
}

#[cfg(not(windows))]
fn metadata_id(metadata: &fs::Metadata) -> FileId {
    use std::os::unix::fs::MetadataExt;
    (metadata.dev(), metadata.ino())
}

/// The shared log's append handle, kept across lines and reopened whenever the
/// path no longer names the file the handle was opened on (rotation by this or
/// another process, truncation, deletion).
#[derive(Default)]
struct AppendHandle {
    file: Option<(fs::File, Option<FileId>)>,
}

impl AppendHandle {
    fn append(&mut self, path: &Path, line: &[u8]) -> std::io::Result<()> {
        let current = path_id(path);
        let reusable =
            current.is_some() && self.file.as_ref().is_some_and(|(_, id)| *id == current);
        if !reusable {
            let file = OpenOptions::new().create(true).append(true).open(path)?;
            let id = file_id(&file);
            self.file = Some((file, id));
        }
        let Some((file, _)) = self.file.as_mut() else {
            return Ok(());
        };
        file.write_all(line)
    }
}

fn write_line(level: &str, message: &str) {
    if is_disabled() {
        return;
    }
    let Some(path) = LOG_PATH.get() else {
        return;
    };
    let count = WRITE_COUNT.fetch_add(1, Ordering::Relaxed);
    if count.is_multiple_of(ROTATE_CHECK_STRIDE)
        && let Ok(_rotate_guard) = ROTATE_LOCK.try_lock()
        && fs::metadata(path).is_ok_and(|m| m.len() > MAX_LOG_BYTES)
    {
        let backup = rotated_log_path(path);
        let _ = fs::rename(path, backup);
    }
    let ts = format_timestamp(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default(),
    );
    let line = format!("[{ts}] [{level}] {message}\n");
    if let Ok(mut append) = APPEND_HANDLE.lock() {
        let _ = append.append(path, line.as_bytes());
    }
}

pub fn info(message: impl AsRef<str>) {
    write_line("INFO", message.as_ref());
}

pub fn warn(message: impl AsRef<str>) {
    write_line("WARN", message.as_ref());
}

pub fn error(message: impl AsRef<str>) {
    write_line("ERROR", message.as_ref());
}

pub fn debug(message: impl AsRef<str>) {
    if debug_enabled() {
        write_line("DEBUG", message.as_ref());
    }
}

/// Whether verbose logging is enabled. Cached: the flag is read on hot paths
/// and does not change while the process runs.
pub fn debug_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OT_VERBOSE_LOG").is_some_and(|v| v == "1"))
}

// ---- Structured shell telemetry -------------------------------------------------

/// Monotonically increasing per-process event/broadcast sequence (never 0).
/// Mirrors `ShellTelemetry.NextSequence()` so a broadcast we sent ourselves
/// can be distinguished from a real Explorer restart during log correlation.
pub fn next_sequence() -> u64 {
    SEQUENCE.fetch_add(1, Ordering::Relaxed) + 1
}

/// Field list for [`event`]: every structured event carries a per-process
/// monotonic `seq` and the writing process's `proc` id unless the caller
/// already supplied them (AppBarMessage passes its own `seq` and uses `pid`
/// for Explorer's pid, so `proc` stays unambiguous beside it). Without this,
/// events from the several processes sharing one log file interleave with
/// no ordering or attribution.
fn event_fields(fields: &[(&str, String)], seq: u64, proc_pid: u64) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::with_capacity(fields.len() + 2);
    if !fields.iter().any(|(key, _)| *key == "seq") {
        out.push(("seq".to_owned(), seq.to_string()));
    }
    if !fields.iter().any(|(key, _)| *key == "proc") {
        out.push(("proc".to_owned(), proc_pid.to_string()));
    }
    out.extend(
        fields
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone())),
    );
    out
}

/// Writes a shell event with named fields in `key=value` form.
/// Use the `shell_event!` macro for the reference-style `EVENT name key=value` sugar.
pub fn event(name: &str, fields: &[(&str, String)]) {
    let owned = event_fields(fields, next_sequence(), u64::from(std::process::id()));
    let parts: Vec<String> = owned
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    info(format!("EVENT {name} {}", parts.join(" ")));
}

/// Logs a reconciliation/repair result with reason, success, verification and
/// optional extra fields. Mirrors `ShellTelemetry.Result(...)`.
pub fn result(operation: &str, reason: &str, ok: bool, verified: bool, fields: &[(&str, String)]) {
    let mut all = Vec::with_capacity(fields.len() + 3);
    all.push(("reason", reason.to_owned()));
    all.push(("ok", ok.to_string()));
    all.push(("verified", verified.to_string()));
    all.extend(fields.iter().map(|(k, v)| (*k, v.clone())));
    event(operation, &all);
}

/// Returns elapsed whole milliseconds since `start`, for `ms=` telemetry fields.
pub fn elapsed_ms(start: Instant) -> u128 {
    start.elapsed().as_millis()
}

static STARTUP_ORIGIN: OnceLock<Instant> = OnceLock::new();

/// Monotonic milliseconds since this process's first startup mark. The origin
/// is a process-local `Instant`, so the value never jumps with the wall clock.
pub fn startup_elapsed_ms() -> u128 {
    STARTUP_ORIGIN
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis()
}

/// Emits one structured startup-lifecycle event with a monotonic timestamp.
/// Call only at real transitions: one line per event, never in a loop.
pub fn startup_mark(stage: &str, fields: &[(&str, String)]) {
    if !startup_trace_enabled() {
        return;
    }
    let mut all: Vec<(&str, String)> = Vec::with_capacity(fields.len() + 2);
    all.push(("stage", stage.to_owned()));
    all.push(("ms", startup_elapsed_ms().to_string()));
    all.extend(fields.iter().map(|(key, value)| (*key, value.clone())));
    event("Startup", &all);
}

/// Builds `EVENT name key=value` fields with the same shape as `ShellTelemetry`.
#[macro_export]
macro_rules! shell_event {
    ($name:expr $(, $key:ident = $value:expr)* $(,)?) => {{
        let fields: &[(&str, String)] = &[ $( (stringify!($key), ::std::string::ToString::to_string(&$value)) ),* ];
        $crate::log::event($name, fields);
    }};
}

/// Builds a `Result(reason/ok/verified)` event with optional extra fields.
#[macro_export]
macro_rules! shell_result {
    ($operation:expr, $reason:expr, $ok:expr, $verified:expr $(, $key:ident = $value:expr)* $(,)?) => {{
        let fields: &[(&str, String)] = &[ $( (stringify!($key), ::std::string::ToString::to_string(&$value)) ),* ];
        $crate::log::result($operation, $reason, $ok, $verified, fields);
    }};
}

// ---- Failure reporting ----------------------------------------------------------

/// Resolves a localization key the way `AppLog.ResolveMessage` does. The
/// locale catalog is owned by ; core deliberately falls back to the key
/// itself (and substitutes `{0}`-style arguments) so logging never depends on
/// a UI crate or throws on a missing key.
pub fn resolve_message(message_key: &str, arguments: &[&str]) -> String {
    if message_key.trim().is_empty() {
        return String::new();
    }
    // Same single-pass substitution as `i18n::t_fmt`: sequential `str::replace` calls also
    // rewrote `{n}` sequences that arrived inside previously inserted argument text.
    crate::i18n::substitute_placeholders(message_key, arguments)
}

#[cfg(test)]
#[path = "../tests/unit/log_tests.rs"]
mod tests;
