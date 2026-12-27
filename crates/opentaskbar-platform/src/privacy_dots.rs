//! N9: camera / microphone privacy dots and quick power & capture actions.
//!
//! Privacy state comes from the Capability Access Manager consent store
//! (`HKCU\...\CapabilityAccessManager\ConsentStore\{webcam,microphone}`), the same data the
//! Windows privacy indicator uses. An app is using the device while its subkey has
//! `LastUsedTimeStart > 0` and `LastUsedTimeStop == 0`. Both packaged app subkeys and the
//! `NonPackaged` subtree are scanned.
//!
//! [`PrivacyProbe::poll`] makes zero registry calls while disabled and rescans at most every
//! 5 s on one lazily spawned single-flight worker thread, so the UI thread never blocks on
//! registry I/O; every opened `HKEY` is closed by an RAII guard. No notifications.
#![allow(clippy::borrow_as_ptr)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::case_sensitive_file_extension_comparisons,
    clippy::redundant_closure_for_method_calls
)]

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use opentaskbar_core::threads::WorkerSlot;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HWND};
use windows_sys::Win32::System::Power::SYSTEM_POWER_CAPABILITIES;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_QWORD, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetWindowThreadProcessId, SW_SHOWNORMAL,
};

use super::win32_helpers::wide;

/// Minimum time between two consent-store scans.
const SCAN_INTERVAL: Duration = Duration::from_secs(5);
/// `HKCU\...\ConsentStore\webcam`, hoisted out of the per-scan `format!`.
const WEBCAM_CONSENT_STORE: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam";
/// `HKCU\...\ConsentStore\microphone`, hoisted out of the per-scan `format!`.
const MICROPHONE_CONSENT_STORE: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
const NON_PACKAGED: &str = "NonPackaged";
/// Hard cap on subkeys visited per capability level (the store only grows with installs).
const MAX_SUBKEYS: u32 = 512;
const MAX_APP_NAME_CHARS: usize = 48;
/// The scanner only walks registry keys with fixed-size buffers, so its parked thread is safe
/// with a 256 KiB stack instead of the 1 MiB Windows reserves per thread by default.
const SCANNER_STACK_BYTES: usize = 256 * 1024;

#[link(name = "user32")]
unsafe extern "system" {
    fn LockWorkStation() -> i32;
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrivacyState {
    pub camera_active: bool,
    pub mic_active: bool,
    pub camera_app: Option<String>,
    pub mic_app: Option<String>,
}

impl PrivacyState {
    /// `bit 0` = microphone, `bit 1` = camera.
    pub fn bitmask(&self) -> u8 {
        u8::from(self.mic_active) | (u8::from(self.camera_active) << 1)
    }
}

/// Latest scan result shared with the background scanner.
#[derive(Debug, Default)]
struct Shared {
    /// Bumped (under the `latest` lock) whenever the probe is disabled, so a scan that was in
    /// flight at that moment cannot resurrect stale state.
    epoch: AtomicU64,
    /// Bumped (under the `latest` lock) whenever a finished scan is stored, so cached
    /// pollers can skip the deep clone of `latest` while the generation is unchanged.
    generation: AtomicU64,
    in_flight: AtomicBool,
    latest: Mutex<Option<PrivacyState>>,
}

impl Shared {
    fn latest(&self) -> MutexGuard<'_, Option<PrivacyState>> {
        // The slot always holds a whole value, so a poisoned lock is safe to reuse.
        self.latest.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Claims the single in-flight slot; `None` when a scan is already running.
    fn claim(self: &Arc<Self>) -> Option<Job> {
        self.in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        Some(Job {
            shared: Arc::clone(self),
            epoch: self.epoch.load(Ordering::Acquire),
        })
    }

    fn invalidate(&self) {
        let mut latest = self.latest();
        self.epoch.fetch_add(1, Ordering::AcqRel);
        *latest = None;
    }
}

/// One claimed scan. Dropping it (finished, panicked or never queued) releases the
/// single-flight slot.
struct Job {
    shared: Arc<Shared>,
    epoch: u64,
}

impl Job {
    fn run(self, scan: impl FnOnce() -> PrivacyState) {
        if let Ok(state) = catch_unwind(AssertUnwindSafe(scan)) {
            let mut latest = self.shared.latest();
            if self.shared.epoch.load(Ordering::Acquire) == self.epoch {
                *latest = Some(state);
            }
            // Inside the `latest` lock: a poller that observes this generation is
            // guaranteed to observe the store above it.
            self.shared.generation.fetch_add(1, Ordering::AcqRel);
            drop(latest);
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.shared.in_flight.store(false, Ordering::Release);
    }
}

enum ScanCommand {
    Run(Job),
    Shutdown,
}

/// Lazily started scanner worker; the slot keeps its join handle so teardown
/// can stop and join it instead of leaving it parked for the process.
static WORKER: OnceLock<Option<WorkerSlot<ScanCommand>>> = OnceLock::new();

fn worker() -> Option<&'static WorkerSlot<ScanCommand>> {
    WORKER
        .get_or_init(|| {
            let (tx, rx) = sync_channel::<ScanCommand>(1);
            let join = std::thread::Builder::new()
                .name("privacy-scan".to_owned())
                .stack_size(SCANNER_STACK_BYTES)
                .spawn(move || {
                    while let Ok(command) = rx.recv() {
                        match command {
                            ScanCommand::Run(job) => job.run(scan_consent_store),
                            ScanCommand::Shutdown => break,
                        }
                    }
                })
                .ok()?;
            Some(WorkerSlot::new(tx, join))
        })
        .as_ref()
}

/// Queues `job` on the lazily spawned scanner thread (blocked in `recv` between scans).
fn enqueue(job: Job) {
    // On failure the returned job is dropped, which frees the in-flight slot.
    if let Some(worker) = worker() {
        let _ = worker.sender().try_send(ScanCommand::Run(job));
    }
}

/// Stops and joins the scanner worker within `timeout`. Idempotent and a
/// no-op when it never started; a worker that does not exit in time is
/// detached instead of delaying shutdown.
pub fn shutdown_privacy_worker(timeout: Duration) -> bool {
    WORKER
        .get()
        .and_then(Option::as_ref)
        .is_none_or(|worker| worker.shutdown(ScanCommand::Shutdown, timeout))
}

#[derive(Debug, Default)]
pub struct PrivacyProbe {
    last_scan: Option<Instant>,
    state: PrivacyState,
    shared: Arc<Shared>,
    /// Generation of `shared.latest` already folded into `state`; gates the deep clone.
    seen_generation: u64,
}

impl PrivacyProbe {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current camera/microphone use. Disabled: returns the default state with no registry
    /// access and drops the cached app names. Enabled: returns the newest finished scan and
    /// kicks a background rescan when due; registry I/O never runs on the calling thread.
    pub fn poll(&mut self, enabled: bool) -> PrivacyState {
        self.poll_with(enabled, Instant::now(), enqueue)
    }

    fn poll_with(
        &mut self,
        enabled: bool,
        now: Instant,
        schedule: impl FnOnce(Job),
    ) -> PrivacyState {
        if !enabled {
            if self.last_scan.is_some() {
                self.shared.invalidate();
                *self = Self {
                    shared: Arc::clone(&self.shared),
                    ..Self::default()
                };
            }
            return PrivacyState::default();
        }
        let due = self
            .last_scan
            .is_none_or(|last| now.saturating_duration_since(last) >= SCAN_INTERVAL);
        if due {
            self.last_scan = Some(now);
            if let Some(job) = self.shared.claim() {
                schedule(job);
            }
        }
        // Generation gate: the shared slot is deep-cloned only when a finished scan
        // bumped it, not on every (400 ms) UI poll while the state is unchanged.
        let generation = self.shared.generation.load(Ordering::Acquire);
        if generation != self.seen_generation {
            let latest = self.shared.latest().clone();
            if let Some(state) = latest {
                self.state = state;
            }
            self.seen_generation = generation;
        }
        self.state.clone()
    }
}
/// Locks the workstation (same as Win+L).
pub fn lock_workstation() -> bool {
    // SAFETY: no arguments; returns nonzero on success.
    unsafe { LockWorkStation() != 0 }
}

/// Whether the PC can only sleep through Modern Standby (S0 low power idle).
fn sleeps_only_in_modern_standby(capabilities: &SYSTEM_POWER_CAPABILITIES) -> bool {
    capabilities.AoAc && !(capabilities.SystemS1 || capabilities.SystemS2 || capabilities.SystemS3)
}

/// Turns the display off, which is how a Modern Standby PC enters sleep.
fn turn_display_off() -> io::Result<()> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, SC_MONITORPOWER, WM_SYSCOMMAND,
    };
    const DISPLAY_OFF: isize = 2;
    /// Lets the click or key that chose Sleep end first; its release would wake the display.
    const INPUT_SETTLE: Duration = Duration::from_millis(500);

    std::thread::sleep(INPUT_SETTLE);
    let class = wide("STATIC");
    // SAFETY: the class name is NUL-terminated and the hidden window is created, used and
    // destroyed on this thread.
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        DefWindowProcW(hwnd, WM_SYSCOMMAND, SC_MONITORPOWER as usize, DISPLAY_OFF);
        DestroyWindow(hwnd);
    }
    Ok(())
}

/// Puts the system to sleep. Call on a worker thread: where Windows suspends the PC
/// directly, this returns only after resume.
pub fn sleep_system() -> io::Result<()> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Power::{GetPwrCapabilities, SetSuspendState};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // The shutdown privilege belongs to the process token. Serialize its temporary use so
    // repeated clicks cannot restore one another's privilege state.
    static SUSPEND: Mutex<()> = Mutex::new(());
    let Ok(_suspend) = SUSPEND.try_lock() else {
        return Err(io::ErrorKind::WouldBlock.into());
    };

    let mut capabilities = SYSTEM_POWER_CAPABILITIES::default();
    // SAFETY: capabilities is a writable output of the expected type.
    if unsafe { GetPwrCapabilities(&raw mut capabilities) }
        && sleeps_only_in_modern_standby(&capabilities)
    {
        // `SetSuspendState` fails on these PCs.
        return turn_display_off();
    }

    struct ProcessToken(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for ProcessToken {
        fn drop(&mut self) {
            // SAFETY: this token was opened by OpenProcessToken.
            unsafe { CloseHandle(self.0) };
        }
    }

    let mut token = std::ptr::null_mut();
    // SAFETY: the process pseudo-handle is valid and token is a writable output.
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &raw mut token,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let token = ProcessToken(token);
    let mut privilege = LUID_AND_ATTRIBUTES::default();
    // SAFETY: SE_SHUTDOWN_NAME is NUL-terminated and Luid is a writable output.
    if unsafe { LookupPrivilegeValueW(std::ptr::null(), SE_SHUTDOWN_NAME, &raw mut privilege.Luid) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    privilege.Attributes = SE_PRIVILEGE_ENABLED;
    let requested = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [privilege],
    };
    let mut previous = TOKEN_PRIVILEGES::default();
    let mut size = 0;
    // SAFETY: both TOKEN_PRIVILEGES buffers have space for the one requested privilege.
    let status = unsafe {
        AdjustTokenPrivileges(
            token.0,
            0,
            &raw const requested,
            size_of::<TOKEN_PRIVILEGES>() as u32,
            &raw mut previous,
            &raw mut size,
        );
        // Also reports a privilege that was not assigned although the call succeeded.
        GetLastError()
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    // SAFETY: requests suspend with wake events enabled and preserves Windows' power policy.
    let suspended = if unsafe { SetSuspendState(false, false, false) } {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    };
    // SAFETY: previous contains the original state of the privilege, if it changed.
    let restored = unsafe {
        AdjustTokenPrivileges(
            token.0,
            0,
            &raw const previous,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0;
    if !restored {
        opentaskbar_core::log::error("Could not restore the shutdown privilege after suspend");
    }
    suspended
}

/// Returns `true` when `hwnd` belongs to the Windows screen-capture **overlay**
/// host (`ScreenClippingHost.exe`).
///
/// The Snipping Tool / ScreenSketch application processes are deliberately not
/// matched here: after a capture they keep their editor window in the
/// foreground, and treating that ordinary window as an active capture overlay
/// leaves Dock menus, flyouts and island input stuck in capture mode. Their
/// overlays are still recognised by the topmost borderless fullscreen geometry
/// check in `opentaskbar_app::platform::win32::is_screen_capture_overlay_active`.
#[allow(clippy::not_unsafe_ptr_arg_deref)] // `HWND` is an opaque Win32 handle, not a Rust pointer.
pub fn is_screen_capture_window(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: Win32 writes to stack-owned PID/path buffers; the process handle
    // is closed once the image name has been queried.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        ok && std::path::Path::new(&String::from_utf16_lossy(&path[..len as usize]))
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("ScreenClippingHost.exe"))
    }
}

/// Opens the Windows screen-snip overlay (`ms-screenclip:`), falling back to Snipping Tool.
pub fn launch_windows_snipping() -> bool {
    // Allow the newly launched snipping overlay to take foreground even when invoked
    // from a WS_EX_NOACTIVATE dock click.
    // SAFETY: `ASFW_ANY` permits the next shell-launched process to claim foreground.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    shell_open("ms-screenclip:", None) || shell_open("SnippingTool.exe", Some("/clip"))
}

fn shell_open(target: &str, parameters: Option<&str>) -> bool {
    let verb = wide("open");
    let file = wide(target);
    let params = parameters.map(wide);
    // SAFETY: all strings are NUL-terminated and outlive the call.
    let instance = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute reports success with a value greater than 32.
    instance as isize > 32
}

/// Owned registry key closed on drop.
struct RegKey(HKEY);

impl RegKey {
    fn open(parent: HKEY, path: &str) -> Option<Self> {
        let path = wide(path);
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: `path` is NUL-terminated and `key` is a valid out pointer.
        let status = unsafe { RegOpenKeyExW(parent, path.as_ptr(), 0, KEY_READ, &mut key) };
        (status == ERROR_SUCCESS && !key.is_null()).then_some(Self(key))
    }

    /// Visits subkey names until `visit` returns `true` or the cap is reached.
    fn any_subkey(&self, mut visit: impl FnMut(&str) -> bool) -> bool {
        let mut buffer = [0u16; 256];
        for index in 0..MAX_SUBKEYS {
            let mut len = buffer.len() as u32;
            // SAFETY: `buffer` holds `len` UTF-16 units; unused out pointers are null.
            let status = unsafe {
                RegEnumKeyExW(
                    self.0,
                    index,
                    buffer.as_mut_ptr(),
                    &mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if status == ERROR_NO_MORE_ITEMS {
                break;
            }
            if status != ERROR_SUCCESS {
                // Name too long or a transient error: skip this entry.
                continue;
            }
            let len = (len as usize).min(buffer.len());
            let name = String::from_utf16_lossy(&buffer[..len]);
            if visit(&name) {
                return true;
            }
        }
        false
    }

    fn qword(&self, value: &str) -> u64 {
        let value = wide(value);
        let mut kind = 0u32;
        let mut data = 0u64;
        let mut size = std::mem::size_of::<u64>() as u32;
        // SAFETY: `data` is 8 writable bytes and `size` says so.
        let status = unsafe {
            RegQueryValueExW(
                self.0,
                value.as_ptr(),
                std::ptr::null(),
                &mut kind,
                (&raw mut data).cast::<u8>(),
                &mut size,
            )
        };
        if status == ERROR_SUCCESS && kind == REG_QWORD && size == 8 {
            data
        } else {
            0
        }
    }
}

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: the key was opened by `RegOpenKeyExW` and is closed exactly once.
        unsafe { RegCloseKey(self.0) };
    }
}

fn is_active(start: u64, stop: u64) -> bool {
    start > 0 && stop == 0
}

fn subkey_active(parent: &RegKey, name: &str) -> bool {
    RegKey::open(parent.0, name).is_some_and(|key| {
        is_active(
            key.qword("LastUsedTimeStart"),
            key.qword("LastUsedTimeStop"),
        )
    })
}

/// First app currently using the capability at `path` (a hoisted consent-store subkey).
fn active_app(path: &str) -> Option<String> {
    let root = RegKey::open(HKEY_CURRENT_USER, path)?;
    let mut found: Option<String> = None;
    root.any_subkey(|name| {
        if name.eq_ignore_ascii_case(NON_PACKAGED) {
            if let Some(non_packaged) = RegKey::open(root.0, NON_PACKAGED) {
                non_packaged.any_subkey(|exe| {
                    let hit = subkey_active(&non_packaged, exe);
                    if hit {
                        found = Some(friendly_app_name(exe));
                    }
                    hit
                });
            }
            found.is_some()
        } else {
            let hit = subkey_active(&root, name);
            if hit {
                found = Some(friendly_app_name(name));
            }
            hit
        }
    });
    found
}

fn scan_consent_store() -> PrivacyState {
    let camera_app = active_app(WEBCAM_CONSENT_STORE);
    let mic_app = active_app(MICROPHONE_CONSENT_STORE);
    PrivacyState {
        camera_active: camera_app.is_some(),
        mic_active: mic_app.is_some(),
        camera_app: camera_app.filter(|name| !name.is_empty()),
        mic_app: mic_app.filter(|name| !name.is_empty()),
    }
}

/// Consent-store subkey -> short display name.
///
/// - `C:#Program Files#Zoom#bin#Zoom.exe` -> `Zoom`
/// - `Microsoft.WindowsCamera_8wekyb3d8bbwe` -> `WindowsCamera`
fn friendly_app_name(key: &str) -> String {
    let key = key.trim();
    let name = if key.contains('#') || key.contains('\\') {
        let file = key.rsplit(['#', '\\', '/']).next().unwrap_or(key);
        let lower = file.to_ascii_lowercase();
        if lower.ends_with(".exe") {
            &file[..file.len() - 4]
        } else {
            file
        }
    } else {
        // Package family name: `Name_PublisherId`; package names never contain `_`.
        let package = key.split('_').next().unwrap_or(key);
        package
            .rsplit('.')
            .find(|segment| !segment.is_empty())
            .unwrap_or(package)
    };
    let name = name.trim();
    if name.chars().count() <= MAX_APP_NAME_CHARS {
        name.to_owned()
    } else {
        let mut out: String = name.chars().take(MAX_APP_NAME_CHARS - 1).collect();
        out.push('\u{2026}');
        out
    }
}

#[cfg(test)]
#[path = "../tests/unit/privacy_dots_tests.rs"]
mod tests;
