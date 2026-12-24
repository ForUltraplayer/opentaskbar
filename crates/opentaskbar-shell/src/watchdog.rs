//! Launches the native 26 KB C `OpenTaskbarWatchdog.exe` (`tools/watchdog/watchdog.c`)
//! as a separate process (`OpenTaskbarWatchdog.exe --watchdog=<pid>:<token>`).
//! The embedded PE is built for the exact target architecture by `build.rs`.
//!
//! Because it has its own process name, force-killing `OpenTaskBar.exe` never kills
//! the watchdog. Recovery still depends on Explorer responding.
//!
//! The C watchdog waits on three handles: a clean-exit event, the parent process
//! handle, and a heartbeat event. `OpenTaskbar.Heartbeat.<pid>.<token>` must be
//! signalled only when the dock UI has reported a recent message-loop tick.
//! The watchdog checks the owning dock window before acting on a lost heartbeat.
//!
//! # Trusted watchdog location
//!
//! Non-elevated runs keep the user-local path (`%LOCALAPPDATA%`, with the
//! byte-identical app-directory copy preferred). Elevated or unconfirmed runs
//! first prefer a verified administrator-owned installation directory that
//! already holds a byte-identical watchdog; otherwise they use
//! `%ProgramData%\OpenTaskbar\Watchdog`. ProgramData is resolved with
//! `SHGetKnownFolderPath(FOLDERID_ProgramData)`, not an environment variable.
//!
//! New dedicated directories are created with `CreateDirectoryW` and a
//! `SECURITY_ATTRIBUTES` descriptor from the SDDL policy (SYSTEM/Administrators
//! full control, interactive users read-only). Existing directories are never
//! re-permissioned or adopted. Every ancestor is walked root-to-leaf and
//! verified through its own handle: non-reparse, final path equal to the
//! intended path, ownership/DACL policy appropriate to the level, and no
//! non-administrator allow ACE granting dangerous rights (write, append, delete,
//! delete-child, write-DAC or write-owner on dedicated components; the
//! tamper-relevant subset on shared OS ancestry, where Windows intentionally
//! lets users create siblings). Those handles deny delete sharing and are held
//! until `CreateProcess` returns. If any component fails verification, the
//! watchdog is not armed (fail closed).
//!
//! Operational consequence: a pre-existing permissive `%ProgramData%`
//! directory (or any other failed ancestry check) disables watchdog crash
//! recovery for that run and logs one warning. It does not disable the dock;
//! manual recovery remains available through the taskbar recovery journal
//! (`--restore`).
//!
//! In every case the spawned image is opened once, read-only, with a share mode
//! that denies write/delete, and that handle is held until `CreateProcess`
//! returns. Reparse points are rejected, the embedded PE bytes are verified
//! through the same handle (non-Store builds), and the handle's resolved final
//! path must match the intended path so junctioned parents are rejected. Store
//! builds anchor trust at the OS-reported MSIX package path (not at an assumed
//! owner SID), walk and hold the full ancestry to the package directory, and
//! then apply the same final image verification.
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
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{ACL, PSID};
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
const FINAL_EXIT_PREFIX: &str = r"Local\OpenTaskbar.FinalExit.";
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

/// Condvar-backed shutdown signal so `opentaskbar-heartbeat` wakes immediately
/// instead of blocking clean exit inside `thread::sleep(HEARTBEAT_INTERVAL)`.
#[derive(Clone, Default)]
struct HeartbeatStop(Arc<(Mutex<bool>, Condvar)>);

impl HeartbeatStop {
    fn is_stopped(&self) -> bool {
        *self
            .0
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn request(&self) {
        let mut stopped = self
            .0
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *stopped = true;
        drop(stopped);
        self.0.1.notify_all();
    }

    /// Waits up to `interval`, returning `true` if stop was requested.
    fn wait_timeout(&self, interval: Duration) -> bool {
        let stopped = self
            .0
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *stopped {
            return true;
        }
        let (guard, _) = self
            .0
            .1
            .wait_timeout(stopped, interval)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard
    }
}

struct WatchdogState {
    clean_exit: EventHandle,
    final_exit: EventHandle,
    _heartbeat: EventHandle,
    ui_pulse: Arc<AtomicBool>,
    stop: HeartbeatStop,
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
    /// Handles for every verified directory in the trusted ancestry. They deny
    /// delete sharing, so no component can be renamed, junctioned or removed
    /// while the image is being launched.
    _directory_guards: Vec<fs::File>,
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

/// Rights that let a non-administrator replace, delete or re-permission a
/// trusted directory entry.
const ANCESTRY_DANGEROUS_RIGHTS: u32 = 0x0001_0000 // DELETE
    | 0x0000_0040 // FILE_DELETE_CHILD
    | 0x0004_0000 // WRITE_DAC
    | 0x0008_0000 // WRITE_OWNER
    | 0x4000_0000 // GENERIC_WRITE
    | 0x1000_0000; // GENERIC_ALL
/// Additionally reject ordinary write/append for our dedicated components.
const DEDICATED_DANGEROUS_RIGHTS: u32 = ANCESTRY_DANGEROUS_RIGHTS
    | 0x0000_0002 // FILE_WRITE_DATA / FILE_ADD_FILE
    | 0x0000_0004 // FILE_APPEND_DATA / FILE_ADD_SUBDIRECTORY
    | 0x0000_0010 // FILE_WRITE_EA
    | 0x0000_0100; // FILE_WRITE_ATTRIBUTES

/// How strictly a trusted directory's DACL is checked.
// The variant set is build-dependent (`Dedicated` is portable-only,
// `Package` is Store-only), so one is always unused in a given build.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
enum DaclScope {
    /// Shared OS ancestry: users may be allowed to create siblings by design,
    /// but must never be able to delete, rename or re-permission this entry.
    Ancestry,
    /// A dedicated component we own: no non-administrator write at all.
    Dedicated,
    /// An OS-identified package location. Ownership is still checked: an
    /// owner implicitly holds WRITE_DAC, so only Administrators, SYSTEM or
    /// TrustedInstaller is acceptable.
    Package,
}

impl DaclScope {
    fn dangerous_rights(self) -> u32 {
        match self {
            Self::Ancestry | Self::Package => ANCESTRY_DANGEROUS_RIGHTS,
            Self::Dedicated => DEDICATED_DANGEROUS_RIGHTS,
        }
    }

    /// TrustedInstaller owns most OS install roots; it is acceptable only for
    /// OS-managed ancestry and package locations, never for our dedicated dirs.
    fn allows_trusted_installer(self) -> bool {
        matches!(self, Self::Ancestry | Self::Package)
    }
}

/// Opens a directory for verification, denying delete sharing so it cannot be
/// renamed or junctioned away while the image is launched. The handle refers to
/// the directory entry itself, never a reparse target.
fn open_directory_guard(path: &Path) -> Option<fs::File> {
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()
}

/// Verifies one directory through its handle: non-reparse, resolved final path
/// equal to the intended path, owned according to `scope`, with a DACL that
/// grants no dangerous rights to a non-administrator principal. Returns the
/// held handle on success.
fn verify_trusted_directory(path: &Path, scope: DaclScope) -> Option<fs::File> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    };

    let Some(guard) = open_directory_guard(path) else {
        log::warn(format!(
            "Watchdog trust check failed: could not open directory handle for {}.",
            path.display()
        ));
        return None;
    };
    let metadata = match guard.metadata() {
        Ok(metadata) => metadata,
        Err(error) => {
            log::warn(format!(
                "Watchdog trust check failed: could not read metadata for {}: {}.",
                path.display(),
                error
            ));
            return None;
        }
    };
    if !metadata.is_dir() {
        log::warn(format!(
            "Watchdog trust check failed: {} is not a directory.",
            path.display()
        ));
        return None;
    }
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        log::warn(format!(
            "Watchdog trust check failed: {} is a reparse point.",
            path.display()
        ));
        return None;
    }
    if !final_path_matches(&guard, path) {
        log::warn(format!(
            "Watchdog trust check failed: final path does not match requested directory {}.",
            path.display()
        ));
        return None;
    }
    let mut owner: PSID = std::ptr::null_mut();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: `guard` owns a valid handle for the call; every out-parameter is
    // a valid stack slot and `descriptor` is freed exactly once below.
    let status = unsafe {
        GetSecurityInfo(
            guard.as_raw_handle() as HANDLE,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &raw mut owner,
            std::ptr::null_mut(),
            &raw mut dacl,
            std::ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if status != 0 {
        log::warn(format!(
            "Watchdog trust check failed: GetSecurityInfo returned status {} for {}.",
            status,
            path.display()
        ));
        return None;
    }
    let owner_ok = sid_is_admin_principal(owner, scope.allows_trusted_installer());
    let dacl_ok = dacl_is_restrictive(dacl, scope);
    if !owner_ok {
        log::warn(format!(
            "Watchdog trust check failed: directory owner is not an accepted administrator, SYSTEM, or TrustedInstaller principal for {} (scope: {:?}).",
            path.display(),
            scope
        ));
    }
    if !dacl_ok {
        log::warn(format!(
            "Watchdog trust check failed: DACL grants a dangerous right or could not be safely evaluated for {} (scope: {:?}).",
            path.display(),
            scope
        ));
    }
    let trusted = owner_ok && dacl_ok;
    // SAFETY: `descriptor` came from GetSecurityInfo and is freed exactly once.
    unsafe {
        let _ = LocalFree(descriptor);
    }
    trusted.then_some(guard)
}

/// Walks an absolute path root-to-leaf, verifying and holding every directory
/// component through its own handle. The final component uses `leaf_scope`;
/// all ancestors use the OS-ancestry policy. Reparse points and redirected
/// final paths are rejected at every level before any write.
fn verify_ancestor_chain(path: &Path, leaf_scope: DaclScope) -> Option<Vec<fs::File>> {
    use std::path::Component;

    if !path.is_absolute() {
        return None;
    }
    let components: Vec<Component<'_>> = path.components().collect();
    let mut current = PathBuf::new();
    let mut guards = Vec::new();
    for (index, component) in components.iter().enumerate() {
        current.push(component.as_os_str());
        match component {
            Component::Prefix(_) => continue,
            Component::RootDir | Component::Normal(_) => {}
            Component::CurDir | Component::ParentDir => return None,
        }
        let is_leaf = index + 1 == components.len();
        let scope = if is_leaf {
            leaf_scope
        } else {
            DaclScope::Ancestry
        };
        let Some(guard) = verify_trusted_directory(&current, scope) else {
            log::warn(format!(
                "Watchdog trusted-ancestry verification stopped at {} (scope: {:?}); descendant directories were not checked.",
                current.display(),
                scope
            ));
            return None;
        };
        guards.push(guard);
    }
    Some(guards)
}

/// True for BUILTIN\Administrators or NT AUTHORITY\SYSTEM, optionally also for
/// NT SERVICE\TrustedInstaller (owner of most OS install roots).
fn sid_is_admin_principal(sid: PSID, allow_trusted_installer: bool) -> bool {
    use windows_sys::Win32::Security::{
        CreateWellKnownSid, EqualSid, SECURITY_MAX_SID_SIZE, WinBuiltinAdministratorsSid,
        WinLocalSystemSid,
    };

    if sid.is_null() {
        return false;
    }
    for kind in [WinBuiltinAdministratorsSid, WinLocalSystemSid] {
        let mut buffer = [0u8; SECURITY_MAX_SID_SIZE as usize];
        let mut length = buffer.len() as u32;
        // SAFETY: `buffer` is SECURITY_MAX_SID_SIZE bytes and `length` is its
        // exact capacity; no domain SID is requested.
        if unsafe {
            CreateWellKnownSid(
                kind,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &raw mut length,
            )
        } == 0
        {
            continue;
        }
        // SAFETY: both SIDs are valid for the duration of the comparison.
        if unsafe { EqualSid(sid, buffer.as_mut_ptr().cast()) } != 0 {
            return true;
        }
    }
    allow_trusted_installer && sid_is_trusted_installer(sid)
}

/// Compares against NT SERVICE\TrustedInstaller (S-1-5-80-956008885-3418522649-
/// 1831038044-1853292631-2271478464) without requiring a windows-sys constant.
fn sid_is_trusted_installer(sid: PSID) -> bool {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
    use windows_sys::Win32::Security::EqualSid;

    let text =
        opentaskbar_core::wide("S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464");
    let mut trusted: PSID = std::ptr::null_mut();
    // SAFETY: `text` is NUL-terminated and `trusted` is a valid out-parameter.
    if unsafe { ConvertStringSidToSidW(text.as_ptr(), &raw mut trusted) } == 0 {
        return false;
    }
    // SAFETY: both SIDs are valid for the duration of the comparison.
    let equal = unsafe { EqualSid(sid, trusted) } != 0;
    // SAFETY: `trusted` came from ConvertStringSidToSidW and is freed once.
    unsafe {
        let _ = LocalFree(trusted);
    }
    equal
}

/// True when no non-administrator allow ACE grants a dangerous right. Deny,
/// audit and inherit-only ACEs are ignored: they cannot widen access to this
/// object.
///
/// The ACL is walked as a bounded byte slice. ACE headers, masks and SIDs are
/// validated against `AclSize` and copied into owned locals before use, so no
/// reference is ever created to an unvalidated raw pointer.
fn dacl_is_restrictive(dacl: *const ACL, scope: DaclScope) -> bool {
    use windows_sys::Win32::Security::{INHERIT_ONLY_ACE, SECURITY_MAX_SID_SIZE};

    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const ACCESS_ALLOWED_COMPOUND_ACE_TYPE: u8 = 4;
    const ACCESS_ALLOWED_OBJECT_ACE_TYPE: u8 = 5;
    const ACCESS_ALLOWED_CALLBACK_ACE_TYPE: u8 = 9;
    const ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE: u8 = 0x0B;
    const ACE_HEADER_SIZE: usize = 4;
    const ACE_MASK_OFFSET: usize = 4;
    const ACE_SID_OFFSET: usize = 8;

    /// Expands generic access bits to their file-object mappings before the
    /// dangerous-rights test, so `GENERIC_WRITE`/`GENERIC_ALL` cannot hide a
    /// concrete write or delete right.
    fn normalize_access_mask(mask: u32) -> u32 {
        const GENERIC_READ: u32 = 0x8000_0000;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const GENERIC_EXECUTE: u32 = 0x2000_0000;
        const GENERIC_ALL: u32 = 0x1000_0000;
        const FILE_GENERIC_READ: u32 = 0x0012_0089;
        const FILE_GENERIC_WRITE: u32 = 0x0012_0116;
        const FILE_GENERIC_EXECUTE: u32 = 0x0012_00A0;
        const FILE_ALL_ACCESS: u32 = 0x001F_01FF;

        let mut normalized = mask;
        if mask & GENERIC_READ != 0 {
            normalized |= FILE_GENERIC_READ;
        }
        if mask & GENERIC_WRITE != 0 {
            normalized |= FILE_GENERIC_WRITE;
        }
        if mask & GENERIC_EXECUTE != 0 {
            normalized |= FILE_GENERIC_EXECUTE;
        }
        if mask & GENERIC_ALL != 0 {
            normalized |= FILE_ALL_ACCESS;
        }
        normalized
    }

    /// Copies a SID out of a bounded ACE slice after validating its length.
    fn bounded_sid(bytes: &[u8]) -> Option<[u8; SECURITY_MAX_SID_SIZE as usize]> {
        let sub_authorities = usize::from(*bytes.get(1)?);
        let length = 8 + sub_authorities * 4;
        if length > bytes.len() || length > SECURITY_MAX_SID_SIZE as usize {
            return None;
        }
        let mut sid = [0u8; SECURITY_MAX_SID_SIZE as usize];
        sid[..length].copy_from_slice(&bytes[..length]);
        Some(sid)
    }

    if dacl.is_null() {
        // A null DACL grants everyone full control.
        return false;
    }
    // SAFETY: GetSecurityInfo returned a valid ACL; read_unaligned copies the
    // fixed header without creating a reference to caller-supplied memory.
    let header = unsafe { std::ptr::read_unaligned(dacl) };
    let acl_size = usize::from(header.AclSize);
    let ace_count = usize::from(header.AceCount);
    if acl_size < size_of::<ACL>() {
        return false;
    }
    // SAFETY: the ACL header we just read declares `acl_size` bytes for the
    // allocation returned by GetSecurityInfo.
    let acl = unsafe { std::slice::from_raw_parts(dacl.cast::<u8>(), acl_size) };
    let dangerous = scope.dangerous_rights();
    let mut offset = size_of::<ACL>();
    for _ in 0..ace_count {
        if offset + ACE_HEADER_SIZE > acl.len() {
            return false;
        }
        let ace_type = acl[offset];
        let ace_flags = acl[offset + 1];
        let ace_size = usize::from(u16::from_ne_bytes([acl[offset + 2], acl[offset + 3]]));
        if ace_size < ACE_HEADER_SIZE || offset + ace_size > acl.len() {
            return false;
        }
        let ace = &acl[offset..offset + ace_size];
        offset += ace_size;
        if ace_flags & (INHERIT_ONLY_ACE as u8) != 0 {
            continue;
        }
        match ace_type {
            ACCESS_ALLOWED_ACE_TYPE | ACCESS_ALLOWED_CALLBACK_ACE_TYPE => {
                // Conditional allow ACEs use the same mask/SID layout as a
                // regular allow ACE. WindowsApps intentionally has a
                // conditional BUILTIN\Users read/execute ACE
                // (Exists WIN://SYSAPPID); it is harmless for this check and
                // must not make every Store package fail trust verification.
            }
            ACCESS_ALLOWED_OBJECT_ACE_TYPE | ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE => {
                if ace.len() < ACE_SID_OFFSET {
                    return false;
                }
                let mask = normalize_access_mask(u32::from_ne_bytes([
                    ace[ACE_MASK_OFFSET],
                    ace[ACE_MASK_OFFSET + 1],
                    ace[ACE_MASK_OFFSET + 2],
                    ace[ACE_MASK_OFFSET + 3],
                ]));
                if mask & dangerous != 0 {
                    // Object ACE SID offset depends on optional GUIDs; fail
                    // closed rather than risk missing a broad grant.
                    return false;
                }
                continue;
            }
            ACCESS_ALLOWED_COMPOUND_ACE_TYPE => {
                // Allow-like ACE type we cannot fully evaluate: fail closed.
                return false;
            }
            // Deny/audit/alarm, label/resource-attribute/policy ACEs only:
            // these cannot widen access. Every other type is rejected above.
            1..=3 | 6..=8 | 10 | 12..=16 | 0x11..=0x15 => continue,
            _ => return false,
        }
        if ace.len() < ACE_SID_OFFSET {
            return false;
        }
        let mask = normalize_access_mask(u32::from_ne_bytes([
            ace[ACE_MASK_OFFSET],
            ace[ACE_MASK_OFFSET + 1],
            ace[ACE_MASK_OFFSET + 2],
            ace[ACE_MASK_OFFSET + 3],
        ]));
        if mask & dangerous == 0 {
            continue;
        }
        let Some(mut sid) = bounded_sid(&ace[ACE_SID_OFFSET..]) else {
            return false;
        };
        if !sid_is_admin_principal(sid.as_mut_ptr().cast(), scope.allows_trusted_installer()) {
            return false;
        }
    }
    true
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

    /// Resolves `%ProgramData%` through the shell known-folder API instead of
    /// trusting an environment variable.
    fn program_data_dir() -> Option<PathBuf> {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, SHGetKnownFolderPath};

        let mut raw: *mut u16 = std::ptr::null_mut();
        // SAFETY: the known-folder id is a static GUID, the token is null
        // (current user), and `raw` is a valid out-parameter.
        let status = unsafe {
            SHGetKnownFolderPath(&FOLDERID_ProgramData, 0, std::ptr::null_mut(), &raw mut raw)
        };
        if status < 0 || raw.is_null() {
            return None;
        }
        // SAFETY: a successful SHGetKnownFolderPath returns a NUL-terminated
        // UTF-16 string owned by the caller.
        let length = unsafe {
            let mut length = 0usize;
            while *raw.add(length) != 0 {
                length += 1;
            }
            length
        };
        // SAFETY: `length` counted the valid prefix above.
        let path = PathBuf::from(OsString::from_wide(unsafe {
            std::slice::from_raw_parts(raw, length)
        }));
        // SAFETY: `raw` came from SHGetKnownFolderPath and is freed once.
        unsafe {
            CoTaskMemFree(raw.cast());
        }
        Some(path)
    }

    /// Creates `dir` with the restrictive descriptor applied *at creation*.
    /// An existing directory is left untouched; handle verification decides
    /// whether it is trusted.
    fn create_admin_directory(dir: &Path) -> bool {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LocalFree};
        use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
        use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
        use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;

        let sddl = opentaskbar_core::wide("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FR;;;BU)");
        let mut descriptor: *mut c_void = std::ptr::null_mut();
        let mut descriptor_length = 0u32;
        // SAFETY: the SDDL is NUL-terminated, revision 1 is documented, and
        // the out-parameters are valid stack slots.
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
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: `wide` is NUL-terminated and the descriptor stays valid for
        // the duration of the call.
        let created = unsafe { CreateDirectoryW(wide.as_ptr(), &raw const attributes) };
        // SAFETY: GetLastError only reads thread-local state.
        let error = unsafe { GetLastError() };
        // SAFETY: `descriptor` came from Convert... and is freed exactly once.
        unsafe {
            let _ = LocalFree(descriptor);
        }
        created != 0 || error == ERROR_ALREADY_EXISTS
    }

    /// Builds `%ProgramData%\OpenTaskbar\Watchdog\OpenTaskbarWatchdog.exe` and
    /// verifies every component through held handles. Existing directories are
    /// never re-permissioned.
    fn trusted_program_data_watchdog() -> Option<(PathBuf, Vec<fs::File>)> {
        let program_data = program_data_dir()?;
        let root = program_data.join(opentaskbar_core::paths::APP_DATA_FOLDER_NAME);
        let dir = root.join("Watchdog");
        let Some(mut guards) = verify_ancestor_chain(&program_data, DaclScope::Ancestry) else {
            log::warn(format!(
                "ProgramData {} failed trusted-ancestry verification; watchdog launch is skipped.",
                program_data.display()
            ));
            return None;
        };
        for candidate in [&root, &dir] {
            if !create_admin_directory(candidate) {
                log::warn(format!(
                    "Could not create administrator-only watchdog directory {}; \
                     watchdog launch is skipped.",
                    candidate.display()
                ));
                return None;
            }
            let Some(guard) = verify_trusted_directory(candidate, DaclScope::Dedicated) else {
                log::warn(format!(
                    "Watchdog directory {} failed trusted-directory verification \
                     (non-reparse, Administrators/SYSTEM owner, restrictive DACL); \
                     watchdog launch is skipped.",
                    candidate.display()
                ));
                return None;
            };
            guards.push(guard);
        }
        Some((
            dir.join(opentaskbar_core::paths::WATCHDOG_FILE_NAME),
            guards,
        ))
    }

    /// Returns the executable path and held directory guards. Prefers a
    /// verified administrator-owned installation copy; the ProgramData copy is
    /// refreshed here after its ancestry and final paths have been verified.
    fn elevated_watchdog_location() -> Option<(PathBuf, Vec<fs::File>)> {
        if let Some(app) = app_dir_watchdog()
            && let Some(dir) = app.parent()
            && app_dir_watchdog_matches(&app)
            && let Some(guards) = verify_ancestor_chain(dir, DaclScope::Dedicated)
        {
            return Some((app, guards));
        }
        let (path, guards) = trusted_program_data_watchdog()?;
        // Only the ProgramData copy is ours to refresh; the installation copy
        // is used as-is after byte verification.
        refresh_watchdog_exe(&path);
        Some((path, guards))
    }

    let elevated = elevated_install();
    let (path, directory_guards) = if elevated {
        // Elevated (or unconfirmed) runs never use the user-writable local
        // path: every trusted directory in the ancestry is verified and held.
        elevated_watchdog_location()?
    } else {
        let data_dir = opentaskbar_core::paths::shared_app_data_dir();
        let data_path = opentaskbar_core::paths::watchdog_path();
        let path = select_watchdog_path(app_dir_watchdog(), data_path);
        if path == opentaskbar_core::paths::watchdog_path() {
            let _ = fs::create_dir_all(&data_dir);
            refresh_watchdog_exe(&path);
        }
        (path, Vec::new())
    };
    let expected_final = elevated.then_some(path.as_path());
    let handle = open_verified_image(&path, Some(WATCHDOG_BYTES), expected_final)?;
    Some(WatchdogImage {
        path,
        _handle: handle,
        _directory_guards: directory_guards,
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
    /// OS-reported package install root, used as the trust anchor instead of
    /// assuming a particular owner SID for package files.
    fn package_path() -> Option<PathBuf> {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentPackagePath(length: *mut u32, path: *mut u16) -> i32;
        }
        const ERROR_SUCCESS: i32 = 0;
        const ERROR_INSUFFICIENT_BUFFER: i32 = 122;

        let mut length = 0u32;
        // SAFETY: length query with a null output buffer; kernel32 writes the
        // required length only and never dereferences the null pointer.
        let probe = unsafe { GetCurrentPackagePath(&raw mut length, std::ptr::null_mut()) };
        if (probe != ERROR_SUCCESS && probe != ERROR_INSUFFICIENT_BUFFER)
            || length == 0
            || length > 32_768
        {
            return None;
        }
        let mut buffer = vec![0u16; length as usize];
        // SAFETY: `buffer` has exactly `length` code units as reported above.
        if unsafe { GetCurrentPackagePath(&raw mut length, buffer.as_mut_ptr()) } != ERROR_SUCCESS {
            return None;
        }
        let used = buffer
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(buffer.len());
        Some(PathBuf::from(OsString::from_wide(&buffer[..used])))
    }

    /// True when `path` is `anchor` or a descendant of it, using Windows’
    /// case-insensitive path semantics after `\\?\` normalization.
    fn path_is_under(path: &Path, anchor: &Path) -> bool {
        let path = normalize_nt_path(path)
            .to_string_lossy()
            .to_ascii_lowercase();
        let anchor = normalize_nt_path(anchor);
        let anchor = anchor
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        path == anchor
            || path
                .strip_prefix(&anchor)
                .is_some_and(|rest| rest.starts_with('\\'))
    }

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
    let Some(package) = package_path() else {
        log::warn(
            "Could not resolve the MSIX package path from package identity; \
             skipping watchdog launch in Store build.",
        );
        return None;
    };
    if !path_is_under(&path, &package) {
        log::warn(format!(
            "Packaged watchdog {} is outside the OS package path {}; \
             skipping watchdog launch in Store build.",
            path.display(),
            package.display()
        ));
        return None;
    }
    let Some(dir) = path.parent() else {
        log::warn("Could not resolve the MSIX package directory; skipping watchdog launch.");
        return None;
    };
    // Verify and hold every ancestor from the volume root to the package leaf.
    // The package leaf is trusted by OS package identity, not by owner SID.
    let Some(directory_guards) = verify_ancestor_chain(dir, DaclScope::Package) else {
        log::warn(format!(
            "MSIX package directory {} failed trusted-ancestry verification; \
             skipping watchdog launch in Store build.",
            dir.display()
        ));
        return None;
    };
    // No embedded PE to compare against in Store builds, but the handle still
    // rejects reparse points and junctioned parents (final-path match) and
    // blocks replacement until the child exists.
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
        _directory_guards: directory_guards,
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
fn heartbeat_loop(
    heartbeat: EventHandle,
    stop: HeartbeatStop,
    interval: Duration,
    ui_pulse: Option<Arc<AtomicBool>>,
) {
    let mut failures = 0u32;
    while !stop.is_stopped() {
        if ui_pulse
            .as_ref()
            .is_some_and(|pulse| !pulse.swap(false, Ordering::AcqRel))
        {
            if stop.wait_timeout(interval) {
                break;
            }
            continue;
        }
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
        if stop.wait_timeout(interval) {
            break;
        }
    }
}

fn spawn_heartbeat(
    heartbeat: EventHandle,
    stop: HeartbeatStop,
    interval: Duration,
    ui_pulse: Option<Arc<AtomicBool>>,
) -> Option<JoinHandle<()>> {
    thread::Builder::new()
        .name("opentaskbar-heartbeat".into())
        .spawn(move || heartbeat_loop(heartbeat, stop, interval, ui_pulse))
        .ok()
}

/// Stops the heartbeat before signalling clean exit, so no pulse can keep a
/// dock that has already restored Explorer's taskbar "alive".
fn stop_heartbeat_and_signal(state: &mut WatchdogState) -> bool {
    state.stop.request();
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
    state.stop.request();
    if let Some(thread) = state.pulse_thread.take() {
        let _ = thread.join();
    }
    if let Some(mut child) = state.child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Startup preparation of the watchdog image.
///
/// `begin_replacement` may only hide the native taskbar after `arm()` succeeded
/// (fail closed), and `arm()` used to materialize and verify
/// `OpenTaskbarWatchdog.exe` on that critical path. Materialization, byte
/// verification and the trusted-ancestry checks do not depend on a replacement
/// session, so they run on a worker as soon as the replacement decision is
/// known; `arm()` then only creates the events, spawns the child and starts the
/// pulse.
///
/// The prepared image keeps its handles (deny write/delete on the executable,
/// deny delete on every verified ancestor) until the child exists. Holding them
/// across the gap is what keeps "verified image" and "spawned child" TOCTOU-free
/// even though the two steps are now seconds apart.
struct Preparation {
    shared: Arc<PreparationShared>,
}

struct PreparationShared {
    slot: Mutex<PreparationSlot>,
    /// Notified whenever `slot.phase` leaves `Preparing`.
    settled: Condvar,
}

struct PreparationSlot {
    phase: PreparationPhase,
    /// Bumped by `cancel`; a worker whose generation is stale discards its
    /// result instead of publishing it after shutdown.
    generation: u64,
}

enum PreparationPhase {
    Idle,
    Preparing,
    Ready(WatchdogImage),
    Failed,
}

impl Preparation {
    fn new() -> Self {
        Self {
            shared: Arc::new(PreparationShared {
                slot: Mutex::new(PreparationSlot {
                    phase: PreparationPhase::Idle,
                    generation: 0,
                }),
                settled: Condvar::new(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PreparationSlot> {
        self.shared
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Starts the worker unless an image is already prepared, a preparation is
    /// already running, or the last attempt failed. Single-flight: repeated
    /// calls (second monitor, re-arm, another thread) never duplicate the work.
    fn start(&self, work: impl FnOnce() -> Option<WatchdogImage> + Send + 'static) {
        let generation = {
            let mut slot = self.lock();
            match slot.phase {
                PreparationPhase::Idle => {
                    slot.phase = PreparationPhase::Preparing;
                    slot.generation
                }
                _ => return,
            }
        };
        let shared = Arc::clone(&self.shared);
        let spawned = thread::Builder::new()
            .name("opentaskbar-watchdog-prep".into())
            .spawn(move || {
                // A panicking worker must not strand the phase at `Preparing`:
                // every later `take` would wait for a result that never comes.
                let prepared =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or(None);
                let mut slot = shared
                    .slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                slot.phase = if slot.generation == generation {
                    match prepared {
                        Some(image) => PreparationPhase::Ready(image),
                        None => PreparationPhase::Failed,
                    }
                } else {
                    // Cancelled while preparing: the image is dropped here.
                    PreparationPhase::Idle
                };
                drop(slot);
                shared.settled.notify_all();
            });
        if let Err(error) = spawned {
            log::warn(format!(
                "Could not start the watchdog preparation worker ({error}); \
                 arming will prepare the image synchronously."
            ));
            let mut slot = self.lock();
            if slot.generation == generation {
                slot.phase = PreparationPhase::Idle;
            }
            drop(slot);
            self.shared.settled.notify_all();
        }
    }

    /// Takes the prepared image, first joining an in-flight preparation
    /// instead of duplicating it. `None` when nothing was prepared, the
    /// preparation failed or it was cancelled; the caller then falls back to
    /// the synchronous path.
    fn take(&self) -> Option<WatchdogImage> {
        let mut slot = self.lock();
        loop {
            match std::mem::replace(&mut slot.phase, PreparationPhase::Idle) {
                PreparationPhase::Preparing => {
                    slot.phase = PreparationPhase::Preparing;
                    slot = self
                        .shared
                        .settled
                        .wait(slot)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
                PreparationPhase::Ready(image) => return Some(image),
                PreparationPhase::Failed | PreparationPhase::Idle => return None,
            }
        }
    }

    /// Drops a prepared image and makes an in-flight worker discard its
    /// result. Called on shutdown so no verified-image handle outlives the
    /// session that needed it.
    fn cancel(&self) {
        let mut slot = self.lock();
        slot.generation = slot.generation.wrapping_add(1);
        if matches!(
            &slot.phase,
            PreparationPhase::Ready(_) | PreparationPhase::Failed
        ) {
            slot.phase = PreparationPhase::Idle;
        }
        drop(slot);
        self.shared.settled.notify_all();
    }

    #[cfg(test)]
    fn wait_settled(&self) {
        let mut slot = self.lock();
        while matches!(&slot.phase, PreparationPhase::Preparing) {
            slot = self
                .shared
                .settled
                .wait(slot)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        drop(slot);
    }
}

/// Process-wide watchdog preparation; lazily initialized because
/// `Preparation` owns a heap allocation and cannot be built in a const.
static PREPARATION: OnceLock<Preparation> = OnceLock::new();

fn preparation() -> &'static Preparation {
    PREPARATION.get_or_init(Preparation::new)
}

/// Starts materializing and verifying the watchdog image on a worker.
///
/// Call once the taskbar-replacement decision is known. `arm()` joins this
/// work, so the fail-closed gate before hiding the native taskbar waits as
/// little as possible. Repeated calls are no-ops while a preparation is
/// running or complete.
pub fn prepare() {
    preparation().start(ensure_watchdog_exe);
}

/// Releases a prepared watchdog image on shutdown. A worker that is still
/// preparing discards its result when it finishes.
pub fn cancel_preparation() {
    if let Some(preparation) = PREPARATION.get() {
        preparation.cancel();
    }
}

/// Joins an in-flight preparation and takes its image. `None` when nothing was
/// prepared (or it failed/was cancelled): `arm` then prepares synchronously
/// exactly as before.
fn take_prepared_image() -> Option<WatchdogImage> {
    PREPARATION.get()?.take()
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
    // Join an in-flight startup preparation instead of repeating its work;
    // fall back to preparing synchronously when none was started (or it
    // failed/cancelled). The preparation worker never takes the watchdog slot
    // lock, so waiting here cannot deadlock.
    let Some(image) = take_prepared_image().or_else(ensure_watchdog_exe) else {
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
    let Some(final_exit) = create_event(&format!("{FINAL_EXIT_PREFIX}{pid}.{token}"), true) else {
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
            let stop = HeartbeatStop::default();
            let ui_pulse = Arc::new(AtomicBool::new(true));
            let Some(pulse_thread) = spawn_heartbeat(
                heartbeat.clone(),
                stop.clone(),
                HEARTBEAT_INTERVAL,
                Some(Arc::clone(&ui_pulse)),
            ) else {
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
                final_exit,
                _heartbeat: heartbeat,
                ui_pulse,
                stop,
                pulse_thread: Some(pulse_thread),
                child: Some(child),
            });
            log::info("Watchdog armed; heartbeat pulse active.");
        }
        Err(err) => log::warn(format!("Failed to start C watchdog: {err}")),
    }
}

/// Records a tick from the dock UI thread. The pulse worker never signals the
/// watchdog indefinitely on behalf of a blocked message loop.
pub fn heartbeat() {
    if let Ok(state) = WATCHDOG.lock()
        && let Some(state) = state.as_ref()
    {
        state.ui_pulse.store(true, Ordering::Release);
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
    notify_exit(false);
}

pub fn notify_final_exit() {
    notify_exit(true);
}

fn notify_exit(final_shutdown: bool) {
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
    if final_shutdown && !watchdog.final_exit.signal() {
        // Do not tell the watchdog to exit before the process if the final
        // handoff could not be delivered. It will recover on process exit.
        log::warn("Could not signal final shell recovery handoff.");
        *state = Some(watchdog);
        return;
    }
    if stop_heartbeat_and_signal(&mut watchdog) {
        log::info("Watchdog clean-exit signalled; heartbeat stopped.");
    }
}

#[cfg(test)]
#[path = "../tests/unit/watchdog_tests.rs"]
mod tests;
