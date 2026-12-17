//! Launches the native 26 KB C `OpenTaskbarWatchdog.exe` (`tools/watchdog/watchdog.c`)
//! as a separate process (`OpenTaskbarWatchdog.exe --watchdog=<pid>:<token>`).
//! The embedded PE is built for the exact target architecture by `build.rs`.
//!
//! Because it has its own process name, force-killing `OpenTaskBar.exe` never kills
//! the watchdog, so Windows' native taskbar is always restored reliably.
//!
//! The C watchdog waits on three handles: a clean-exit event, the parent process
//! handle, and a heartbeat event. `OpenTaskbar.Heartbeat.<pid>.<token>` must be
//! signalled while the dock is alive; after three 4 s timeouts with no pulse the
//! watchdog restores Explorer's taskbar on its own. This module owns that pulse
//! thread and stops it on a clean exit so no stale signal can ever keep a dead
//! dock "alive".
//!
//! # Trusted watchdog location
//!
//! Non-elevated runs keep the user-local path (`%LOCALAPPDATA%`, with the
//! byte-identical app-directory copy preferred). Elevated or unconfirmed runs
//! materialize and spawn only from `%ProgramData%\OpenTaskbar\Watchdog`, whose
//! `OpenTaskbar` parent and leaf are both given an explicit protected DACL:
//! SYSTEM/Administrators full control, interactive users read-only. If that
//! directory cannot be created or secured, the watchdog is not armed.
//!
//! In every case the spawned image is opened once, read-only, with a share mode
//! that denies write/delete, and that handle is held until `CreateProcess`
//! returns. Reparse points are rejected, the embedded PE bytes are verified
//! through the same handle (non-Store builds), and the handle's resolved final
//! path must match the intended path so junctioned parents are rejected. Store
//! builds use the signed MSIX package directory as the trusted location with
//! the same handle and final-path checks.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)] // best-effort filesystem/registration cleanup
#![allow(clippy::undocumented_unsafe_blocks)] // legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments

use std::fs;
use std::hash::{BuildHasher, RandomState};
use std::io::Read;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};

use opentaskbar_core::log;

// Test-only event-state inspection (production code only signals/closes).
#[cfg(test)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn WaitForSingleObject(handle: HANDLE, milliseconds: u32) -> u32;
    fn ResetEvent(handle: HANDLE) -> i32;
}

#[cfg(test)]
const WAIT_OBJECT_0: u32 = 0;

// build.rs compiles the PE for this exact target arch and exports its path.
// Store builds never embed an unsigned PE and instead launch the packaged
// side-by-side OpenTaskbarWatchdog.exe next to OpenTaskBar.exe.
#[cfg(not(feature = "store"))]
const WATCHDOG_BYTES: &[u8] = include_bytes!(env!("OT_WATCHDOG_EXE"));
const EVENT_PREFIX: &str = r"Local\OpenTaskbar.CleanExit.";
const HEARTBEAT_PREFIX: &str = r"Local\OpenTaskbar.Heartbeat.";
/// Well below the C watchdog's 4 s timeout / 3-miss budget.
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
/// Allow other readers (notably `CreateProcess` mapping the image) but deny
/// write and delete sharing while the verified handle is held.
const FILE_SHARE_READ: u32 = 0x0000_0001;
/// Open the directory entry itself, never a reparse target, so a planted
/// symlink/junction is visible as `FILE_ATTRIBUTE_REPARSE_POINT`.
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;

/// A named-event handle that can be shared with the heartbeat thread and is
/// closed exactly once when the last clone goes away.
#[derive(Clone)]
struct EventHandle {
    raw: HANDLE,
    _owner: Arc<EventOwner>,
}

struct EventOwner(HANDLE);

// SAFETY: Win32 event handles can be signalled and closed from any thread.
unsafe impl Send for EventHandle {}
unsafe impl Sync for EventHandle {}
// SAFETY: the raw handle is immutable and only closed by `EventOwner::drop`.
unsafe impl Send for EventOwner {}
unsafe impl Sync for EventOwner {}

impl EventOwner {
    fn new(raw: HANDLE) -> Self {
        Self(raw)
    }
}

impl Drop for EventOwner {
    fn drop(&mut self) {
        // SAFETY: owned handle closed once, when the last clone is dropped.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

impl EventHandle {
    fn signal(&self) -> bool {
        // SAFETY: valid event handle owned for the lifetime of this value.
        unsafe { SetEvent(self.raw) != 0 }
    }
}

struct WatchdogState {
    clean_exit: EventHandle,
    heartbeat: EventHandle,
    stop: Arc<AtomicBool>,
    pulse_thread: Option<JoinHandle<()>>,
    /// The `OpenTaskbarWatchdog.exe` process. Kept (not dropped after spawn)
    /// so liveness can be checked with `try_wait`: a slot that merely holds
    /// event handles says nothing about whether the child is still alive.
    child: Option<Child>,
}

static WATCHDOG: Mutex<Option<WatchdogState>> = Mutex::new(None);

/// A clean-exit signal is only trustworthy after the native taskbar has been
/// *verified* as restored. `taskbar::restore_from_journal` publishes that fact
/// with [`set_restore_verified`]; every new `arm()` resets it. This makes the
/// legacy `notify_clean_exit()` call in `main.rs` (which runs before
/// `end_replacement()`) harmless instead of disabling recovery too early.
static RESTORE_VERIFIED: AtomicBool = AtomicBool::new(false);

/// Records the outcome of the most recent restore attempt. Called by the shell
/// restore path with `false` on *every* failed/aborted attempt so a stale
/// success can never authorize a later clean-exit signal.
pub fn set_restore_verified(verified: bool) {
    RESTORE_VERIFIED.store(verified, Ordering::SeqCst);
}

#[cfg(test)]
pub fn is_restore_verified() -> bool {
    RESTORE_VERIFIED.load(Ordering::SeqCst)
}

/// Pure policy behind the legacy signal: a clean exit may only be signalled
/// when a restore has been verified in the current replacement session.
fn clean_exit_permitted(restore_verified: bool) -> bool {
    restore_verified
}

/// Builds the single `--watchdog=<pid>:<token>` argument understood by the C
/// watchdog and by [`parse_watchdog_arg`].
fn watchdog_arg(pid: u32, token: &str) -> String {
    format!("--watchdog={pid}:{token}")
}

/// Parses and validates the watchdog command-line argument. Rejects missing
/// prefixes, non-numeric/zero PIDs and non-hex tokens before a process is
/// spawned, so a malformed argument can never silently disable recovery.
fn parse_watchdog_arg(arg: &str) -> Option<(u32, String)> {
    let rest = arg.strip_prefix("--watchdog=")?;
    let (pid, token) = rest.split_once(':')?;
    let pid = pid.parse::<u32>().ok()?;
    // Both the legacy 16-hex token and reference GUID "N" (32 hex) are valid.
    if pid == 0 || !(is_hex_token(token) || is_reference_guid_token(token)) {
        return None;
    }
    Some((pid, token.to_owned()))
}

/// Hex token check shared by the Rust armer and the C watchdog parser. Accepts
/// exactly the historical 16-hex token and `Guid.NewGuid().ToString("N")`'s
/// 32-hex token; no other length or character may reach a named-event path.
fn is_hex_token(token: &str) -> bool {
    matches!(token.len(), 16 | 32) && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// True for a reference GUID "N" token (exactly 32 hex digits, e.g. `0f3a9c1122334455aabbccddeeff0011`).
fn is_reference_guid_token(token: &str) -> bool {
    token.len() == 32 && is_hex_token(token)
}

/// Creates a named event. The heartbeat MUST be auto-reset: `watchdog.c` waits
/// with a 4 s timeout and counts timeouts, and a manual-reset event that stayed
/// signalled after the first pulse would disable crash recovery entirely.
/// Clean-exit stays manual-reset so the signal cannot be consumed by a stray wait.
fn create_event(name: &str, manual_reset: bool) -> Option<EventHandle> {
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: fixed name, explicit reset mode, initially unsignalled.
    let handle =
        unsafe { CreateEventW(std::ptr::null(), i32::from(manual_reset), 0, wide.as_ptr()) };
    (!handle.is_null()).then(|| EventHandle {
        raw: handle,
        _owner: Arc::new(EventOwner::new(handle)),
    })
}

/// A verified watchdog image plus the handle that keeps it immutable until the
/// child process has been created.
///
/// The handle is opened read-only with `FILE_SHARE_READ` (denying write/delete)
/// and is dropped only after `Command::spawn` returns. A same-user process can
/// therefore no longer swap the executable between the byte check and the
/// spawn, even though the containing directory is user-writable.
struct WatchdogImage {
    path: PathBuf,
    /// Held for its share-mode side effect, not for I/O.
    _handle: fs::File,
}

/// Opens `path` as an immutable image handle and verifies it through that same
/// handle.
///
/// Guarantees:
/// - reparse points are rejected (the handle refers to the directory entry);
/// - `expected` (when provided) must match the file bytes exactly;
/// - `expected_final` (when provided) must equal the handle's resolved final
///   path, so a junctioned parent cannot redirect the image elsewhere.
///
/// The returned handle denies write/delete sharing. `None` means the image
/// cannot be trusted.
fn open_verified_image(
    path: &Path,
    expected: Option<&[u8]>,
    expected_final: Option<&Path>,
) -> Option<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return None;
    }
    if let Some(expected_final) = expected_final
        && !final_path_matches(&file, expected_final)
    {
        return None;
    }
    if let Some(expected) = expected {
        let mut bytes = Vec::with_capacity(expected.len());
        (&file)
            .take(expected.len() as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes != expected {
            return None;
        }
    }
    Some(file)
}

/// Compares the handle's resolved final path with the intended path.
///
/// `GetFinalPathNameByHandleW` returns a `\\?\`-prefixed DOS path. Both sides
/// are normalized and compared case-insensitively, so a junction or symlink in
/// any parent component is rejected even though the leaf is a regular file.
fn final_path_matches(file: &fs::File, intended: &Path) -> bool {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;

    let handle = file.as_raw_handle() as HANDLE;
    let mut buffer = vec![0u16; 32_768];
    // SAFETY: `buffer` is writable for its full length and `handle` is owned by
    // `file` for the duration of the call. Flags 0 request a normalized DOS path.
    let length =
        unsafe { GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), buffer.len() as u32, 0) };
    if length == 0 || length as usize >= buffer.len() {
        return false;
    }
    let resolved = OsString::from_wide(&buffer[..length as usize]);
    let resolved = normalize_nt_path(Path::new(&resolved));
    let intended = normalize_nt_path(intended);
    let resolved = resolved.to_string_lossy();
    let intended = intended.to_string_lossy();
    resolved
        .trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(intended.trim_end_matches(['\\', '/']))
}

/// Strips the `\\?\` / `\\?\UNC\` namespace prefixes so a final path can be
/// compared with an ordinary absolute path.
fn normalize_nt_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Byte-exact update check. A file with the right length but different bytes is
/// stale/corrupt and must be rewritten (`SequenceEqual` parity).
#[cfg(not(feature = "store"))]
fn needs_watchdog_refresh(existing: Option<&[u8]>, expected: &[u8]) -> bool {
    existing != Some(expected)
}

/// App-directory priority, but only for a byte-identical PE. A stale or
/// wrong-architecture file left beside the EXE must never silently replace the
/// architecture-matched binary built by `build.rs`.
#[cfg(not(feature = "store"))]
fn app_dir_watchdog_matches(path: &Path) -> bool {
    // Reuses the hardened open: byte-identical, regular file, not a reparse point.
    open_verified_image(path, Some(WATCHDOG_BYTES), None).is_some()
}

#[cfg(not(feature = "store"))]
fn select_watchdog_path(app_dir_candidate: Option<PathBuf>, data_dir_path: PathBuf) -> PathBuf {
    app_dir_candidate
        .filter(|path| app_dir_watchdog_matches(path))
        .unwrap_or(data_dir_path)
}

fn app_dir_watchdog() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|dir| dir.join("OpenTaskbarWatchdog.exe"))
}

/// Whether the watchdog must live in an administrator-only directory.
static ELEVATED_INSTALL: OnceLock<bool> = OnceLock::new();

/// Configures the watchdog install-location policy. Call once at startup with
/// `true` when the process is elevated **or when elevation cannot be
/// confirmed**. The first call wins; later calls are no-ops. An unconfigured
/// production process defaults to the fail-closed `true`, while unit tests
/// default to `false` so they keep exercising the user-local path.
pub fn set_elevated_install(elevated: bool) {
    let _ = ELEVATED_INSTALL.set(elevated);
}

/// A unique, unpredictable temp name next to the destination so `create_new`
/// can never follow a pre-existing symlink planted by another process.
#[cfg(not(feature = "store"))]
fn unique_watchdog_temp(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy();
    let token = RandomState::new().hash_one((std::process::id(), std::time::SystemTime::now()));
    Some(path.with_file_name(format!(".{name}.{token:016x}.tmp")))
}

/// Reads the existing watchdog for the byte-exact refresh decision.
///
/// Bounded by construction: the opened handle's length must already equal the
/// embedded PE length, and at most `len + 1` bytes are read so concurrent
/// growth is detected without an unbounded allocation.
#[cfg(not(feature = "store"))]
fn refresh_watchdog_exe(path: &Path) {
    use std::io::Write;

    fn existing_watchdog_bytes(path: &Path) -> Option<Vec<u8>> {
        let file = fs::File::open(path).ok()?;
        let length = file.metadata().ok()?.len();
        if length != WATCHDOG_BYTES.len() as u64 {
            return None;
        }
        let mut bytes = Vec::with_capacity(WATCHDOG_BYTES.len());
        (&file)
            .take(WATCHDOG_BYTES.len() as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    }

    // Shadow with an owned path so the atomic-replace call keeps its exact
    // `fs::rename(&tmp, &path)` form.
    let path = path.to_path_buf();
    // A reparse point is never trusted: read it as "missing" so the temp-file
    // replace below overwrites the link itself instead of its target.
    let existing = fs::symlink_metadata(&path)
        .ok()
        .filter(|meta| meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        .and_then(|_| existing_watchdog_bytes(&path));
    if !needs_watchdog_refresh(existing.as_deref(), WATCHDOG_BYTES) {
        return;
    }
    let Some(tmp) = unique_watchdog_temp(&path) else {
        return;
    };
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut file| {
            file.write_all(WATCHDOG_BYTES)?;
            file.flush()
        });
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    // Only the atomic `MoveFileExW(MOVEFILE_REPLACE_EXISTING)` replace is used:
    // if it fails, the previous valid executable stays intact and the temp file
    // is discarded. The old file is never deleted first.
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

#[cfg(not(feature = "store"))]
fn ensure_watchdog_exe() -> Option<WatchdogImage> {
    fn elevated_install() -> bool {
        *ELEVATED_INSTALL.get_or_init(|| !cfg!(test))
    }

    /// `%ProgramData%\OpenTaskbar\Watchdog`, with both this directory and its
    /// `OpenTaskbar` parent explicitly restricted to SYSTEM/Administrators.
    fn trusted_watchdog_dir() -> Option<PathBuf> {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SE_FILE_OBJECT,
            SetNamedSecurityInfoW,
        };
        use windows_sys::Win32::Security::{
            ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
            PROTECTED_DACL_SECURITY_INFORMATION,
        };

        fn is_plain_directory(path: &Path) -> bool {
            fs::symlink_metadata(path).is_ok_and(|meta| {
                meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            })
        }

        /// Creates `dir` (if needed) and replaces its DACL with a protected one:
        /// SYSTEM and Administrators full control, interactive users read-only.
        ///
        /// The DACL is set with SDDL through
        /// `ConvertStringSecurityDescriptorToSecurityDescriptorW` and
        /// `SetNamedSecurityInfoW`, so a directory planted earlier by a
        /// medium-integrity process cannot keep write access. Reparse-point
        /// directories are rejected before the DACL is applied.
        fn secure_admin_directory(dir: &Path) -> bool {
            if fs::create_dir_all(dir).is_err() || !is_plain_directory(dir) {
                return false;
            }
            let mut wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
            // Protected DACL (P): no inherited ACEs. Object+container inherit
            // (OICI) for children. SYSTEM/Administrators full control, users
            // read-only.
            let sddl =
                opentaskbar_core::wide("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FR;;;BU)");
            let mut descriptor: *mut c_void = std::ptr::null_mut();
            let mut descriptor_length = 0u32;
            // SAFETY: the SDDL is NUL-terminated, revision 1 is the documented
            // value, and the out-parameters are valid stack slots.
            let converted = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    1,
                    &raw mut descriptor,
                    &raw mut descriptor_length,
                )
            };
            if converted == 0 || descriptor.is_null() {
                return false;
            }
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut present = 0;
            let mut defaulted = 0;
            // SAFETY: `descriptor` is a valid absolute security descriptor
            // returned above; the DACL pointer stays valid until `LocalFree`.
            let read = unsafe {
                GetSecurityDescriptorDacl(
                    descriptor,
                    &raw mut present,
                    &raw mut dacl,
                    &raw mut defaulted,
                )
            };
            // SAFETY: `wide` is NUL-terminated; SetNamedSecurityInfo copies the
            // DACL into the object's security descriptor before returning.
            let applied = read != 0
                && present != 0
                && unsafe {
                    SetNamedSecurityInfoW(
                        wide.as_mut_ptr(),
                        SE_FILE_OBJECT,
                        DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        dacl,
                        std::ptr::null_mut(),
                    ) == 0
                };
            // SAFETY: `descriptor` came from Convert... and is freed exactly once.
            unsafe {
                let _ = LocalFree(descriptor);
            }
            applied
        }

        let program_data = std::env::var_os("ProgramData")?;
        let root = PathBuf::from(program_data).join(opentaskbar_core::paths::APP_DATA_FOLDER_NAME);
        let dir = root.join("Watchdog");
        // The parent needs the same protection: a user-writable parent could
        // otherwise rename or delete the restricted child via FILE_DELETE_CHILD.
        for candidate in [&root, &dir] {
            if !secure_admin_directory(candidate) {
                log::warn(format!(
                    "Could not secure administrator-only watchdog directory {}; \
                     watchdog launch is skipped.",
                    candidate.display()
                ));
                return None;
            }
        }
        Some(dir)
    }

    let elevated = elevated_install();
    let path = if elevated {
        // Elevated (or unconfirmed) runs never use the user-writable local
        // path: both the directory and the image path are administrator-only.
        let dir = trusted_watchdog_dir()?;
        let path = dir.join(opentaskbar_core::paths::WATCHDOG_FILE_NAME);
        refresh_watchdog_exe(&path);
        path
    } else {
        let data_dir = opentaskbar_core::paths::shared_app_data_dir();
        let data_path = opentaskbar_core::paths::watchdog_path();
        let path = select_watchdog_path(app_dir_watchdog(), data_path);
        if path == opentaskbar_core::paths::watchdog_path() {
            let _ = fs::create_dir_all(&data_dir);
            refresh_watchdog_exe(&path);
        }
        path
    };
    let expected_final = elevated.then_some(path.as_path());
    let handle = open_verified_image(&path, Some(WATCHDOG_BYTES), expected_final)?;
    Some(WatchdogImage {
        path,
        _handle: handle,
    })
}

/// Store/MSIX builds only launch the signed side-by-side binary shipped next to
/// `OpenTaskBar.exe` and never drop an executable into `%LOCALAPPDATA%`.
#[cfg(feature = "store")]
fn select_packaged_watchdog_path(app_dir_candidate: Option<PathBuf>) -> Option<PathBuf> {
    app_dir_candidate.filter(|path| path.is_file())
}

#[cfg(feature = "store")]
fn ensure_watchdog_exe() -> Option<WatchdogImage> {
    let candidate = app_dir_watchdog();
    let resolved = select_packaged_watchdog_path(candidate.clone());
    let Some(path) = resolved else {
        match candidate {
            Some(path) => log::warn(format!(
                "Packaged OpenTaskbarWatchdog.exe not found next to executable ({}); \
                 skipping watchdog launch in Store build.",
                path.display()
            )),
            None => log::warn(
                "Could not resolve executable directory for packaged OpenTaskbarWatchdog.exe; \
                 skipping watchdog launch in Store build.",
            ),
        }
        return None;
    };
    // The MSIX package directory is the trusted location. No embedded PE to
    // compare against in Store builds, but the handle still rejects reparse
    // points and junctioned parents (final-path match) and blocks replacement
    // until the child exists.
    let handle = open_verified_image(&path, None, Some(&path));
    if handle.is_none() {
        log::warn(format!(
            "Packaged OpenTaskbarWatchdog.exe at {} is not a trustworthy regular file; \
             skipping watchdog launch in Store build.",
            path.display()
        ));
    }
    handle.map(|handle| WatchdogImage {
        path,
        _handle: handle,
    })
}

/// Consecutive `SetEvent` failures after which the heartbeat gives up. The
/// give-up ends this thread, which [`watchdog_state_is_live`] observes as a
/// finished pulse thread — silently signalling a broken handle forever would
/// let the C watchdog restore the taskbar under a live dock while the Rust
/// slot still claims to be armed.
const HEARTBEAT_MAX_SIGNAL_FAILURES: u32 = 3;

/// Pulses the named heartbeat event until `stop` is set. Factored out of the
/// process spawn so the thread can be exercised directly in tests.
fn heartbeat_loop(heartbeat: EventHandle, stop: Arc<AtomicBool>, interval: Duration) {
    let mut failures = 0u32;
    while !stop.load(Ordering::Relaxed) {
        if heartbeat.signal() {
            failures = 0;
        } else {
            failures += 1;
            if failures == 1 {
                log::warn("Watchdog heartbeat signal failed; retrying.");
            }
            if failures >= HEARTBEAT_MAX_SIGNAL_FAILURES {
                log::error(
                    "Watchdog heartbeat signal keeps failing; stopping the pulse thread \
                     so the watchdog slot can be re-armed.",
                );
                break;
            }
        }
        thread::sleep(interval);
    }
}

fn spawn_heartbeat(
    heartbeat: EventHandle,
    stop: Arc<AtomicBool>,
    interval: Duration,
) -> Option<JoinHandle<()>> {
    thread::Builder::new()
        .name("opentaskbar-heartbeat".into())
        .spawn(move || heartbeat_loop(heartbeat, stop, interval))
        .ok()
}

/// Stops the heartbeat before signalling clean exit, so no pulse can keep a
/// dock that has already restored Explorer's taskbar "alive".
fn stop_heartbeat_and_signal(state: &mut WatchdogState) -> bool {
    state.stop.store(true, Ordering::Relaxed);
    if let Some(thread) = state.pulse_thread.take() {
        let _ = thread.join();
    }
    state.clean_exit.signal()
}

/// True only while *both* halves of the watchdog are alive: the C child
/// process has not exited (`try_wait` still reports it running) and the
/// heartbeat pulse thread has not finished. A missing/exited child, a
/// `try_wait` error, or a dead pulse thread all fail closed — before this
/// check, `is_armed()` was a bare `slot.is_some()`, so a watchdog that had
/// died (or whose heartbeat thread never spawned) kept the fail-closed
/// `begin_replacement` gate open with no crash recovery behind it, and the
/// occupied slot blocked every later `arm()` from ever respawning it.
fn watchdog_state_is_live(state: &mut WatchdogState) -> bool {
    let child_running = state
        .child
        .as_mut()
        .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
    let pulse_running = state
        .pulse_thread
        .as_ref()
        .is_some_and(|thread| !thread.is_finished());
    child_running && pulse_running
}

/// Tears down a stale slot: stops and joins the pulse thread, then kills and
/// reaps the child if it is somehow still running (child alive but pulse
/// dead). Event handles close when the state drops.
fn discard_watchdog_state(state: &mut WatchdogState) {
    state.stop.store(true, Ordering::Relaxed);
    if let Some(thread) = state.pulse_thread.take() {
        let _ = thread.join();
    }
    if let Some(mut child) = state.child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Arms the watchdog and starts the heartbeat pulse. Idempotent.
pub fn arm() {
    // A new replacement session starts unverified even when a previous session
    // restored successfully (e.g. startup heal before `arm()`).
    set_restore_verified(false);
    let Ok(mut slot) = WATCHDOG.lock() else {
        return;
    };
    if slot.is_some() {
        let still_live = slot.as_mut().is_some_and(watchdog_state_is_live);
        if still_live {
            return;
        }
        // The previous child/pulse died without a clean exit clearing the
        // slot. Discard it instead of treating the stale slot as armed, so
        // this call can spawn a fresh watchdog below.
        log::warn(
            "Watchdog slot held a dead child or heartbeat; discarding it so a fresh watchdog can be armed.",
        );
        let mut stale = slot.take();
        if let Some(state) = stale.as_mut() {
            discard_watchdog_state(state);
        }
    }
    let Some(image) = ensure_watchdog_exe() else {
        #[cfg(not(feature = "store"))]
        log::warn("Failed to materialize native OpenTaskbarWatchdog.exe.");
        return;
    };
    let pid = std::process::id();
    // `Guid.NewGuid().ToString("N")` parity: a 32-hex token. The random
    // seed prevents a stale event from a recycled PID from keeping us "alive".
    let hasher = RandomState::new();
    let high = hasher.hash_one(pid);
    let low = hasher.hash_one(high ^ u64::from(pid));
    let token = format!("{high:016x}{low:016x}");
    let Some(clean_exit) = create_event(&format!("{EVENT_PREFIX}{pid}.{token}"), true) else {
        return;
    };
    let Some(heartbeat) = create_event(&format!("{HEARTBEAT_PREFIX}{pid}.{token}"), false) else {
        return;
    };
    let arg = watchdog_arg(pid, &token);
    // Defensive: never spawn with an argument the watchdog cannot parse back.
    if parse_watchdog_arg(&arg).is_none() {
        log::warn("Invalid watchdog arguments; recovery not armed.");
        return;
    }
    // Prefer breaking away from the caller's job object (packaged installs
    // run inside the package job; a watchdog bound to it would die with the
    // package during update/uninstall and could not restore the taskbar).
    // Fall back to a plain spawn and say so in the log: if breakaway is
    // denied by the job, recovery still works for crashes, just not across
    // package removal.
    let breakaway = Command::new(&image.path)
        .arg(&arg)
        .creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB)
        .spawn();
    let spawned = match breakaway {
        Ok(child) => Ok(child),
        Err(breakaway_error) => {
            log::warn(format!(
                "Watchdog breakaway spawn failed ({breakaway_error}); retrying inside the job."
            ));
            Command::new(&image.path)
                .arg(&arg)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
        }
    };
    // Both spawn attempts are done: the image is mapped and the verified handle
    // no longer needs to block replacement of the on-disk file.
    drop(image);
    match spawned {
        Ok(child) => {
            let stop = Arc::new(AtomicBool::new(false));
            let Some(pulse_thread) =
                spawn_heartbeat(heartbeat.clone(), Arc::clone(&stop), HEARTBEAT_INTERVAL)
            else {
                // Without the pulse thread the child would restore the
                // taskbar under a live dock after ~12 s; leave the slot
                // empty (not armed) so a later `arm()` can retry cleanly.
                log::error(
                    "Watchdog heartbeat thread could not be spawned; killing the watchdog \
                     child and leaving recovery unarmed.",
                );
                let mut child = child;
                let _ = child.kill();
                let _ = child.wait();
                return;
            };
            *slot = Some(WatchdogState {
                clean_exit,
                heartbeat,
                stop,
                pulse_thread: Some(pulse_thread),
                child: Some(child),
            });
            log::info("Watchdog armed; heartbeat pulse active.");
        }
        Err(err) => log::warn(format!("Failed to start C watchdog: {err}")),
    }
}

/// Signals one heartbeat pulse manually (useful when the UI loop drives recovery).
/// The dedicated pulse thread already does this once per second; extra pulses are harmless.
pub fn heartbeat() {
    if let Ok(state) = WATCHDOG.lock()
        && let Some(state) = state.as_ref()
    {
        state.heartbeat.signal();
    }
}

/// True only while the watchdog child process and its heartbeat pulse thread
/// are both actually alive (see [`watchdog_state_is_live`]). A stale slot
/// left behind by a dead child reports `false` here and is discarded by the
/// next [`arm()`] so recovery can be re-established.
pub fn is_armed() -> bool {
    WATCHDOG
        .lock()
        .is_ok_and(|mut state| state.as_mut().is_some_and(watchdog_state_is_live))
}

/// Stops the heartbeat first, then tells the watchdog this was a clean exit.
///
/// Safe to call from the legacy exit path *before* restoration: unless
/// [`set_restore_verified`] has recorded a verified restore for this session,
/// the call is a no-op and the watchdog stays armed. `taskbar::end_replacement`
/// verifies first, then calls this again; that second call is the one that
/// actually releases the watchdog.
pub fn notify_clean_exit() {
    if !clean_exit_permitted(RESTORE_VERIFIED.load(Ordering::SeqCst)) {
        log::info("Clean-exit signal deferred: native taskbar restore not verified yet.");
        return;
    }
    let Ok(mut state) = WATCHDOG.lock() else {
        return;
    };
    let Some(mut watchdog) = state.take() else {
        return;
    };
    if stop_heartbeat_and_signal(&mut watchdog) {
        log::info("Watchdog clean-exit signalled; heartbeat stopped.");
    }
}

#[cfg(test)]
#[path = "../tests/unit/watchdog_tests.rs"]
mod tests;
