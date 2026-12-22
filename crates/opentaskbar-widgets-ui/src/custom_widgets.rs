//! User-created widgets.
//!
//! A custom widget is a folder under `%LOCALAPPDATA%\OpenTaskbar\Widgets\<slug>\`
//! containing `widget.json` and a small program. OpenTaskbar launches that program
//! as a sidecar and speaks newline-delimited JSON on stdin/stdout. Every request
//! carries a protocol version and sequence number:
//!
//! ```text
//! host   -> {"cmd":"poll","protocol":1,"seq":4}
//! widget -> {"protocol":1,"seq":4,"chip":{...},"flyout":{...}}
//! host   -> {"cmd":"secret","name":"widget:<your-slug>:token","protocol":1,"seq":5}
//! widget -> {"protocol":1,"seq":5,"value":"..."}
//!
//! A sidecar may only request secrets under its own `widget:<slug>:` namespace; every other
//! name (including AI provider keys such as `api-key:deepseek`) receives an empty value.
//! host   -> {"cmd":"click","id":7,"protocol":1,"seq":6}
//! widget -> {"protocol":1,"seq":6,"action":"openUrl","target":"https://..."}
//! ```
//!
//! The host never learns HTTP, JSONPath or credentials: the widget owns its data
//! source. A sidecar runs in a kill-on-close Job Object, is approved once by the
//! user (manifest hash pinned), and can never block the UI thread.
//!
//! # Elevated security boundary
//!
//! The widget root (`%LOCALAPPDATA%\OpenTaskbar\Widgets`), the sidecar
//! executables inside it, and the `CustomWidgetConsent` entry in
//! `settings.json` are all writable by the same user's unelevated processes.
//! Production trust is explicit: the app sets it once at startup via
//! [`set_user_content_trusted`], and an elevated production instance is
//! untrusted. Unit tests run trusted (`cfg!(test)`) so they can exercise the
//! sidecar machinery without an elevated CI token changing behavior. While
//! untrusted, manifests are not scanned, consent is ignored, sidecars are
//! invalidated, and no sidecar is launched.
//!
//! This is a bounded isolation fix, not full closure of OTB-051: the elevated
//! instance still reads other user-writable configuration from
//! `%LOCALAPPDATA%` (notably `settings.json`, theme packs, and widget icon
//! paths). Those remain residual trust-boundary inputs; only custom-widget
//! manifests, sidecar executables and `CustomWidgetConsent` are refused here.
//!
//! In the elevated UI, custom widgets are simply absent from the widget list;
//! Settings shows the generic unavailable status and does not offer the
//! Approve action, because approval cannot take effect there. One warning line
//! is written to the log explaining the refusal.
#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::expect_used)]
#![allow(clippy::cast_lossless, clippy::explicit_iter_loop)]

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::ffi::c_void;
use std::fmt::Write as FmtWrite;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::paths;
use opentaskbar_core::settings::{DockSettings, save_to, settings_path, try_load_from};
use opentaskbar_core::threads::WorkerSlot;
use serde_json::Value;
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};

use opentaskbar_design::widget_pack::parse_json_lenient;
use opentaskbar_platform::{pins, toast};
use opentaskbar_ui::chip_spec::WidgetIcon;
use opentaskbar_ui::flyout::{BarTone, FlyoutBlock, FlyoutSpec};
use std::borrow::Cow;

use super::catalog_ops::setting_value;
use super::registry::{
    HardwareNeed, ShrinkPriority, WIDGET_CATEGORIES, WidgetDescriptor, WidgetDescriptorHandle,
};
use super::widget_icons::{resolve_widget_icon, safe_id};

pub const ID_PREFIX: &str = "custom:";
pub const PROTOCOL_VERSION: u32 = 1;
const MANIFEST_FILE: &str = "widget.json";
const MAX_WIDGETS: usize = 64;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MIN_POLL_SECS: u32 = 5;
const MAX_POLL_SECS: u32 = 86_400;
const IO_TIMEOUT: Duration = Duration::from_secs(10);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_SUSPENDED: u32 = 0x0000_0004;
const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 0x0000_0102;
const INFINITE: u32 = 0xFFFF_FFFF;
const STILL_ACTIVE: u32 = 259;
const MAX_BACKOFF_SECS: u64 = 60;
/// A single NDJSON reply must fit in this budget; oversized lines are rejected.
const MAX_REPLY_LINE_BYTES: usize = 512 * 1024;
const STDERR_READ_CHUNK_BYTES: usize = 4096;
/// Maximum raw bytes buffered for a single stderr line before discarding the remainder.
const MAX_STDERR_LINE_BYTES: usize = 8 * 1024;
/// Maximum UTF-8 byte length of the logged stderr message body after `from_utf8_lossy`,
/// bounding expansion when invalid UTF-8 bytes map to 3-byte replacement characters.
const MAX_STDERR_LOG_TEXT_BYTES: usize = MAX_STDERR_LINE_BYTES;
const STDERR_LOG_BURST: u8 = 8;
const STDERR_LOG_REFILL_INTERVAL: Duration = Duration::from_secs(1);
/// In-band secret requests have their own budget, independent of reply attempts.
const MAX_SECRET_REQUESTS: u32 = 8;
const MAX_REPLY_ATTEMPTS: u32 = 4;
const MAX_PENDING_REQUESTS: usize = 16;
const MAX_BLOCKS: usize = 64;
const MAX_SAMPLES: usize = 512;
const MAX_DETAILS: usize = 64;
/// The watchdog only sleeps on a channel and fires timeouts, so a 256 KiB stack beats the 1 MiB
/// Windows reserves for a default-stack thread.
const WATCHDOG_STACK_BYTES: usize = 256 * 1024;

// Win32 Job Object. `windows-sys` 0.61 does not expose these APIs, so declare
// the small kernel32 surface we need directly.
const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
const JOB_OBJECT_LIMIT_PROCESS_MEMORY: u32 = 0x0000_0100;
const JOB_OBJECT_LIMIT_JOB_MEMORY: u32 = 0x0000_0200;
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
/// Per-sidecar-process memory cap. Generous for poll-style widgets, fatal
/// only for runaway allocations.
const JOB_PROCESS_MEMORY_LIMIT_BYTES: usize = 512 * 1024 * 1024;
/// Whole-job memory cap across the sidecar and any children it spawns.
const JOB_MEMORY_LIMIT_BYTES: usize = 1024 * 1024 * 1024;
#[repr(C)]
#[derive(Default)]
struct JobBasicLimitInformation {
    per_process_user_time_limit: i64,
    per_job_user_time_limit: i64,
    limit_flags: u32,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}
#[repr(C)]
#[derive(Default)]
struct IoCounters {
    reads: u64,
    writes: u64,
    others: u64,
    read_bytes: u64,
    write_bytes: u64,
    other_bytes: u64,
}
#[repr(C)]
#[derive(Default)]
struct JobExtendedLimitInformation {
    basic_limit_information: JobBasicLimitInformation,
    io_info: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}
#[repr(C)]
struct SecurityAttributes {
    n_length: u32,
    lp_security_descriptor: *mut c_void,
    b_inherit_handle: i32,
}
#[repr(C)]
struct StartupInfoW {
    cb: u32,
    lp_reserved: *mut u16,
    lp_desktop: *mut u16,
    lp_title: *mut u16,
    dw_x: u32,
    dw_y: u32,
    dw_x_size: u32,
    dw_y_size: u32,
    dw_x_count_chars: u32,
    dw_y_count_chars: u32,
    dw_fill_attribute: u32,
    dw_flags: u32,
    w_show_window: u16,
    cb_reserved2: u16,
    lp_reserved2: *mut u8,
    h_std_input: HANDLE,
    h_std_output: HANDLE,
    h_std_error: HANDLE,
}
#[repr(C)]
struct StartupInfoExW {
    startup_info: StartupInfoW,
    lp_attribute_list: *mut c_void,
}
#[repr(C)]
struct ProcessInformation {
    h_process: HANDLE,
    h_thread: HANDLE,
    dw_process_id: u32,
    dw_thread_id: u32,
}
#[cfg(target_arch = "x86_64")]
const _: () = {
    assert!(size_of::<SecurityAttributes>() == 24);
    assert!(size_of::<StartupInfoW>() == 104);
    assert!(size_of::<StartupInfoExW>() == 112);
    assert!(size_of::<ProcessInformation>() == 24);
};
#[cfg(target_arch = "x86")]
const _: () = {
    assert!(size_of::<SecurityAttributes>() == 12);
    assert!(size_of::<StartupInfoW>() == 68);
    assert!(size_of::<StartupInfoExW>() == 72);
    assert!(size_of::<ProcessInformation>() == 16);
};
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> HANDLE;
    fn SetInformationJobObject(job: HANDLE, class: u32, info: *const c_void, info_len: u32) -> i32;
    fn AssignProcessToJobObject(job: HANDLE, process: HANDLE) -> i32;
    fn TerminateJobObject(job: HANDLE, exit_code: u32) -> i32;
    fn CreatePipe(
        read_pipe: *mut HANDLE,
        write_pipe: *mut HANDLE,
        security_attributes: *const SecurityAttributes,
        size: u32,
    ) -> i32;
    fn SetHandleInformation(handle: HANDLE, mask: u32, flags: u32) -> i32;
    fn InitializeProcThreadAttributeList(
        attribute_list: *mut c_void,
        attribute_count: u32,
        flags: u32,
        size: *mut usize,
    ) -> i32;
    fn UpdateProcThreadAttribute(
        attribute_list: *mut c_void,
        flags: u32,
        attribute: usize,
        value: *const c_void,
        size: usize,
        previous_value: *mut c_void,
        return_size: *mut usize,
    ) -> i32;
    fn DeleteProcThreadAttributeList(attribute_list: *mut c_void);
    fn CreateProcessW(
        application_name: *const u16,
        command_line: *mut u16,
        process_attributes: *const c_void,
        thread_attributes: *const c_void,
        inherit_handles: i32,
        creation_flags: u32,
        environment: *const c_void,
        current_directory: *const u16,
        startup_info: *const StartupInfoExW,
        process_information: *mut ProcessInformation,
    ) -> i32;
    fn ResumeThread(thread: HANDLE) -> u32;
    fn TerminateProcess(process: HANDLE, exit_code: u32) -> i32;
    fn WaitForSingleObject(handle: HANDLE, milliseconds: u32) -> u32;
    fn GetExitCodeProcess(process: HANDLE, exit_code: *mut u32) -> i32;
}

/// RAII wrapper for a raw Win32 handle owned locally during process setup.
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn into_raw(mut self) -> HANDLE {
        let handle = self.0;
        self.0 = std::ptr::null_mut();
        handle
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        close_job(self.0);
        self.0 = std::ptr::null_mut();
    }
}

/// Direct handle to a spawned sidecar process. Using `CreateProcessW` with
/// `CREATE_SUSPENDED` lets us assign the process to its Job Object before any
/// widget instruction executes.
struct SidecarChild {
    process: HANDLE,
}

// SAFETY: `SidecarChild` exclusively owns `process` and is serialized by `Sidecar::state`.
unsafe impl Send for SidecarChild {}

impl SidecarChild {
    fn try_wait(&mut self) -> Result<Option<u32>, ()> {
        if self.process.is_null() {
            return Ok(Some(0));
        }
        // SAFETY: `self.process` is a valid owned process handle.
        let wait = unsafe { WaitForSingleObject(self.process, 0) };
        if wait == WAIT_TIMEOUT {
            return Ok(None);
        }
        if wait != WAIT_OBJECT_0 {
            return Err(());
        }
        let mut code: u32 = 0;
        // SAFETY: `self.process` is signaled and owned.
        if unsafe { GetExitCodeProcess(self.process, &raw mut code) } == 0 {
            return Err(());
        }
        if code == STILL_ACTIVE {
            Ok(None)
        } else {
            Ok(Some(code))
        }
    }

    fn kill(&mut self) {
        if !self.process.is_null() {
            // SAFETY: `self.process` is an owned process handle with terminate rights.
            unsafe {
                let _ = TerminateProcess(self.process, 1);
            }
        }
    }

    fn wait(&mut self) {
        if !self.process.is_null() {
            // SAFETY: `self.process` is an owned process handle.
            unsafe {
                let _ = WaitForSingleObject(self.process, INFINITE);
            }
        }
    }
}

impl Drop for SidecarChild {
    fn drop(&mut self) {
        close_job(self.process);
        self.process = std::ptr::null_mut();
    }
}

/// Job handles are only touched while holding `SidecarState`'s mutex; the newtype exists so
/// the raw Win32 pointer can cross thread boundaries with the rest of that state.
#[derive(Clone, Copy)]
struct JobHandle(HANDLE);

// SAFETY: every use of the raw handle is serialized by `Sidecar::state` and the handle is
// closed exactly once (`terminate` uses `job.take()`).
unsafe impl Send for JobHandle {}

fn close_job(job: HANDLE) {
    if !job.is_null() {
        unsafe {
            let _ = CloseHandle(job);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CustomWidgetSpec {
    /// Full persisted id, e.g. `custom:usd-try`.
    pub id: String,
    /// Folder name and path-safe slug.
    pub slug: String,
    /// Default display name (also used as the i18n fallback key).
    pub name: String,
    /// Locale → localized name, taken from the manifest.
    pub names: HashMap<String, String>,
    pub category: &'static str,
    pub width: f32,
    pub poll_seconds: u32,
    pub exec: Vec<String>,
    /// Absolute folder of the manifest; also used when loading bundled assets.
    pub root: PathBuf,
    /// SHA-256 of the manifest text (hex). Trust is pinned to this hash.
    pub manifest_hash: String,
    /// Secret keys declared in `widget.json` (`"secrets": [...]`).
    /// Missing field defaults to empty (fail-closed: no DPAPI secrets granted).
    pub secrets: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CustomChip {
    pub label: String,
    pub value: String,
    pub ratio: Option<f32>,
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct CustomSnapshot {
    chip: Option<CustomChip>,
    flyout: Option<FlyoutSpec>,
    details: Vec<(String, String)>,
    error: Option<String>,
    at: Option<Instant>,
}

struct Pipes {
    stdin: std::fs::File,
    stdout: BufReader<std::fs::File>,
}

struct SidecarState {
    child: Option<SidecarChild>,
    job: Option<JobHandle>,
    /// Pipes are taken out while a request is in flight so the UI thread can
    /// never block on a mutex held across a blocking `read_line`.
    pipes: Option<Pipes>,
}

struct Sidecar {
    state: Mutex<SidecarState>,
    snapshot: RwLock<CustomSnapshot>,
    seq: AtomicU64,
    /// Incremented whenever a request is invalidated (timeout, manifest change, removal).
    /// Replies from an older generation are discarded instead of overwriting a newer snapshot.
    generation: AtomicU64,
    failures: AtomicU32,
    /// The `seq` of the active request, or 0 when idle. The watchdog compares this token so a
    /// newly started request cannot be killed by a watchdog belonging to the previous one.
    active_token: AtomicU64,
    /// Unix millis of the last completed attempt (for backoff).
    attempt_ms: AtomicU64,
    /// Poll/click requests waiting for the sidecar's single request worker.
    pending: Mutex<VecDeque<(String, CustomWidgetSpec, RequestKind)>>,
    /// Whether the sidecar's request worker is running. One long-lived worker drains
    /// `pending`, so a 5 s poll no longer spawns a fresh OS thread every time.
    worker_running: AtomicBool,
}

impl Sidecar {
    fn new() -> Self {
        Self {
            state: Mutex::new(SidecarState {
                child: None,
                job: None,
                pipes: None,
            }),
            snapshot: RwLock::new(CustomSnapshot::default()),
            seq: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            failures: AtomicU32::new(0),
            active_token: AtomicU64::new(0),
            attempt_ms: AtomicU64::new(0),
            pending: Mutex::new(VecDeque::new()),
            worker_running: AtomicBool::new(false),
        }
    }

    /// Kills the current child and discards every reply that belongs to it.
    fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.active_token.store(0, Ordering::Release);
        if let Ok(mut state) = self.state.lock() {
            terminate(&mut state);
        }
        if let Ok(mut snapshot) = self.snapshot.write() {
            *snapshot = CustomSnapshot::default();
        }
        if let Ok(mut pending) = self.pending.lock() {
            pending.clear();
        }
        self.failures.store(0, Ordering::Relaxed);
        self.attempt_ms.store(0, Ordering::Relaxed);
    }
}

/// Kind of a queued sidecar request. Poll replies update the shared snapshot; click replies
/// only trigger their action and never touch poll state.
#[derive(Clone, Copy)]
enum RequestKind {
    Poll,
    Click(u32),
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            terminate(&mut state);
        }
    }
}

#[derive(Default)]
struct CustomRegistry {
    descriptors: Arc<Vec<WidgetDescriptorHandle>>,
    specs: HashMap<String, CustomWidgetSpec>,
    /// True once the widget folder has been scanned; an empty folder is not scanned again
    /// until an explicit `reload()` (the 1 Hz runtime tick used to re-scan forever).
    loaded: bool,
}

static REGISTRY: LazyLock<RwLock<CustomRegistry>> =
    LazyLock::new(|| RwLock::new(CustomRegistry::default()));
static SIDECARS: LazyLock<Mutex<HashMap<String, Arc<Sidecar>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Acquires a mutex, recovering the guard when the lock is poisoned.
///
/// These locks are long-lived process-wide state. With `expect`, one panic in any thread while
/// holding one poisoned it forever, so every later acquisition panicked too and the whole
/// custom-widget subsystem (chips, flyouts, sidecar replies) stayed dead for the session.
fn lock_recover<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// [`lock_recover`] for the write half of an [`RwLock`].
fn write_recover<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Root folder for user-created widgets.
pub fn root_dir() -> PathBuf {
    paths::shared_app_data_dir().join("Widgets")
}

/// Process-wide trust decision for user-writable widget content. Set once at
/// startup; see [`set_user_content_trusted`].
static USER_CONTENT_TRUSTED: OnceLock<bool> = OnceLock::new();

/// Records whether user-writable custom-widget content is trusted.
///
/// The first call wins; later calls are no-ops so no widget path can widen
/// trust after startup. Production callers pass `true` only for a confirmed
/// [`ProcessElevation::NotElevated`] token.
pub fn set_user_content_trusted(trusted: bool) {
    let _ = USER_CONTENT_TRUSTED.set(trusted);
}

/// True when user-writable custom-widget content may be used.
///
/// This is the UI-facing half of [`user_widgets_untrusted`]: Settings uses it
/// to hide the Approve action and show an unavailable status instead of
/// offering an approval that cannot take effect.
pub fn user_content_trusted() -> bool {
    !user_widgets_untrusted()
}

/// True when the elevated instance must refuse all user-writable custom-widget
/// input (manifests, sidecar executables and `CustomWidgetConsent`).
///
/// Elevation is a security boundary: `%LOCALAPPDATA%` is writable by the same
/// user's medium-integrity processes, so trusting it would let those processes
/// run code with the administrator token. When no caller configured trust,
/// unit tests default to trusted (to exercise the sidecar machinery) and a
/// production process defaults to untrusted unless the token is confirmed
/// non-elevated. `Unknown` is never trusted. The refusal is logged once per
/// process to keep the 1 Hz widget tick quiet.
fn user_widgets_untrusted() -> bool {
    let trusted = *USER_CONTENT_TRUSTED.get_or_init(|| {
        cfg!(test)
            || opentaskbar_platform::win32_helpers::process_elevation()
                == opentaskbar_platform::win32_helpers::ProcessElevation::NotElevated
    });
    if trusted {
        return false;
    }
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if !LOGGED.swap(true, Ordering::Relaxed) {
        opentaskbar_core::log::warn(
            "Custom widgets are refused while OpenTaskbar runs elevated: user-writable \
             manifests, sidecar executables and saved consent are not trusted with the \
             administrator token.",
        );
    }
    true
}

/// Absolute folder of a widget, exposed for the Settings "open/edit/remove" actions.
pub fn widget_dir(id: &str) -> Option<PathBuf> {
    spec(id).map(|s| s.root)
}

/// Content hash of a loaded custom widget's `widget.json`, used by Settings to discard
/// stale action errors if a widget is removed externally or recreated with the same ID.
pub fn manifest_hash(id: &str) -> Option<String> {
    spec(id).map(|s| s.manifest_hash)
}

/// Keys of the manifest's `name` object in JSON source order. `serde_json::Map` is ordered,
/// so `values().next()` would silently pick an arbitrary locale instead of the documented
/// "first entry" fallback.
fn name_key_order(text: &str) -> Vec<String> {
    let Some(start) = text.find("\"name\"") else {
        return Vec::new();
    };
    let rest = &text[start + "\"name\"".len()..];
    let Some(open) = rest.find('{') else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut expect_key = false;
    let mut current = String::new();
    for ch in rest[open..].chars() {
        if in_string {
            if ch == '"' {
                in_string = false;
                if expect_key && depth == 1 {
                    keys.push(std::mem::take(&mut current));
                    expect_key = false;
                }
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                current.clear();
            }
            '{' => {
                depth += 1;
                if depth == 1 {
                    expect_key = true;
                }
            }
            '}' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            ',' if depth == 1 => expect_key = true,
            ':' => expect_key = false,
            _ => {}
        }
    }
    keys
}

fn parse_names(value: &Value, text: &str) -> Option<(String, HashMap<String, String>)> {
    match value.get("name")? {
        Value::String(text) => {
            let name = text.trim().to_owned();
            (!name.is_empty() && name.len() <= 128).then(|| (name, HashMap::new()))
        }
        Value::Object(map) => {
            let mut names = HashMap::new();
            for (culture, translated) in map {
                if let Some(text) = translated.as_str() {
                    let text = text.trim();
                    if !text.is_empty() && text.len() <= 128 {
                        names.insert(culture.clone(), text.to_owned());
                    }
                }
            }
            let order = name_key_order(text);
            let default = names
                .get("en-US")
                .or_else(|| names.get("en"))
                .or_else(|| order.iter().find_map(|key| names.get(key)))
                .cloned()?;
            Some((default, names))
        }
        _ => None,
    }
}

/// Upper bound for entry-file hashing. Files exceeding this limit are rejected
/// fail-closed instead of hashing only a prefix.
const MAX_ENTRY_HASH_BYTES: u64 = 512 * 1024 * 1024;

/// Streams the entire file through SHA-256 while keeping a read-only share handle
/// open so callers can reduce the TOCTOU window until process creation finishes.
fn hash_entry_file_with_limit(
    path: &Path,
    max_bytes: u64,
) -> Result<(String, std::fs::File), String> {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("failed to stat {}: {e}", path.display()))?;
    if meta.len() > max_bytes {
        return Err(format!(
            "entry file {} exceeds {} byte limit",
            path.display(),
            max_bytes
        ));
    }
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        if read == 0 {
            break;
        }
        total = total
            .checked_add(read as u64)
            .ok_or_else(|| format!("entry file {} size overflow", path.display()))?;
        if total > max_bytes {
            return Err(format!(
                "entry file {} grew past {} byte limit",
                path.display(),
                max_bytes
            ));
        }
        hasher.update(&buffer[..read]);
    }
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        let _ = write!(out, "{byte:02x}");
    }
    Ok((out, file))
}

/// Canonical path of `candidate` when it is a regular file inside the
/// canonical widget `root`; `None` otherwise (escapes, missing, directory).
fn in_root_file(root: &Path, candidate: &Path) -> Option<PathBuf> {
    let root = std::fs::canonicalize(root).ok()?;
    let canonical = std::fs::canonicalize(candidate).ok()?;
    (canonical.starts_with(&root) && canonical.is_file()).then_some(canonical)
}

/// Trust suffix appended to the manifest hash: `:<rel>=<sha256>,...` for
/// every in-folder file the sidecar launch depends on — the resolved entry
/// program and any script/file arguments that live inside the widget folder.
/// Fails closed if any in-folder entry file cannot be fully hashed.
fn entry_trust_suffix(
    root: &Path,
    exec: &[String],
) -> Result<(String, Vec<std::fs::File>), String> {
    let root_canonical = std::fs::canonicalize(root)
        .map_err(|e| format!("failed to canonicalize widget root {}: {e}", root.display()))?;
    let mut parts: Vec<String> = Vec::new();
    let mut guards: Vec<std::fs::File> = Vec::new();
    let mut consider = |candidate: PathBuf| -> Result<(), String> {
        let Some(canonical) = in_root_file(&root_canonical, &candidate) else {
            return Ok(());
        };
        let Ok(relative) = canonical.strip_prefix(&root_canonical) else {
            return Ok(());
        };
        let label = relative.to_string_lossy().replace('\\', "/");
        if parts
            .iter()
            .any(|part| part.starts_with(&format!("{label}=")))
        {
            return Ok(());
        }
        let (digest, file_guard) = hash_entry_file_with_limit(&canonical, MAX_ENTRY_HASH_BYTES)?;
        parts.push(format!("{label}={digest}"));
        guards.push(file_guard);
        Ok(())
    };
    if let Some((program, rest)) = exec.split_first() {
        let program_path = Path::new(program);
        let candidate = if program_path.is_absolute() {
            program_path.to_path_buf()
        } else {
            root.join(program_path)
        };
        consider(candidate)?;
        for arg in rest {
            if let Some((_, rhs)) = arg.split_once('=') {
                let rhs = rhs.trim_matches(|c| c == '"' || c == '\'');
                if !rhs.is_empty() {
                    let arg_path = Path::new(rhs);
                    let candidate = if arg_path.is_absolute() {
                        arg_path.to_path_buf()
                    } else {
                        root.join(arg_path)
                    };
                    consider(candidate)?;
                }
                continue;
            }
            if arg.starts_with('-') {
                continue;
            }
            let arg_path = Path::new(arg);
            let candidate = if arg_path.is_absolute() {
                arg_path.to_path_buf()
            } else {
                root.join(arg_path)
            };
            consider(candidate)?;
        }
    }
    let suffix = if parts.is_empty() {
        String::new()
    } else {
        format!(":{}", parts.join(","))
    };
    Ok((suffix, guards))
}

/// Re-verifies the entry-file suffix embedded in a production trust hash
/// (64 hex chars + optional suffix) immediately before spawning and keeps
/// read-only share handles open until process creation returns.
fn verify_entry_files(spec: &CustomWidgetSpec) -> Result<Vec<std::fs::File>, String> {
    let hash = &spec.manifest_hash;
    let is_production_hash =
        hash.len() >= 64 && hash.as_bytes()[..64].iter().all(u8::is_ascii_hexdigit);
    if !is_production_hash {
        return Ok(Vec::new());
    }
    let expected_suffix = &hash[64..];
    let (actual_suffix, guards) = entry_trust_suffix(&spec.root, &spec.exec)?;
    if actual_suffix != expected_suffix {
        return Err(
            "Custom widget entry files changed since approval; approve the widget again."
                .to_owned(),
        );
    }
    Ok(guards)
}

fn parse_manifest(
    value: &Value,
    text: &str,
    slug: &str,
    root: &Path,
    hash: &str,
) -> Option<CustomWidgetSpec> {
    let object = value.as_object()?;
    let (name, names) = parse_names(value, text)?;
    let category = object
        .get("category")
        .and_then(Value::as_str)
        .unwrap_or("Productivity");
    let category = WIDGET_CATEGORIES
        .iter()
        .copied()
        .find(|known| known.eq_ignore_ascii_case(category))
        .unwrap_or("Productivity");
    let width = object
        .get("width")
        .and_then(Value::as_f64)
        .unwrap_or(120.0)
        .clamp(48.0, 512.0) as f32;
    let poll_seconds = object
        .get("pollSeconds")
        .and_then(Value::as_u64)
        .unwrap_or(60)
        .clamp(MIN_POLL_SECS as u64, MAX_POLL_SECS as u64) as u32;
    let exec: Vec<String> = match object.get("exec")? {
        Value::String(text) => text.split_whitespace().map(str::to_owned).collect(),
        Value::Array(items) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => return None,
    };
    if exec.is_empty()
        || exec
            .iter()
            .any(|part| part.is_empty() || part.len() > 512 || part.contains('\0'))
    {
        return None;
    }
    // Bind the user's one-time approval to the entry files as well as the
    // manifest: replacing the launched program or a script argument inside
    // the widget folder after approval changes the trust hash, so the widget
    // must be approved again (and a changed file is refused at spawn time).
    // Bare PATH program names (interpreters such as `python`) have no
    // in-folder file to bind and keep the plain manifest hash.
    // Optional manifest secret allowlist (fail-closed: omitted means no secrets).
    const MAX_DECLARED_SECRETS: usize = 16;
    let secrets: Vec<String> = match object.get("secrets") {
        None => Vec::new(),
        Some(Value::Array(items)) if items.len() <= MAX_DECLARED_SECRETS => {
            let mut parsed = Vec::with_capacity(items.len());
            for item in items {
                let raw = item.as_str()?.trim();
                let bare = raw.strip_prefix(&format!("widget:{slug}:")).unwrap_or(raw);
                if bare.is_empty() || bare.len() > 128 || bare.contains([':', '\\', '/', '\0']) {
                    return None;
                }
                let scoped = format!("widget:{slug}:{bare}");
                if !parsed.contains(&scoped) {
                    parsed.push(scoped);
                }
            }
            parsed
        }
        Some(_) => return None,
    };
    let (trust_suffix, _entry_guards) = entry_trust_suffix(root, &exec).ok()?;
    let hash = format!("{hash}{trust_suffix}");
    Some(CustomWidgetSpec {
        id: format!("{ID_PREFIX}{slug}"),
        slug: slug.to_owned(),
        name,
        names,
        category,
        width,
        poll_seconds,
        exec,
        root: root.to_path_buf(),
        manifest_hash: hash,
        secrets,
    })
}

fn descriptor_for(spec: &CustomWidgetSpec) -> WidgetDescriptor {
    WidgetDescriptor {
        id: Cow::Owned(spec.id.clone()),
        name: Cow::Owned(spec.name.clone()),
        name_key: Cow::Owned(spec.name.clone()),
        category: Cow::Borrowed(spec.category),
        width_dips: spec.width,
        catalog: true,
        dock_descriptor: true,
        has_flyout: true,
        has_settings: false,
        live_preview: true,
        shrink_priority: ShrinkPriority::Normal,
        hardware: HardwareNeed::None,
    }
}

/// Manifest hash the user approved for this widget, if any.
pub fn approved_hash(settings: &DockSettings, id: &str) -> Option<String> {
    // Saved consent lives in user-writable settings.json; it is meaningless
    // while the process holding the administrator token is elevated.
    if user_widgets_untrusted() {
        return None;
    }
    setting_value(settings, "CustomWidgetConsent")?
        .as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(id))
        .and_then(|(_, v)| v.as_str())
        .map(str::to_owned)
}

/// Whether the currently loaded manifest is still the one the user approved.
pub fn is_approved(id: &str, settings: &DockSettings) -> bool {
    registry_read()
        .and_then(|registry| {
            registry
                .specs
                .get(id)
                .map(|spec| spec.manifest_hash.clone())
        })
        .is_some_and(|hash| approved_hash(settings, id).is_some_and(|approved| approved == hash))
}

/// Records approval for the widget's current manifest hash.
pub fn approve(settings: &mut DockSettings, id: &str) -> bool {
    if user_widgets_untrusted() {
        return false;
    }
    let Some(spec) = spec(id) else {
        return false;
    };
    let mut consent = setting_value(settings, "CustomWidgetConsent")
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    consent.insert(id.to_owned(), Value::String(spec.manifest_hash.clone()));
    super::catalog_ops::set_setting(settings, "CustomWidgetConsent", Value::Object(consent));
    true
}

/// Scans the widget folder and replaces the in-memory registry. Unchanged
/// manifests reuse their existing owned descriptors, so repeated reloads keep
/// stable handles without leaking old generations.
/// Descriptor fields that affect rendering; the manifest hash is deliberately not among them.
fn descriptor_matches(spec: &CustomWidgetSpec, descriptor: &WidgetDescriptor) -> bool {
    descriptor.id == spec.id
        && descriptor.name == spec.name
        && descriptor.category == spec.category
        && (descriptor.width_dips - spec.width).abs() < f32::EPSILON
}

/// Reads a manifest file as UTF-8 while enforcing `max_bytes` during the read itself.
///
/// Uses `Read::take(max_bytes + 1)` rather than relying on file metadata so oversized or
/// concurrently growing files never cause unbounded allocation.
fn read_bounded_utf8_file(path: &Path, max_bytes: u64) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    read_bounded_utf8(file, max_bytes)
}

fn read_bounded_utf8<R: Read>(reader: R, max_bytes: u64) -> Option<String> {
    let limit = max_bytes.saturating_add(1);
    let mut bytes = Vec::new();
    reader.take(limit).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > max_bytes {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn is_plain_directory(entry: &std::fs::DirEntry) -> bool {
    let Ok(ft) = entry.file_type() else {
        return false;
    };
    if !ft.is_dir() || ft.is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            return false;
        };
        // `FileType::is_symlink()` returns false for NTFS directory junctions.
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    true
}

pub fn reload() -> usize {
    if user_widgets_untrusted() {
        // Do not even enumerate the user-writable folder: names and manifests
        // are attacker-controlled input. Drop loaded specs and kill sidecars.
        *write_recover(&*REGISTRY) = CustomRegistry {
            descriptors: Arc::new(Vec::new()),
            specs: HashMap::new(),
            loaded: true,
        };
        if let Ok(mut sidecars) = SIDECARS.lock() {
            for sidecar in sidecars.values() {
                sidecar.invalidate();
            }
            sidecars.clear();
        }
        return 0;
    }
    let mut specs = HashMap::new();
    let mut descriptors = Vec::new();
    let old = REGISTRY.read().map(|r| r.specs.clone()).unwrap_or_default();
    let old_descriptors = REGISTRY
        .read()
        .map(|r| Arc::clone(&r.descriptors))
        .unwrap_or_default();
    if let Ok(entries) = std::fs::read_dir(root_dir()) {
        for entry in entries.flatten() {
            if specs.len() >= MAX_WIDGETS {
                break;
            }
            let Some(slug) = safe_id(&entry.file_name().to_string_lossy()).map(str::to_owned)
            else {
                continue;
            };
            // Do not follow symlinks or junctions into folders outside the widget root.
            if !is_plain_directory(&entry) {
                continue;
            }
            let dir = entry.path();
            let path = dir.join(MANIFEST_FILE);
            let Some(text) = read_bounded_utf8_file(&path, MAX_MANIFEST_BYTES) else {
                continue;
            };
            let hash = hex_hash(text.as_bytes());
            let Ok(value) = parse_json_lenient(&text) else {
                continue;
            };
            let Some(parsed) = parse_manifest(&value, &text, &slug, &dir, &hash) else {
                continue;
            };
            let id = parsed.id.clone();
            // Reuse the owned descriptor for unchanged metadata; keep the *newly resolved*
            // root so a moved widget folder no longer points at the old directory.
            descriptors.push(
                old_descriptors
                    .iter()
                    .find(|d| descriptor_matches(&parsed, d))
                    .cloned()
                    .unwrap_or_else(|| WidgetDescriptorHandle::owned(descriptor_for(&parsed))),
            );
            specs.insert(id, parsed);
        }
    }
    let count = specs.len();
    // A changed hash means the user must approve new code. Kill the old child now so approval
    // cannot silently keep running the previous exec (and clear its snapshot/backoff state).
    let restarted: Vec<String> = specs
        .iter()
        .filter(|(_, spec)| hash_changed(&old, spec))
        .map(|(id, _)| id.clone())
        .collect();
    *write_recover(&*REGISTRY) = CustomRegistry {
        descriptors: Arc::new(descriptors),
        specs,
        loaded: true,
    };
    super::widget_icons::invalidate();
    if let Ok(mut sidecars) = SIDECARS.lock() {
        sidecars.retain(|id, _| REGISTRY.read().is_ok_and(|r| r.specs.contains_key(id)));
        for id in restarted {
            if let Some(sidecar) = sidecars.get(&id) {
                sidecar.invalidate();
            }
        }
    }
    count
}

/// Stops every sidecar whose widget is no longer enabled, installed or approved.
///
/// `poll_widget` is gated on the widget toggle, so without this a disabled custom widget kept
/// its child process, pipes and snapshot resident until the app restarted. Dropping the sidecar
/// also kills the child (see `Drop for Sidecar`), releasing its RSS.
pub fn release_disabled(settings: &DockSettings) {
    // Common case: no custom widget ever ran, so there is nothing to inspect.
    let has_sidecars = !lock_recover(&*SIDECARS).is_empty();
    if !has_sidecars {
        return;
    }
    // Snapshot the installed specs first: `reload()` holds the registry write lock while it
    // locks the sidecar map, so the sidecar lock must never be taken before the registry read.
    let installed: Vec<String> = REGISTRY
        .read()
        .map(|registry| registry.specs.keys().cloned().collect())
        .unwrap_or_default();
    let mut sidecars = lock_recover(&*SIDECARS);
    sidecars.retain(|id, sidecar| {
        let keep = installed.iter().any(|known| known == id)
            && is_approved(id, settings)
            && settings.is_widget_enabled(id);
        if !keep {
            // Kills the child, clears the snapshot and invalidates queued replies.
            sidecar.invalidate();
        }
        keep
    });
}

fn hex_hash(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest.iter() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// True when a manifest change requires killing and restarting this widget's sidecar.
fn hash_changed(old: &HashMap<String, CustomWidgetSpec>, new: &CustomWidgetSpec) -> bool {
    old.get(&new.id)
        .is_some_and(|prev| prev.manifest_hash != new.manifest_hash)
}

fn ensure_loaded() {
    let needs_scan = REGISTRY.read().is_ok_and(|r| !r.loaded);
    if needs_scan
        && let Ok(guard) = REGISTRY.write()
        && !guard.loaded
    {
        drop(guard);
        reload();
    }
}

/// One read snapshot of the registry, scanning the widget folder first when it
/// has never been loaded.
///
/// Callers derive every field they need from this single guard instead of
/// taking the `RwLock` again per accessor; nothing is cached across calls, so a
/// reload is observed by the next snapshot.
fn registry_read() -> Option<std::sync::RwLockReadGuard<'static, CustomRegistry>> {
    let guard = REGISTRY.read().ok()?;
    if guard.loaded {
        return Some(guard);
    }
    drop(guard);
    ensure_loaded();
    REGISTRY.read().ok()
}

/// Arc snapshot of descriptors, for callers that keep the list alive.
pub fn descriptors_arc() -> Arc<Vec<WidgetDescriptorHandle>> {
    registry_read()
        .map(|registry| Arc::clone(&registry.descriptors))
        .unwrap_or_default()
}

/// Iterator over one owner-carrying descriptor generation.
///
/// The `Arc<Vec<…>>` keeps the generation alive for the iterator lifetime. Each
/// yielded dynamic descriptor clones only its matched `Arc`; the vector itself
/// is never copied just to scan or build a catalog snapshot.
pub(crate) fn descriptor_iter() -> impl Iterator<Item = WidgetDescriptorHandle> {
    struct SnapshotIter {
        snapshot: Arc<Vec<WidgetDescriptorHandle>>,
        index: usize,
    }

    impl Iterator for SnapshotIter {
        type Item = WidgetDescriptorHandle;

        fn next(&mut self) -> Option<Self::Item> {
            let descriptor = self.snapshot.get(self.index).cloned();
            self.index = self.index.saturating_add(1);
            descriptor
        }
    }

    SnapshotIter {
        snapshot: descriptors_arc(),
        index: 0,
    }
}

/// Descriptor list for callers that explicitly need an owned `Vec`.
pub fn descriptors() -> Vec<WidgetDescriptorHandle> {
    descriptor_iter().collect()
}

pub fn spec(id: &str) -> Option<CustomWidgetSpec> {
    registry_read().and_then(|registry| registry.specs.get(id).cloned())
}

pub fn is_custom(id: &str) -> bool {
    // `get(..n)` returns None instead of panicking when byte n splits a UTF-8 character.
    id.len() > ID_PREFIX.len()
        && id
            .get(..ID_PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(ID_PREFIX))
}

/// Localized display name: per-locale manifest names win, then English, then id.
pub fn display_name(id: &str) -> String {
    spec(id).map_or_else(
        || id.to_owned(),
        |s| {
            let language = loc::language();
            s.names
                .get(language)
                .cloned()
                .or_else(|| {
                    language
                        .split('-')
                        .next()
                        .and_then(|short| s.names.get(short))
                        .cloned()
                })
                .unwrap_or_else(|| {
                    if s.name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-')
                    {
                        loc::t(&s.name).to_owned()
                    } else {
                        s.name.clone()
                    }
                })
        },
    )
}

fn sidecar(id: &str) -> Arc<Sidecar> {
    lock_recover(&*SIDECARS)
        .entry(id.to_owned())
        .or_insert_with(|| Arc::new(Sidecar::new()))
        .clone()
}

fn terminate(state: &mut SidecarState) {
    if let Some(job) = state.job.take() {
        unsafe {
            TerminateJobObject(job.0, 1);
            close_job(job.0);
        }
    }
    if let Some(child) = state.child.as_mut() {
        child.kill();
        child.wait();
    }
    state.child = None;
    state.pipes = None;
}

/// Creates a Win32 Job Object for process-lifetime (`KILL_ON_JOB_CLOSE`) and
/// memory containment. This is not a full security sandbox.
fn create_job_object() -> Option<JobHandle> {
    // SAFETY: configuring a newly created unnamed job object with valid struct size.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let info = JobExtendedLimitInformation {
            basic_limit_information: JobBasicLimitInformation {
                limit_flags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                    | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                    | JOB_OBJECT_LIMIT_JOB_MEMORY,
                ..Default::default()
            },
            process_memory_limit: JOB_PROCESS_MEMORY_LIMIT_BYTES,
            job_memory_limit: JOB_MEMORY_LIMIT_BYTES,
            ..Default::default()
        };
        let size = size_of::<JobExtendedLimitInformation>() as u32;
        if SetInformationJobObject(
            job,
            JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
            &raw const info as *const c_void,
            size,
        ) == 0
        {
            close_job(job);
            return None;
        }
        Some(JobHandle(job))
    }
}

fn quote_windows_arg(arg: &str, out: &mut String) {
    let needs_quotes = arg.is_empty() || arg.bytes().any(|b| matches!(b, b' ' | b'\t' | b'"'));
    if !needs_quotes {
        out.push_str(arg);
        return;
    }
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..=(backslashes * 2) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
}

fn build_windows_command_line(program: &Path, args: &[String]) -> Result<Vec<u16>, String> {
    let program_str = program.to_string_lossy();
    if program_str.contains('\0') || args.iter().any(|arg| arg.contains('\0')) {
        return Err("custom widget command contains interior NUL byte".to_owned());
    }
    let mut cmdline = String::new();
    quote_windows_arg(&program_str, &mut cmdline);
    for arg in args {
        cmdline.push(' ');
        quote_windows_arg(arg, &mut cmdline);
    }
    Ok(cmdline.encode_utf16().chain(std::iter::once(0)).collect())
}

/// RAII wrapper for a single-attribute `PROC_THREAD_ATTRIBUTE_LIST` restricting
/// child handle inheritance to the sidecar's own stdio pipes.
struct ProcThreadHandleList {
    buffer: Vec<usize>,
    initialized: bool,
}

impl ProcThreadHandleList {
    fn new(handles: &[HANDLE]) -> Result<Self, String> {
        let mut bytes: usize = 0;
        // SAFETY: querying the required attribute list byte size with a null buffer.
        unsafe {
            let _ = InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &raw mut bytes);
        }
        if bytes == 0 {
            return Err("failed to size process attribute list".to_owned());
        }
        let words = bytes.div_ceil(size_of::<usize>());
        let mut buffer = vec![0usize; words];
        // SAFETY: `buffer` is pointer-aligned and holds at least `bytes` bytes.
        if unsafe {
            InitializeProcThreadAttributeList(buffer.as_mut_ptr().cast(), 1, 0, &raw mut bytes)
        } == 0
        {
            return Err("failed to initialize process attribute list".to_owned());
        }
        let list = Self {
            buffer,
            initialized: true,
        };
        // SAFETY: `handles` outlives the `CreateProcessW` call in the caller.
        if unsafe {
            UpdateProcThreadAttribute(
                list.buffer.as_ptr().cast_mut().cast(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                handles.as_ptr().cast(),
                size_of_val(handles),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err("failed to set process handle inherit list".to_owned());
        }
        Ok(list)
    }

    fn as_mut_ptr(&mut self) -> *mut c_void {
        self.buffer.as_mut_ptr().cast()
    }
}

impl Drop for ProcThreadHandleList {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: initialized by `InitializeProcThreadAttributeList` once.
            unsafe { DeleteProcThreadAttributeList(self.buffer.as_mut_ptr().cast()) };
            self.initialized = false;
        }
    }
}

fn create_pipe_pair(parent_is_write: bool) -> Result<(OwnedHandle, OwnedHandle), String> {
    let sa = SecurityAttributes {
        n_length: size_of::<SecurityAttributes>() as u32,
        lp_security_descriptor: std::ptr::null_mut(),
        b_inherit_handle: 1,
    };
    let mut read_h: HANDLE = std::ptr::null_mut();
    let mut write_h: HANDLE = std::ptr::null_mut();
    // SAFETY: creating an anonymous pipe pair with valid out pointers and attributes.
    if unsafe { CreatePipe(&raw mut read_h, &raw mut write_h, &raw const sa, 0) } == 0 {
        return Err("failed to create sidecar pipe".to_owned());
    }
    let read = OwnedHandle(read_h);
    let write = OwnedHandle(write_h);
    let parent_raw = if parent_is_write { write.0 } else { read.0 };
    // SAFETY: clearing inheritability on the parent-owned pipe end only.
    if unsafe { SetHandleInformation(parent_raw, HANDLE_FLAG_INHERIT, 0) } == 0 {
        return Err("failed to restrict pipe handle inheritance".to_owned());
    }
    Ok((read, write))
}

struct SpawnedSidecar {
    child: SidecarChild,
    job: JobHandle,
    stdin: std::fs::File,
    stdout: std::fs::File,
    stderr: std::fs::File,
}

fn spawn_suspended_in_job(
    program: &Path,
    args: &[String],
    current_dir: &Path,
) -> Result<SpawnedSidecar, String> {
    let job = create_job_object()
        .ok_or_else(|| "Custom widget job object could not be created.".to_owned())?;
    let (stdin_r, stdin_w) = create_pipe_pair(true).inspect_err(|_| close_job(job.0))?;
    let (stdout_r, stdout_w) = create_pipe_pair(false).inspect_err(|_| close_job(job.0))?;
    let (stderr_r, stderr_w) = create_pipe_pair(false).inspect_err(|_| close_job(job.0))?;

    let mut cmdline =
        build_windows_command_line(program, args).inspect_err(|_| close_job(job.0))?;
    let cwd_str = current_dir.to_string_lossy();
    if cwd_str.contains('\0') {
        close_job(job.0);
        return Err("custom widget working directory contains interior NUL byte".to_owned());
    }
    let cwd: Vec<u16> = cwd_str.encode_utf16().chain(std::iter::once(0)).collect();
    // Restrict inherited handles to exactly this sidecar's three child stdio pipes
    // so concurrent spawns never leak sibling stdin pipes (which carry secrets).
    let inherit_handles = [stdin_r.0, stdout_w.0, stderr_w.0];
    let mut attr_list =
        ProcThreadHandleList::new(&inherit_handles).inspect_err(|_| close_job(job.0))?;
    let startup = StartupInfoExW {
        startup_info: StartupInfoW {
            cb: size_of::<StartupInfoExW>() as u32,
            lp_reserved: std::ptr::null_mut(),
            lp_desktop: std::ptr::null_mut(),
            lp_title: std::ptr::null_mut(),
            dw_x: 0,
            dw_y: 0,
            dw_x_size: 0,
            dw_y_size: 0,
            dw_x_count_chars: 0,
            dw_y_count_chars: 0,
            dw_fill_attribute: 0,
            dw_flags: STARTF_USESTDHANDLES,
            w_show_window: 0,
            cb_reserved2: 0,
            lp_reserved2: std::ptr::null_mut(),
            h_std_input: stdin_r.0,
            h_std_output: stdout_w.0,
            h_std_error: stderr_w.0,
        },
        lp_attribute_list: attr_list.as_mut_ptr(),
    };
    let mut pi = ProcessInformation {
        h_process: std::ptr::null_mut(),
        h_thread: std::ptr::null_mut(),
        dw_process_id: 0,
        dw_thread_id: 0,
    };
    // SAFETY: valid NUL-terminated UTF-16 buffers, explicit handle-list attribute
    // restricting inheritance to `[stdin_r, stdout_w, stderr_w]`, and
    // `CREATE_SUSPENDED` ensures no widget code runs before job assignment.
    let created = unsafe {
        CreateProcessW(
            std::ptr::null(),
            cmdline.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            CREATE_NO_WINDOW | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT,
            std::ptr::null(),
            cwd.as_ptr(),
            &raw const startup,
            &raw mut pi,
        )
    };
    drop(attr_list);
    // Close child-side pipe ends in the parent immediately so EOF propagates properly.
    drop(stdin_r);
    drop(stdout_w);
    drop(stderr_w);
    if created == 0 {
        close_job(job.0);
        return Err("failed to spawn custom widget process".to_owned());
    }
    let child = SidecarChild {
        process: pi.h_process,
    };
    let main_thread = OwnedHandle(pi.h_thread);
    // SAFETY: `child.process` is still suspended; no widget instruction has executed.
    let assigned = unsafe { AssignProcessToJobObject(job.0, child.process) } != 0;
    if !assigned {
        // SAFETY: kill and wait before releasing handles so the process can never run.
        unsafe {
            let _ = TerminateProcess(child.process, 1);
            let _ = WaitForSingleObject(child.process, 5000);
        }
        drop(main_thread);
        drop(child);
        close_job(job.0);
        return Err("Custom widget process could not be assigned to job object.".to_owned());
    }
    // SAFETY: `child.process` is now bound to `job` with kill-on-close and memory limits.
    let resumed = unsafe { ResumeThread(main_thread.0) };
    if resumed == u32::MAX {
        unsafe {
            let _ = TerminateJobObject(job.0, 1);
            let _ = WaitForSingleObject(child.process, 5000);
        }
        drop(main_thread);
        drop(child);
        close_job(job.0);
        return Err("failed to resume custom widget process".to_owned());
    }
    drop(main_thread);
    // SAFETY: `stdin_w`, `stdout_r`, and `stderr_r` are exclusively owned valid pipe handles.
    let stdin = unsafe { std::fs::File::from_raw_handle(stdin_w.into_raw()) };
    let stdout = unsafe { std::fs::File::from_raw_handle(stdout_r.into_raw()) };
    let stderr = unsafe { std::fs::File::from_raw_handle(stderr_r.into_raw()) };
    Ok(SpawnedSidecar {
        child,
        job,
        stdin,
        stdout,
        stderr,
    })
}

fn spawn_stderr_reader(id: &str, stderr: std::fs::File) -> std::io::Result<()> {
    let widget_id = id.to_owned();
    std::thread::Builder::new()
        .name(format!("otb-widget-stderr-{id}"))
        .spawn(move || {
            if let Err(error) = consume_stderr(stderr, &widget_id, |message| {
                opentaskbar_core::log::error(message);
            }) {
                opentaskbar_core::log::warn(format!(
                    "[widget:{widget_id}] stderr reader failed: {error}"
                ));
            }
        })
        .map(|_| ())
}

fn ensure_child(id: &str, spec: &CustomWidgetSpec, state: &mut SidecarState) -> Result<(), String> {
    ensure_child_with_stderr_spawner(id, spec, state, spawn_stderr_reader)
}

fn ensure_child_with_stderr_spawner(
    id: &str,
    spec: &CustomWidgetSpec,
    state: &mut SidecarState,
    spawn_stderr: impl FnOnce(&str, std::fs::File) -> std::io::Result<()>,
) -> Result<(), String> {
    if user_widgets_untrusted() {
        return Err(loc::t(loc::Key::SystemDataUnavailable).to_owned());
    }
    if let Some(child) = state.child.as_mut()
        && child.try_wait().ok().flatten().is_none()
    {
        return Ok(());
    }
    terminate(state);
    // Re-verify entry files right before (re)spawn and keep read-only share locks
    // alive until `CreateProcessW` returns, narrowing the TOCTOU window.
    let _entry_guards = verify_entry_files(spec)?;
    // Relative program paths must be resolved against the widget folder: on
    // Windows CreateProcess resolves a relative application name against the
    // *parent's* cwd, not `lpCurrentDirectory`.
    let program = Path::new(&spec.exec[0]);
    let program = if program.is_absolute() {
        program.to_path_buf()
    } else if program.components().count() > 1 || spec.root.join(program).is_file() {
        spec.root.join(program)
    } else {
        program.to_path_buf()
    };
    let spawned = spawn_suspended_in_job(&program, &spec.exec[1..], &spec.root)?;
    drop(_entry_guards);
    // Register the child + job *before* spawning stderr reader so any error path
    // terminates the process and closes the job handle.
    state.child = Some(spawned.child);
    state.job = Some(spawned.job);
    if let Err(error) = spawn_stderr(id, spawned.stderr) {
        terminate(state);
        return Err(format!("failed to spawn stderr reader: {error}"));
    }
    state.pipes = Some(Pipes {
        stdin: spawned.stdin,
        stdout: BufReader::new(spawned.stdout),
    });
    Ok(())
}

struct StderrLogLimiter {
    tokens: u8,
    last_refill: Instant,
    suppressed_lines: u64,
    suppression_notice_emitted: bool,
}

impl StderrLogLimiter {
    fn new(now: Instant) -> Self {
        Self {
            tokens: STDERR_LOG_BURST,
            last_refill: now,
            suppressed_lines: 0,
            suppression_notice_emitted: false,
        }
    }

    fn refill(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last_refill).as_secs()
            / STDERR_LOG_REFILL_INTERVAL.as_secs();
        if elapsed == 0 {
            return;
        }
        let available = (STDERR_LOG_BURST - self.tokens) as u64;
        let added = elapsed.min(available);
        self.tokens += added as u8;
        if self.tokens == STDERR_LOG_BURST {
            self.last_refill = now;
        } else {
            self.last_refill += STDERR_LOG_REFILL_INTERVAL * added as u32;
        }
    }

    fn permit(&mut self, now: Instant, widget_id: &str, emit: &mut impl FnMut(String)) -> bool {
        self.refill(now);
        if self.tokens > 0 {
            self.tokens -= 1;
            return true;
        }

        self.suppressed_lines = self.suppressed_lines.saturating_add(1);
        if !self.suppression_notice_emitted {
            emit(format!(
                "[widget:{widget_id}] stderr rate limit reached; additional output is suppressed"
            ));
            self.suppression_notice_emitted = true;
        }
        false
    }

    fn finish(&mut self, widget_id: &str, emit: &mut impl FnMut(String)) {
        if self.suppressed_lines > 0 {
            emit(format!(
                "[widget:{widget_id}] suppressed {} stderr lines due to rate limiting",
                self.suppressed_lines
            ));
            self.suppressed_lines = 0;
        }
    }
}

fn truncate_utf8_to_max_bytes(text: &str, max_bytes: usize) -> (&str, bool) {
    if text.len() <= max_bytes {
        return (text, false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

fn emit_stderr_line(
    bytes: &[u8],
    truncated: bool,
    widget_id: &str,
    limiter: &mut StderrLogLimiter,
    emit: &mut impl FnMut(String),
) {
    if !limiter.permit(Instant::now(), widget_id, emit) {
        return;
    }
    let decoded = String::from_utf8_lossy(bytes);
    let trimmed = decoded.trim();
    let (bounded, lossy_truncated) = truncate_utf8_to_max_bytes(trimmed, MAX_STDERR_LOG_TEXT_BYTES);
    let text = bounded.trim_end();
    let truncation_marker = if truncated || lossy_truncated {
        " [truncated]"
    } else {
        ""
    };
    emit(format!("[widget:{widget_id}] {text}{truncation_marker}"));
}

/// Drains stderr with fixed-size storage, even when a sidecar never writes a newline.
fn consume_stderr(
    mut reader: impl Read,
    widget_id: &str,
    mut emit: impl FnMut(String),
) -> std::io::Result<()> {
    let mut limiter = StderrLogLimiter::new(Instant::now());
    let mut read_buffer = [0; STDERR_READ_CHUNK_BYTES];
    let mut line_buffer = [0; MAX_STDERR_LINE_BYTES];
    let mut line_len = 0;
    let mut discarding_long_line = false;

    loop {
        let read = match reader.read(&mut read_buffer) {
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                if !discarding_long_line && line_len > 0 {
                    emit_stderr_line(
                        &line_buffer[..line_len],
                        false,
                        widget_id,
                        &mut limiter,
                        &mut emit,
                    );
                }
                limiter.finish(widget_id, &mut emit);
                return Err(error);
            }
        };
        if read == 0 {
            if !discarding_long_line && line_len > 0 {
                emit_stderr_line(
                    &line_buffer[..line_len],
                    false,
                    widget_id,
                    &mut limiter,
                    &mut emit,
                );
            }
            limiter.finish(widget_id, &mut emit);
            return Ok(());
        }

        for &byte in &read_buffer[..read] {
            if byte == b'\n' {
                if !discarding_long_line {
                    emit_stderr_line(
                        &line_buffer[..line_len],
                        false,
                        widget_id,
                        &mut limiter,
                        &mut emit,
                    );
                }
                line_len = 0;
                discarding_long_line = false;
            } else if !discarding_long_line {
                if line_len < MAX_STDERR_LINE_BYTES {
                    line_buffer[line_len] = byte;
                    line_len += 1;
                } else {
                    emit_stderr_line(&line_buffer, true, widget_id, &mut limiter, &mut emit);
                    line_len = 0;
                    discarding_long_line = true;
                }
            }
        }
    }
}

/// Reads one bounded NDJSON line. An oversized / unterminated line is an error, never an
/// unbounded allocation driven by a misbehaving sidecar.
fn read_reply_line(stdout: &mut BufReader<std::fs::File>) -> Result<String, String> {
    let mut limited = stdout.take(MAX_REPLY_LINE_BYTES as u64);
    let mut bytes = Vec::new();
    let read = limited
        .read_until(b'\n', &mut bytes)
        .map_err(|e| e.to_string())?;
    if read == 0 {
        return Err(loc::t(loc::Key::CustomWidgetStdoutClosed).to_owned());
    }
    if !bytes.ends_with(b"\n") {
        return Err(loc::t(loc::Key::CustomWidgetReplyTooLong).to_owned());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// A reply must carry the current protocol version *and* the exact request seq. Missing
/// fields are rejected, as documented in the sidecar protocol.
fn reply_matches(value: &Value, seq: u64) -> bool {
    value.get("protocol").and_then(Value::as_u64) == Some(u64::from(PROTOCOL_VERSION))
        && value.get("seq").and_then(Value::as_u64) == Some(seq)
}

fn request(
    id: &str,
    spec: &CustomWidgetSpec,
    sidecar: &Sidecar,
    command: &Value,
    seq: u64,
) -> Result<Value, String> {
    let mut line = command.clone();
    let object = line
        .as_object_mut()
        .ok_or_else(|| loc::t(loc::Key::CustomWidgetCommandNotObject))?;
    object.insert("protocol".to_owned(), Value::from(PROTOCOL_VERSION));
    object.insert("seq".to_owned(), Value::from(seq));

    // Take the pipes out of the shared state; the lock is released before I/O.
    let mut pipes = {
        let mut state = sidecar
            .state
            .lock()
            .map_err(|_| loc::t(loc::Key::CustomWidgetLockPoisoned))?;
        ensure_child(id, spec, &mut state)?;
        state
            .pipes
            .take()
            .ok_or_else(|| loc::t(loc::Key::CustomWidgetBusy))?
    };

    let result = (|| -> Result<Value, String> {
        let text = serde_json::to_string(&line).map_err(|e| e.to_string())?;
        writeln!(pipes.stdin, "{text}").map_err(|e| e.to_string())?;
        pipes.stdin.flush().map_err(|e| e.to_string())?;
        let mut secrets = 0u32;
        let mut replies = 0u32;
        let mut lines = 0u32;
        // Secret requests have their own budget: a widget asking for eight secrets still
        // gets its matching reply, and a spammer cannot keep the worker alive forever.
        while lines < MAX_SECRET_REQUESTS + MAX_REPLY_ATTEMPTS {
            lines += 1;
            let response = read_reply_line(&mut pipes.stdout)?;
            let value: Value = serde_json::from_str(&response).map_err(|e| e.to_string())?;
            // A sidecar may ask for a DPAPI secret in-band; answer it without
            // ever putting the value on a command line or in the log. Out-of-scope names
            // still get a `secretResult` — with an empty value.
            if value.get("cmd").and_then(Value::as_str) == Some("secret") {
                let name = value
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let secret = if secrets < MAX_SECRET_REQUESTS {
                    secrets += 1;
                    if spec.secrets.iter().any(|allowed| allowed == &name) {
                        opentaskbar_widgets::telemetry::read_dpapi_secret_for_widget(
                            &name, &spec.slug,
                        )
                        .unwrap_or_default()
                    } else {
                        opentaskbar_core::log::warn(format!(
                            "Custom widget '{id}' requested an undeclared secret; refused."
                        ));
                        String::new()
                    }
                } else {
                    String::new()
                };
                let answer = serde_json::json!({
                    "cmd": "secretResult",
                    "name": name,
                    "value": secret,
                    "seq": value.get("seq").and_then(Value::as_u64).unwrap_or(seq),
                    "protocol": PROTOCOL_VERSION,
                });
                let answer_text = serde_json::to_string(&answer).map_err(|e| e.to_string())?;
                writeln!(pipes.stdin, "{answer_text}").map_err(|e| e.to_string())?;
                pipes.stdin.flush().map_err(|e| e.to_string())?;
                continue;
            }
            replies += 1;
            if reply_matches(&value, seq) {
                return Ok(value);
            }
            if replies >= MAX_REPLY_ATTEMPTS {
                break;
            }
        }
        Err(loc::t(loc::Key::CustomWidgetNoReply).to_owned())
    })();

    if result.is_err()
        && let Ok(mut state) = sidecar.state.lock()
    {
        terminate(&mut state);
    } else if let Ok(mut state) = sidecar.state.lock() {
        state.pipes = Some(pipes);
    }
    result
}

fn expire_request(sidecar: &Sidecar, token: u64, generation: u64, kind: RequestKind) {
    if sidecar
        .active_token
        .compare_exchange(token, 0, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    if let Ok(mut state) = sidecar.state.lock() {
        terminate(&mut state);
    }
    let next_generation = generation.wrapping_add(1);
    if sidecar
        .generation
        .compare_exchange(
            generation,
            next_generation,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    sidecar.failures.fetch_add(1, Ordering::Relaxed);
    sidecar.attempt_ms.store(now_ms(), Ordering::Relaxed);
    if matches!(kind, RequestKind::Poll)
        && let Ok(mut snapshot) = sidecar.snapshot.write()
        && sidecar.generation.load(Ordering::Acquire) == next_generation
    {
        snapshot.error = Some(loc::t(loc::Key::CustomWidgetPollTimeout).to_owned());
    }
}

/// One armed watchdog: kill `token` on `sidecar` once `deadline` passes.
struct WatchdogEntry {
    deadline: Instant,
    sidecar: Arc<Sidecar>,
    token: u64,
    generation: u64,
    kind: RequestKind,
}

// Ordered by deadline only: the heap pops the earliest-expiring request first and ties are
// interchangeable (each entry carries everything `expire_request` needs).
impl PartialEq for WatchdogEntry {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline
    }
}
impl Eq for WatchdogEntry {}
impl Ord for WatchdogEntry {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.deadline.cmp(&other.deadline)
    }
}
impl PartialOrd for WatchdogEntry {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Commands accepted by the shared watchdog worker.
enum WatchdogCommand {
    Entry(WatchdogEntry),
    Shutdown,
}

/// Sender into the shared watchdog worker; `None` only when its thread failed to spawn.
static WATCHDOG_TX: OnceLock<Option<WorkerSlot<WatchdogCommand>>> = OnceLock::new();

/// The single persistent deadline worker. Every dispatched request used to spawn its own
/// 10 s sleeping OS thread; with three custom widgets polling every 5 s that churned two
/// fresh threads per widget continuously. This worker owns a deadline heap instead and
/// fires [`expire_request`] exactly when entries come due, reusing one thread for all
/// widgets for the whole session.
fn watchdog_worker(rx: mpsc::Receiver<WatchdogCommand>) {
    let mut due: BinaryHeap<Reverse<WatchdogEntry>> = BinaryHeap::new();
    loop {
        let now = Instant::now();
        while due
            .peek()
            .is_some_and(|Reverse(entry)| entry.deadline <= now)
            && let Some(Reverse(entry)) = due.pop()
        {
            expire_request(&entry.sidecar, entry.token, entry.generation, entry.kind);
        }
        // Sleep until the next deadline (or forever when nothing is armed), waking early
        // whenever a new request is enqueued or teardown asks the worker to stop.
        match due.peek().map(|Reverse(entry)| entry.deadline) {
            None => match rx.recv() {
                Ok(WatchdogCommand::Entry(entry)) => due.push(Reverse(entry)),
                Ok(WatchdogCommand::Shutdown) | Err(_) => break,
            },
            Some(deadline) => match rx.recv_timeout(deadline.saturating_duration_since(now)) {
                Ok(WatchdogCommand::Entry(entry)) => due.push(Reverse(entry)),
                Ok(WatchdogCommand::Shutdown) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            },
        }
    }
}

/// Stops and joins the shared watchdog worker within `timeout`. Idempotent
/// and a no-op when it never started; a worker that does not exit in time is
/// detached instead of delaying shutdown.
pub fn shutdown_watchdog(timeout: Duration) -> bool {
    WATCHDOG_TX
        .get()
        .and_then(Option::as_ref)
        .is_none_or(|worker| worker.shutdown(WatchdogCommand::Shutdown, timeout))
}

/// Kills a request that is still active after `IO_TIMEOUT`, without relying on another poll.
/// The request worker unblocks when the killed child's pipes close and reports the failure.
fn spawn_watchdog(sidecar: &Arc<Sidecar>, token: u64, generation: u64, kind: RequestKind) {
    let worker = WATCHDOG_TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<WatchdogCommand>(MAX_PENDING_REQUESTS);
        std::thread::Builder::new()
            .name("otb-widget-watchdog".to_owned())
            .stack_size(WATCHDOG_STACK_BYTES)
            .spawn(move || watchdog_worker(rx))
            .ok()
            .map(|join| WorkerSlot::new(tx, join))
    });
    if let Some(worker) = worker
        && worker
            .sender()
            .try_send(WatchdogCommand::Entry(WatchdogEntry {
                deadline: Instant::now() + IO_TIMEOUT,
                sidecar: Arc::clone(sidecar),
                token,
                generation,
                kind,
            }))
            .is_ok()
    {
        return;
    }
    // Shared worker unavailable (spawn failure, full buffer, disconnect): keep the timeout
    // guarantee with a one-shot sleeper. This path is a last resort, not the per-request
    // default, and never blocks the UI thread.
    let handle = Arc::clone(sidecar);
    let _ = std::thread::Builder::new()
        .name(format!("otb-widget-watchdog-{token}"))
        .stack_size(WATCHDOG_STACK_BYTES)
        .spawn(move || {
            std::thread::sleep(IO_TIMEOUT);
            expire_request(&handle, token, generation, kind);
        });
}

/// Shared dispatcher for poll and click requests. Both kinds go through the sidecar's
/// single request queue, so a click can never steal the poll's pipes or write a "sidecar
/// busy" error into the poll snapshot. Click replies never touch snapshot/backoff state.
fn dispatch(sidecar: &Arc<Sidecar>, id: String, spec: CustomWidgetSpec, kind: RequestKind) {
    let Ok(mut pending) = sidecar.pending.lock() else {
        return;
    };
    if pending.len() >= MAX_PENDING_REQUESTS {
        opentaskbar_core::log::warn(format!(
            "Custom widget '{id}' request queue full ({MAX_PENDING_REQUESTS}); rejecting request"
        ));
        return;
    }
    pending.push_back((id, spec, kind));
    drop(pending);
    ensure_request_worker(sidecar);
}

/// Starts the sidecar's request worker when it is not running. One worker drains the queue
/// for the whole session instead of a fresh OS thread per poll/click.
fn ensure_request_worker(sidecar: &Arc<Sidecar>) {
    if sidecar.worker_running.swap(true, Ordering::AcqRel) {
        return;
    }
    let worker = Arc::clone(sidecar);
    let spawned = std::thread::Builder::new()
        .name("otb-widget-worker".to_owned())
        .spawn(move || {
            // Clears the flag if the loop unwinds (a panic in run_request), so the
            // next request re-arms the worker instead of queuing behind a dead one.
            let mut running = WorkerRunningGuard::new(&worker.worker_running);
            loop {
                // Stop under the queue lock: a dispatcher either sees the running
                // worker or enqueues after this store and starts a new one.
                let next = {
                    let mut pending = worker
                        .pending
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(next) = pending.pop_front() {
                        Some(next)
                    } else {
                        running.disarm();
                        worker.worker_running.store(false, Ordering::Release);
                        None
                    }
                };
                let Some((id, spec, kind)) = next else {
                    return;
                };
                run_request(&worker, id, spec, kind);
            }
        })
        .is_ok();
    if !spawned {
        sidecar.worker_running.store(false, Ordering::Release);
    }
}

/// Releases `worker_running` when the request worker ends by unwinding. A normal
/// exit disarms it first, so it can never clear the flag of a successor worker.
struct WorkerRunningGuard<'a> {
    flag: &'a AtomicBool,
    armed: bool,
}

impl<'a> WorkerRunningGuard<'a> {
    fn new(flag: &'a AtomicBool) -> Self {
        Self { flag, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for WorkerRunningGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.flag.store(false, Ordering::Release);
        }
    }
}

/// Executes one queued request: arms its watchdog, talks to the sidecar and applies the
/// reply. Runs only on the sidecar's request worker, so requests never overlap.
fn run_request(sidecar: &Arc<Sidecar>, id: String, spec: CustomWidgetSpec, kind: RequestKind) {
    let generation = sidecar.generation.load(Ordering::Acquire);
    let seq = sidecar.seq.fetch_add(1, Ordering::Relaxed) + 1;
    sidecar.active_token.store(seq, Ordering::Release);
    spawn_watchdog(sidecar, seq, generation, kind);
    let command = match &kind {
        RequestKind::Poll => serde_json::json!({"cmd": "poll"}),
        RequestKind::Click(action_id) => serde_json::json!({"cmd": "click", "id": action_id}),
    };
    let reply = request(&id, &spec, sidecar, &command, seq);
    sidecar.active_token.store(0, Ordering::Release);
    match kind {
        RequestKind::Poll => {
            apply_reply_in_root(&id, reply, sidecar, generation, Some(&spec.root));
        }
        RequestKind::Click(_) => {
            // A late reply from a killed worker must not trigger an action either.
            if sidecar.generation.load(Ordering::Acquire) == generation {
                match reply {
                    Ok(value) => apply_action(&id, &value),
                    Err(err) => opentaskbar_core::log::warn(format!(
                        "Custom widget '{id}' click action failed: {err}"
                    )),
                }
            }
        }
    }
}

fn str_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn opt_str_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn num_field(value: &Value, key: &str, default: f64) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or(default)
}

fn bool_field(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn u32_field(value: &Value, key: &str) -> u32 {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0)
}

fn u16_field(value: &Value, key: &str, default: u16) -> u16 {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u16::try_from(n).ok())
        .unwrap_or(default)
}

fn ratio_field(value: &Value, key: &str) -> f32 {
    num_field(value, key, 0.0).clamp(0.0, 1.0) as f32
}

fn chip_from_value(value: &Value) -> Option<CustomChip> {
    let chip = value.get("chip")?;
    Some(CustomChip {
        label: str_field(chip, "label"),
        value: str_field(chip, "value"),
        ratio: chip
            .get("ratio")
            .and_then(Value::as_f64)
            .map(|r| r.clamp(0.0, 1.0) as f32),
        icon: opt_str_field(chip, "icon"),
    })
}

fn block_from_value(value: &Value) -> Option<FlyoutBlock> {
    let kind = value.get("kind")?.as_str()?;
    let text = |key: &str| str_field(value, key);
    match kind {
        "stat" => Some(FlyoutBlock::StatRow {
            label: Cow::Owned(text("label")),
            value: text("value"),
        }),
        "note" => Some(FlyoutBlock::Note(Cow::Owned(text("text")))),
        "hero" => Some(FlyoutBlock::Hero {
            value: text("value"),
            caption: opt_str_field(value, "caption"),
            centered: true,
            large: false,
            right_meta: None,
        }),
        "progress" => Some(FlyoutBlock::ProgressBar {
            label: text("label"),
            value_text: text("value"),
            ratio: ratio_field(value, "ratio"),
            tone: BarTone::Accent,
        }),
        "metric" => {
            let tiles = value
                .get("tiles")?
                .as_array()?
                .iter()
                .take(MAX_DETAILS)
                .filter_map(|pair| {
                    let pair = pair.as_array()?;
                    Some((
                        pair.first()?.as_str()?.to_owned(),
                        pair.get(1)?.as_str()?.to_owned(),
                    ))
                })
                .collect();
            Some(FlyoutBlock::MetricTiles(tiles))
        }
        "button" => Some(FlyoutBlock::ActionRow {
            id: u32_field(value, "id"),
            title: text("label"),
            subtitle: None,
            badge: None,
            icon: None,
            destructive: false,
        }),
        "chart" => {
            let series = value
                .get("series")?
                .as_array()?
                .iter()
                .take(MAX_BLOCKS)
                .filter_map(|entry| {
                    let name = entry.get("name")?.as_str()?.to_owned();
                    let samples = entry
                        .get("samples")?
                        .as_array()?
                        .iter()
                        .take(MAX_SAMPLES)
                        .filter_map(|v| v.as_f64().map(|f| f as f32))
                        .collect();
                    Some((name, samples))
                })
                .collect();
            Some(FlyoutBlock::Chart {
                label: text("label"),
                series,
                accent: (0x58, 0xd8, 0xb2),
            })
        }
        "image" => Some(FlyoutBlock::Image {
            glyph: u16_field(value, "glyph", 0xE81E),
            path: opt_str_field(value, "path"),
            pixels: None,
            size_dips: num_field(value, "size", 48.0).clamp(16.0, 256.0) as f32,
            centered: false,
        }),
        "iconBar" => {
            let buttons = value
                .get("buttons")?
                .as_array()?
                .iter()
                .take(MAX_BLOCKS)
                .filter_map(|entry| {
                    Some((
                        u32_field(entry, "id"),
                        entry.get("label")?.as_str()?.to_owned(),
                        u16_field(entry, "glyph", 0xE81E),
                        bool_field(entry, "active"),
                    ))
                })
                .collect();
            Some(FlyoutBlock::IconBar {
                buttons,
                columns: 4,
            })
        }
        "seek" => Some(FlyoutBlock::SeekSlider {
            id: u32_field(value, "id"),
            label: text("label"),
            position_secs: u32_field(value, "position"),
            duration_secs: u32_field(value, "duration"),
            ratio: ratio_field(value, "ratio"),
        }),
        "textInput" => {
            // A reversed range would panic in `f64::clamp` when the user presses Enter.
            let raw_min = num_field(value, "min", 0.0);
            let raw_max = num_field(value, "max", 100.0);
            let (min, max) = if raw_min <= raw_max {
                (raw_min, raw_max)
            } else {
                (raw_max, raw_min)
            };
            Some(FlyoutBlock::TextInput {
                id: u32_field(value, "id"),
                label: Cow::Owned(text("label")),
                value: text("value"),
                numeric: bool_field(value, "numeric"),
                password: false,
                min,
                max,
            })
        }
        _ => None,
    }
}

fn sanitize_flyout_images(flyout: &mut FlyoutSpec, root: &Path) {
    for block in &mut flyout.blocks {
        if let FlyoutBlock::Image { path, .. } = block
            && let Some(raw) = path.as_deref()
        {
            let candidate = {
                let p = Path::new(raw);
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    root.join(p)
                }
            };
            if let Some(canonical) = in_root_file(root, &candidate) {
                *path = Some(canonical.to_string_lossy().into_owned());
            } else {
                *path = None;
            }
        }
    }
}

fn flyout_from_value(value: &Value) -> Option<FlyoutSpec> {
    let flyout = value.get("flyout")?;
    let blocks = flyout
        .get("blocks")?
        .as_array()?
        .iter()
        .take(MAX_BLOCKS)
        .filter_map(block_from_value)
        .collect();
    Some(FlyoutSpec {
        atmosphere: None,
        title: Cow::Owned(str_field(flyout, "title")),
        subtitle: opt_str_field(flyout, "subtitle"),
        width_dips: num_field(flyout, "width", 280.0).clamp(180.0, 640.0) as f32,
        blocks,
    })
}

fn details_from_value(value: &Value) -> Vec<(String, String)> {
    value
        .get("flyout")
        .and_then(|f| f.get("details"))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .take(MAX_DETAILS)
                .filter_map(|row| {
                    let row = row.as_array()?;
                    Some((
                        row.first()?.as_str()?.to_owned(),
                        row.get(1)?.as_str()?.to_owned(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn apply_reply_in_root(
    _id: &str,
    reply: Result<Value, String>,
    sidecar: &Sidecar,
    generation: u64,
    root: Option<&Path>,
) -> Option<Value> {
    // A reply from a killed worker (timeout / manifest change / removal) must never
    // overwrite a newer snapshot or reset its failure counter. Sanitize image paths
    // before publishing the snapshot under this same write lock (no TOCTOU window).
    let mut snapshot = write_recover(&sidecar.snapshot);
    if sidecar.generation.load(Ordering::Acquire) != generation {
        return None;
    }
    match reply {
        Ok(value) => {
            sidecar.failures.store(0, Ordering::Relaxed);
            snapshot.chip = chip_from_value(&value);
            let mut flyout = flyout_from_value(&value);
            if let Some(flyout_mut) = flyout.as_mut() {
                if let Some(root) = root {
                    sanitize_flyout_images(flyout_mut, root);
                } else {
                    for block in &mut flyout_mut.blocks {
                        if let FlyoutBlock::Image { path, .. } = block {
                            *path = None;
                        }
                    }
                }
            }
            snapshot.flyout = flyout;
            snapshot.details = details_from_value(&value);
            snapshot.error = None;
            snapshot.at = Some(Instant::now());
            Some(value)
        }
        Err(error) => {
            sidecar.failures.fetch_add(1, Ordering::Relaxed);
            sidecar.attempt_ms.store(now_ms(), Ordering::Relaxed);
            snapshot.error = Some(error);
            None
        }
    }
}

#[cfg(test)]
fn apply_reply(
    id: &str,
    reply: Result<Value, String>,
    sidecar: &Sidecar,
    generation: u64,
) -> Option<Value> {
    apply_reply_in_root(id, reply, sidecar, generation, None)
}

fn backoff(failures: u32) -> Duration {
    let secs = 1u64 << failures.min(6);
    Duration::from_secs(secs.min(MAX_BACKOFF_SECS))
}

/// Requests a poll on a worker thread. The UI thread never blocks on a sidecar.
pub fn poll_widget(id: &str, settings: &DockSettings) {
    if !is_approved(id, settings) {
        return;
    }
    let Some(spec) = spec(id) else {
        return;
    };
    let sidecar = sidecar(id);
    if sidecar
        .snapshot
        .read()
        .ok()
        .and_then(|snapshot| snapshot.at)
        .is_some_and(|at| at.elapsed().as_secs() < u64::from(spec.poll_seconds))
    {
        return;
    }
    let failures = sidecar.failures.load(Ordering::Relaxed);
    if failures > 0
        && now_ms().saturating_sub(sidecar.attempt_ms.load(Ordering::Relaxed))
            < backoff(failures).as_millis() as u64
    {
        return;
    }
    // Timeouts are handled by the request watchdog; the request worker reports the reply.
    dispatch(&sidecar, id.to_owned(), spec, RequestKind::Poll);
}

/// Safe boolean `DockSettings` keys a custom widget `toggleSetting` action may flip.
/// Security, update, startup, consent and taskbar-replacement keys are intentionally excluded.
const ALLOWED_WIDGET_TOGGLE_KEYS: &[&str] = &[
    "AnimationsEnabled",
    "ClockShowSeconds",
    "DynamicIslandAutoHide",
    "DynamicIslandEnable",
    "DynamicIslandHideInFullscreen",
    "FocusMode",
    "MagnificationEnabled",
    "ShowClockWidget",
    "ShowDesktopButton",
    "ShowRecycleBin",
    "ShowSystemStatsWidget",
    "ShowTrayButton",
];

fn is_safe_widget_toggle_key(key: &str) -> bool {
    ALLOWED_WIDGET_TOGGLE_KEYS.contains(&key)
}

/// Applies a sidecar action. Unknown actions are ignored.
fn apply_action(id: &str, value: &Value) {
    let Some(action) = value.get("action").and_then(Value::as_str) else {
        return;
    };
    match action {
        "openUrl" => {
            if let Some(target) = value.get("target").and_then(Value::as_str) {
                let lower = target.trim().to_ascii_lowercase();
                if lower.starts_with("https://") || lower.starts_with("http://") {
                    pins::launch(target.trim().to_owned());
                } else {
                    opentaskbar_core::log::warn(format!(
                        "openUrl ignored for widget {id}: only http/https URLs are allowed"
                    ));
                }
            }
        }
        "launch" => {
            if let Some(target) = value.get("target").and_then(Value::as_str) {
                pins::launch(target.to_owned());
            }
        }
        "copy" => {
            if let Some(text) = value.get("text").and_then(Value::as_str) {
                opentaskbar_core::log::event("WidgetCopy", &[("widget", id.to_owned())]);
                let _ = opentaskbar_platform::clipboard::set_text(text);
            }
        }
        "notify" => {
            let title = value
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("OpenTaskbar");
            let body = value
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let _ = toast::show_info_toast(&format!("{title}: {body}"));
        }
        "toggleSetting" => {
            let Some(key) = value.get("key").and_then(Value::as_str) else {
                return;
            };
            // Never let a sidecar alter update, startup, taskbar replacement,
            // consent, or non-boolean settings.
            if !is_safe_widget_toggle_key(key) {
                opentaskbar_core::log::warn(format!(
                    "toggleSetting ignored for widget {id}: key is not allowlisted"
                ));
                return;
            }
            // Read the current file explicitly: a rejected file would otherwise be
            // rebuilt from defaults and the toggle would erase the user's settings.
            let Ok(mut settings) = try_load_from(&settings_path()) else {
                opentaskbar_core::log::warn("toggleSetting ignored: settings file is unreadable");
                return;
            };
            if let Ok(mut root) = serde_json::to_value(&settings) {
                let Some(current) = root.get(key).and_then(Value::as_bool) else {
                    opentaskbar_core::log::warn(format!(
                        "toggleSetting ignored for widget {id}: target setting is not a boolean"
                    ));
                    return;
                };
                root[key] = Value::Bool(!current);
                if let Ok(next) = serde_json::from_value::<DockSettings>(root) {
                    settings = next;
                    let _ = save_to(&settings_path(), &settings);
                }
            }
        }
        _ => {}
    }
}

/// Sends a flyout click to the sidecar and applies the returned action.
pub fn click_widget(id: &str, action_id: u32, settings: &DockSettings) {
    if !is_approved(id, settings) {
        return;
    }
    let Some(spec) = spec(id) else {
        return;
    };
    // A click shares the poll gate: if a poll is active the click is dropped rather than
    // racing for the pipes, and its reply is applied as an action only — never as a snapshot.
    dispatch(
        &sidecar(id),
        id.to_owned(),
        spec,
        RequestKind::Click(action_id),
    );
}

pub fn chip(id: &str) -> Option<CustomChip> {
    let handle = sidecar(id);
    let snapshot = handle.snapshot.read().ok()?;
    if snapshot.error.is_some() {
        None
    } else {
        snapshot.chip.clone()
    }
}

pub fn flyout(id: &str) -> Option<FlyoutSpec> {
    let handle = sidecar(id);
    let snapshot = handle.snapshot.read().ok()?;
    let unavailable =
        snapshot.error.is_some() || (snapshot.at.is_some() && snapshot.flyout.is_none());
    let current = if unavailable {
        None
    } else {
        snapshot.flyout.clone()
    };
    drop(snapshot);
    if unavailable {
        Some(FlyoutSpec {
            atmosphere: None,
            title: Cow::Owned(super::widget_name(id)),
            subtitle: None,
            width_dips: 280.0,
            blocks: vec![FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::SystemDataUnavailable,
            )))],
        })
    } else {
        current
    }
}

/// Dynamic Island detail rows supplied by the widget, or an error row.
pub fn details(id: &str) -> Vec<(String, String)> {
    let handle = sidecar(id);
    let snapshot = handle.snapshot.read();
    snapshot.as_ref().map_or_else(
        |_| Vec::new(),
        |s| {
            if s.error.is_some() {
                vec![(
                    loc::t(loc::Key::WidgetDetailStatus).to_owned(),
                    loc::t(loc::Key::SystemDataUnavailable).to_owned(),
                )]
            } else if !s.details.is_empty() {
                s.details.clone()
            } else {
                Vec::new()
            }
        },
    )
}

pub fn error(id: &str) -> Option<String> {
    sidecar(id)
        .snapshot
        .read()
        .ok()?
        .error
        .as_ref()
        .map(|_| loc::t(loc::Key::SystemDataUnavailable).to_owned())
}

pub fn icon_for(chip: &CustomChip, id: &str, settings: &DockSettings) -> WidgetIcon {
    chip.icon
        .as_deref()
        .and_then(super::widget_icons::icon_from_text)
        .unwrap_or_else(|| resolve_widget_icon(id, settings, WidgetIcon::Glyph(0xE81E)))
}

#[cfg(test)]
mod tests;
