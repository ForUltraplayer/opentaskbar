//! Persistent crash-loop guard for live composition glass.
//!
//! Windows keeps a window's composition visual tree across compositor (`dwm.exe`)
//! restarts and hands the same tree to every new compositor process. If a glass
//! look triggers a compositor crash or hard-reboot black screen, restarting with
//! the same saved setting repeats the failure until the process stops attaching
//! live glass.
//!
//! This module writes a synced trial marker before live glass first attaches for
//! a given `(app_version, look_hash)`. If the process disappears during the trial
//! window, if the marker cannot be parsed, or if `dwm.exe` restarts while live
//! glass is attached, live glass is held off and surfaces fall back to plain
//! rendering until the user changes appearance or upgrades OpenTaskbar.
//!
//! A frozen compositor keeps its process id, so a trial only passes once the
//! compositor presents a frame. Signing out or shutting down during a trial never
//! counts as a pass either: a black screen is usually left through the power button.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use opentaskbar_core::settings::{AppTheme, DockSettings};

const GUARD_FILE_NAME: &str = "glass-guard.json";
const TRIAL_DURATION: Duration = Duration::from_secs(20);
/// How long the compositor may take to present the frame that ends a trial before
/// a session end counts it as frozen.
const FROZEN_AFTER: Duration = Duration::from_secs(5);
/// Session ends inside the trial window, in a row, that pause the look.
const MAX_CUT_TRIALS: u32 = 2;
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Persisted state shared across launches under `%LOCALAPPDATA%\OpenTaskbar\glass-guard.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct GuardRecord {
    version: String,
    look_hash: u64,
    trial_active: bool,
    held: bool,
    dwm_pid: u32,
    /// Trials in a row that a sign-out or shutdown cut short.
    cut_trials: u32,
}

impl GuardRecord {
    fn matches_look(&self, look_hash: u64) -> bool {
        if self.look_hash == look_hash {
            return true;
        }
        // Old records cannot identify the theme or Smart Glass mode. Carry
        // their crash evidence forward, but require a fresh trial for a pass.
        (self.held || self.trial_active || self.cut_trials != 0)
            && [AppTheme::System, AppTheme::Dark, AppTheme::Light]
                .into_iter()
                .any(|theme| {
                    [false, true]
                        .into_iter()
                        .any(|smart| with_glass_modes(self.look_hash, smart, theme) == look_hash)
                })
    }

    // The DWM window may be unavailable at attach time. Keep the first known
    // PID even if a later lookup fails, so a restart is still detectable.
    fn remember_dwm_pid(&mut self, pid: u32) {
        if self.dwm_pid == 0 && pid != 0 {
            self.dwm_pid = pid;
        }
    }

    fn from_json(raw: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(raw).ok()?;
        let obj = value.as_object()?;
        let version = obj.get("version")?.as_str()?.to_owned();
        let look_hash = obj.get("look_hash")?.as_u64()?;
        let trial_active = obj.get("trial_active")?.as_bool()?;
        let held = obj.get("held")?.as_bool()?;
        let dwm_pid = u32::try_from(obj.get("dwm_pid")?.as_u64()?).ok()?;
        // Absent in files written before this field existed.
        let cut_trials = match obj.get("cut_trials") {
            Some(value) => u32::try_from(value.as_u64()?).ok()?,
            None => 0,
        };
        Some(Self {
            version,
            look_hash,
            trial_active,
            held,
            dwm_pid,
            cut_trials,
        })
    }

    fn to_json_bytes(&self) -> Vec<u8> {
        serde_json::json!({
            "version": self.version,
            "look_hash": self.look_hash,
            "trial_active": self.trial_active,
            "held": self.held,
            "dwm_pid": self.dwm_pid,
            "cut_trials": self.cut_trials,
        })
        .to_string()
        .into_bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartupDecision {
    Allow,
    HoldCorrupt,
    HoldInterruptedTrial,
    HoldExisting,
}

fn evaluate_startup(
    existing: Option<&Result<GuardRecord, ()>>,
    version: &str,
    look_hash: u64,
) -> StartupDecision {
    match existing {
        None => StartupDecision::Allow,
        Some(Err(())) => StartupDecision::HoldCorrupt,
        Some(Ok(record)) => {
            if record.version != version || !record.matches_look(look_hash) {
                StartupDecision::Allow
            } else if record.held {
                StartupDecision::HoldExisting
            } else if record.trial_active || record.cut_trials >= MAX_CUT_TRIALS {
                StartupDecision::HoldInterruptedTrial
            } else {
                StartupDecision::Allow
            }
        }
    }
}

fn is_dwm_restart(before: u32, now: u32) -> bool {
    before != 0 && now != 0 && before != now
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PollDecision {
    Continue,
    Prove,
    StopGlass,
}

fn evaluate_poll(
    record: &mut GuardRecord,
    trial_started: Option<Instant>,
    now: Instant,
    current_dwm_pid: u32,
) -> PollDecision {
    record.remember_dwm_pid(current_dwm_pid);
    if is_dwm_restart(record.dwm_pid, current_dwm_pid) {
        return PollDecision::StopGlass;
    }
    if record.trial_active
        && trial_started.is_some_and(|start| now.saturating_duration_since(start) >= TRIAL_DURATION)
    {
        return PollDecision::Prove;
    }
    PollDecision::Continue
}

/// What a sign-out or shutdown during an unfinished trial says about the look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionEndDecision {
    /// Nothing learned: the next start runs a fresh trial.
    Forget,
    /// The session ended inside the trial window; suspicious when it repeats.
    CountCutTrial,
    /// The compositor stopped presenting frames.
    Hold,
}

/// `frame_wait` is how long the closing frame of the trial has been awaited, `None`
/// while it was not requested yet.
fn evaluate_session_end(
    trial_elapsed: Duration,
    frame_wait: Option<Duration>,
) -> SessionEndDecision {
    match frame_wait {
        Some(wait) if wait >= FROZEN_AFTER => SessionEndDecision::Hold,
        None if trial_elapsed < TRIAL_DURATION => SessionEndDecision::CountCutTrial,
        _ => SessionEndDecision::Forget,
    }
}

/// One wait for a presented compositor frame. It runs on its own short-lived
/// thread because the wait never returns while the compositor is frozen.
#[derive(Clone)]
struct FrameProbe {
    started: Instant,
    /// Unset only while the worker is blocked. A failed wait is inconclusive.
    presented: Arc<OnceLock<bool>>,
}

impl FrameProbe {
    fn pending() -> Self {
        Self {
            started: Instant::now(),
            presented: Arc::new(OnceLock::new()),
        }
    }

    fn start() -> Self {
        let probe = Self::pending();
        let worker = probe.clone();
        let spawned = std::thread::Builder::new()
            .name("otb-glass-probe".to_owned())
            .spawn(move || worker.finish(Some(wait_for_compositor_frame())));
        if let Err(err) = spawned {
            probe.finish(None);
            opentaskbar_core::log::warn(format!("Glass frame probe could not start: {err}"));
        }
        probe
    }

    fn finish(&self, hr: Option<i32>) {
        // Only S_OK confirms presentation. A missing worker has no HRESULT.
        let _ = self.presented.set(hr == Some(0));
    }

    fn presented(&self) -> bool {
        self.presented.get() == Some(&true)
    }

    /// Only a wait that is still outstanding can indicate a freeze at sign-out.
    fn waited(&self) -> Duration {
        if self.presented.get().is_some() {
            Duration::ZERO
        } else {
            self.started.elapsed()
        }
    }
}

fn hash_byte(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
}

fn with_glass_modes(hash: u64, smart: bool, theme: AppTheme) -> u64 {
    // Start with a byte that cannot occur in the preceding UTF-8 preset name.
    let hash = hash_byte(hash, if smart { 0xff } else { 0xfe });
    let mode = match theme {
        AppTheme::Dark => b'D',
        AppTheme::Light => b'L',
        AppTheme::System | AppTheme::Unknown => b'S',
    };
    hash_byte(hash, mode)
}

/// Deterministic FNV-1a hash of the settings fields that govern live glass/backdrop trees.
/// Unrelated edits (pins, clock format, widget layout) keep the same hash so a held
/// crashing look stays paused across unrelated settings reloads.
pub fn look_hash(settings: &DockSettings) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let feed = |h: &mut u64, bytes: &[u8]| {
        for &byte in bytes {
            *h = hash_byte(*h, byte);
        }
    };
    let feed_f64 = |h: &mut u64, value: f64| {
        let quantized = if value.is_finite() {
            (value * 1000.0).round() as i64
        } else {
            i64::MIN
        };
        feed(h, &quantized.to_le_bytes());
    };
    feed(
        &mut hash,
        format!("{:?}", settings.dock_background).as_bytes(),
    );
    feed(
        &mut hash,
        format!("{:?}", settings.dock_glass_material).as_bytes(),
    );
    feed_f64(&mut hash, settings.dock_opacity);
    feed_f64(&mut hash, settings.glass_blur_sigma);
    feed_f64(&mut hash, settings.glass_saturation);
    feed_f64(&mut hash, settings.glass_readability);
    feed(
        &mut hash,
        format!("{:?}", settings.glass_rim_style).as_bytes(),
    );
    feed(
        &mut hash,
        format!("{:?}", settings.dynamic_island_background).as_bytes(),
    );
    feed(
        &mut hash,
        format!("{:?}", settings.menu_background).as_bytes(),
    );
    feed(
        &mut hash,
        format!("{:?}", settings.widget_background).as_bytes(),
    );
    if let Some(preset) = settings.active_shell_preset.as_deref() {
        feed(&mut hash, preset.as_bytes());
    }
    with_glass_modes(hash, settings.smart_glass, settings.theme)
}

fn read_record(path: &Path) -> Option<Result<GuardRecord, ()>> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => return Some(Err(())),
    };
    Some(GuardRecord::from_json(&raw).ok_or(()))
}

fn write_record_synced(path: &Path, record: &GuardRecord) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension("json.tmp");
    let bytes = record.to_json_bytes();
    let mut file = File::create(&tmp_path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp_path, path)
}

fn remove_record(path: &Path) {
    let _ = fs::remove_file(path);
}

#[cfg(windows)]
fn compositor_pid() -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

    let mut pid = 0_u32;
    // SAFETY: `FindWindowW` takes a static wide string and `GetWindowThreadProcessId`
    // safely returns 0 when the handle is null.
    unsafe {
        let hwnd = FindWindowW(windows_sys::core::w!("Dwm"), std::ptr::null());
        if !hwnd.is_null() {
            GetWindowThreadProcessId(hwnd, &raw mut pid);
        }
    }
    pid
}

#[cfg(not(windows))]
fn compositor_pid() -> u32 {
    0
}

/// Returns after the next presented frame, or at once when the compositor reports
/// an error. The caller needs the HRESULT to tell these apart.
#[cfg(windows)]
fn wait_for_compositor_frame() -> i32 {
    // SAFETY: `DwmFlush` takes no arguments and only blocks the calling thread.
    unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() }
}

#[cfg(not(windows))]
fn wait_for_compositor_frame() -> i32 {
    0
}

struct GuardState {
    path: PathBuf,
    safe_mode: bool,
    record: GuardRecord,
    live_attached: bool,
    proven_this_session: bool,
    trial_started: Option<Instant>,
    /// Requested once the trial time is over; the trial passes when it presents.
    frame_probe: Option<FrameProbe>,
}

static GUARD: OnceLock<Mutex<GuardState>> = OnceLock::new();

// Config updates also run on theme animation frames. Only the first enabled
// host after a look change needs to enter the guard and arm the new trial.
static REARM_ON_REUSE: AtomicBool = AtomicBool::new(false);

/// Initializes the process-wide guard once at startup before any glass surface
/// or GPU device is created. Safe Mode disables live glass without modifying
/// the persisted guard file.
pub fn init(look_hash: u64, safe_mode: bool) {
    let path = opentaskbar_core::paths::shared_app_data_dir().join(GUARD_FILE_NAME);
    init_at(path, APP_VERSION.to_owned(), look_hash, safe_mode);
}

fn init_at(path: PathBuf, version: String, look_hash: u64, safe_mode: bool) {
    let state = GUARD.get_or_init(|| {
        if safe_mode {
            crate::spatial_glass::set_glass_disabled(true);
            opentaskbar_core::log::info(
                "Safe Mode: live glass and backdrop effects are disabled for this session.",
            );
            return Mutex::new(GuardState {
                path,
                safe_mode: true,
                record: GuardRecord {
                    version,
                    look_hash,
                    trial_active: false,
                    held: false,
                    dwm_pid: 0,
                    cut_trials: 0,
                },
                live_attached: false,
                proven_this_session: false,
                trial_started: None,
                frame_probe: None,
            });
        }

        let existing = read_record(&path);
        let decision = evaluate_startup(existing.as_ref(), &version, look_hash);
        let mut record = GuardRecord {
            version,
            look_hash,
            trial_active: false,
            held: false,
            dwm_pid: 0,
            cut_trials: 0,
        };
        let mut proven_this_session = false;

        match decision {
            StartupDecision::Allow => {
                crate::spatial_glass::set_glass_disabled(false);
                if let Some(Ok(prev)) = existing
                    && prev.version == record.version
                    && prev.matches_look(record.look_hash)
                    && !prev.trial_active
                    && !prev.held
                {
                    record.cut_trials = prev.cut_trials;
                    proven_this_session = prev.cut_trials == 0;
                }
            }
            StartupDecision::HoldCorrupt => {
                record.held = true;
                crate::spatial_glass::set_glass_disabled(true);
                let _ = write_record_synced(&path, &record);
                opentaskbar_core::log::warn(
                    "Live glass paused: glass-guard.json could not be read. Change appearance in Settings or remove glass-guard.json to retry.",
                );
            }
            StartupDecision::HoldInterruptedTrial => {
                record.held = true;
                crate::spatial_glass::set_glass_disabled(true);
                if let Err(err) = write_record_synced(&path, &record) {
                    opentaskbar_core::log::warn(format!(
                        "glass-guard.json could not be updated after interrupted trial: {err}"
                    ));
                }
                opentaskbar_core::log::warn(
                    "Live glass paused after the previous launch ended during its glass trial. Surfaces are rendered plain until appearance changes or OpenTaskbar is updated.",
                );
            }
            StartupDecision::HoldExisting => {
                record.held = true;
                crate::spatial_glass::set_glass_disabled(true);
                opentaskbar_core::log::warn(
                    "Live glass remains paused after a previous crash or compositor restart for this appearance. Change appearance in Settings or update OpenTaskbar to retry.",
                );
            }
        }

        Mutex::new(GuardState {
            path,
            safe_mode: false,
            record,
            live_attached: false,
            proven_this_session,
            trial_started: None,
            frame_probe: None,
        })
    });
    let _ = state;
}

pub(crate) fn on_host_reuse(enabled: bool) {
    if enabled && REARM_ON_REUSE.load(Ordering::Acquire) {
        begin_trial();
    }
}

/// Flushes a trial marker before live glass attaches so a compositor crash or
/// hard reboot during the first frames breaks the loop on the next start.
/// Marks the start of a live-glass trial. Returns `false` (and leaves the
/// trial inactive) when a fresh trial marker cannot be durably persisted, so
/// callers fail safe instead of attaching unguarded glass.
/// Returns `true` when [`init`] was not called (tests and helper processes).
pub(crate) fn begin_trial() -> bool {
    let Some(mutex) = GUARD.get() else {
        return true;
    };
    let mut state = mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.safe_mode || state.record.held {
        return false;
    }
    state.record.remember_dwm_pid(compositor_pid());
    if state.proven_this_session || state.record.trial_active {
        state.live_attached = true;
        return true;
    }
    state.record.trial_active = true;
    state.trial_started = Some(Instant::now());
    let result = write_record_synced(&state.path, &state.record);
    if let Err(err) = result {
        state.record.trial_active = false;
        state.trial_started = None;
        state.live_attached = false;
        drop(state);
        opentaskbar_core::log::warn(format!(
            "glass-guard.json trial marker could not be saved; suppressing live glass: {err}"
        ));
        return false;
    }
    state.live_attached = true;
    drop(state);
    // Clear the flag under the lock so we cannot lose a newer look change.
    REARM_ON_REUSE.store(false, Ordering::Release);
    true
}

/// Polls the guard on the existing dock timer (no background polling thread).
/// Returns `true` when a compositor restart was detected and live glass has
/// just been disabled for the current appearance.
pub fn poll() -> bool {
    let Some(mutex) = GUARD.get() else {
        return false;
    };
    let mut state = mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.safe_mode || state.record.held || !state.live_attached {
        return false;
    }
    let trial_started = state.trial_started;
    let decision = evaluate_poll(
        &mut state.record,
        trial_started,
        Instant::now(),
        compositor_pid(),
    );
    match decision {
        PollDecision::Continue => false,
        PollDecision::Prove => {
            if !state
                .frame_probe
                .get_or_insert_with(FrameProbe::start)
                .presented()
            {
                return false;
            }
            state.frame_probe = None;
            state.record.cut_trials = 0;
            state.record.trial_active = false;
            state.proven_this_session = true;
            state.trial_started = None;
            if let Err(err) = write_record_synced(&state.path, &state.record) {
                opentaskbar_core::log::warn(format!(
                    "glass-guard.json could not record proven glass state: {err}"
                ));
            }
            false
        }
        PollDecision::StopGlass => {
            state.record.trial_active = false;
            state.record.held = true;
            state.live_attached = false;
            state.proven_this_session = false;
            state.trial_started = None;
            state.frame_probe = None;
            crate::spatial_glass::set_glass_disabled(true);
            if let Err(err) = write_record_synced(&state.path, &state.record) {
                opentaskbar_core::log::warn(format!(
                    "glass-guard.json could not record compositor restart hold: {err}"
                ));
            }
            drop(state);
            opentaskbar_core::log::warn(
                "Compositor restart detected while live glass was active; disabling live glass for this appearance to prevent a crash loop.",
            );
            true
        }
    }
}

/// Updates the tracked appearance hash after a settings reload. Switching to a
/// different appearance clears any hold from the previous crashing look and
/// protects the new look with a fresh trial window.
pub fn update_look(look_hash: u64) {
    let Some(mutex) = GUARD.get() else {
        return;
    };
    let mut state = mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.safe_mode || state.record.look_hash == look_hash {
        return;
    }
    state.record = GuardRecord {
        version: APP_VERSION.to_owned(),
        look_hash,
        trial_active: false,
        held: false,
        dwm_pid: 0,
        cut_trials: 0,
    };
    state.live_attached = false;
    state.proven_this_session = false;
    state.trial_started = None;
    state.frame_probe = None;
    remove_record(&state.path);
    REARM_ON_REUSE.store(true, Ordering::Release);
    drop(state);
    crate::spatial_glass::set_glass_disabled(false);
    opentaskbar_core::log::info(
        "Appearance changed; clearing any previous live glass hold and arming a fresh trial.",
    );
}

/// Settles an unfinished trial when the user signs out or shuts the PC down. Must
/// run before [`shutdown`], which then has nothing left to do.
pub fn session_ending() {
    let Some(mutex) = GUARD.get() else {
        return;
    };
    let mut state = mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.safe_mode || state.record.held || !state.record.trial_active {
        return;
    }
    let decision = if is_dwm_restart(state.record.dwm_pid, compositor_pid()) {
        SessionEndDecision::Hold
    } else {
        evaluate_session_end(
            state
                .trial_started
                .map_or(Duration::ZERO, |start| start.elapsed()),
            state.frame_probe.as_ref().map(FrameProbe::waited),
        )
    };
    state.record.trial_active = false;
    state.live_attached = false;
    state.trial_started = None;
    state.frame_probe = None;
    match decision {
        SessionEndDecision::Forget => {
            remove_record(&state.path);
            return;
        }
        SessionEndDecision::CountCutTrial => {
            state.record.cut_trials = state.record.cut_trials.saturating_add(1);
        }
        SessionEndDecision::Hold => state.record.held = true,
    }
    let _ = write_record_synced(&state.path, &state.record);
}

/// Check for a restart since the last poll, even after the trial passed.
/// A normal exit clears only an unfinished trial so it can run again.
pub fn shutdown() {
    shutdown_with_pid(compositor_pid);
}

fn shutdown_with_pid(read_pid: impl FnOnce() -> u32) {
    let Some(mutex) = GUARD.get() else {
        return;
    };
    let mut state = mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.safe_mode || state.record.held || !state.live_attached {
        return;
    }
    state.live_attached = false;
    if is_dwm_restart(state.record.dwm_pid, read_pid()) {
        state.record.trial_active = false;
        state.record.held = true;
        if let Err(err) = write_record_synced(&state.path, &state.record) {
            opentaskbar_core::log::warn(format!(
                "glass-guard.json could not record compositor restart at shutdown: {err}"
            ));
        }
        return;
    }
    if !state.record.trial_active {
        return;
    }
    state.record.trial_active = false;
    state.trial_started = None;
    state.frame_probe = None;
    remove_record(&state.path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::{DockGlassMaterial, SurfaceBackground};

    #[test]
    fn startup_holds_only_matching_interrupted_or_held_or_corrupt_records() {
        let interrupted = GuardRecord {
            version: "0.3.8-stable".to_owned(),
            look_hash: 42,
            trial_active: true,
            held: false,
            dwm_pid: 100,
            cut_trials: 0,
        };
        let held = GuardRecord {
            trial_active: false,
            held: true,
            ..interrupted.clone()
        };
        let proven = GuardRecord {
            trial_active: false,
            held: false,
            ..interrupted.clone()
        };

        let interrupted_res = Ok(interrupted);
        let held_res = Ok(held);
        let proven_res = Ok(proven);
        let err_res: Result<GuardRecord, ()> = Err(());

        assert_eq!(
            evaluate_startup(None, "0.3.8-stable", 42),
            StartupDecision::Allow
        );
        assert_eq!(
            evaluate_startup(Some(&err_res), "0.3.8-stable", 42),
            StartupDecision::HoldCorrupt
        );
        assert_eq!(
            evaluate_startup(Some(&interrupted_res), "0.3.8-stable", 42),
            StartupDecision::HoldInterruptedTrial
        );
        assert_eq!(
            evaluate_startup(Some(&held_res), "0.3.8-stable", 42),
            StartupDecision::HoldExisting
        );
        assert_eq!(
            evaluate_startup(Some(&proven_res), "0.3.8-stable", 42),
            StartupDecision::Allow
        );
        // Upgrading version or switching appearance clears the previous hold.
        assert_eq!(
            evaluate_startup(Some(&interrupted_res), "0.3.9-stable", 42),
            StartupDecision::Allow
        );
        assert_eq!(
            evaluate_startup(Some(&interrupted_res), "0.3.8-stable", 99),
            StartupDecision::Allow
        );
    }

    #[test]
    fn poll_stops_glass_on_compositor_restart_and_proves_after_trial() {
        let mut record = GuardRecord {
            version: "0.3.8-stable".to_owned(),
            look_hash: 7,
            trial_active: true,
            held: false,
            dwm_pid: 500,
            cut_trials: 0,
        };
        let start = Instant::now();
        assert_eq!(
            evaluate_poll(
                &mut record,
                Some(start),
                start + Duration::from_secs(5),
                500
            ),
            PollDecision::Continue
        );
        assert_eq!(
            evaluate_poll(
                &mut record,
                Some(start),
                start + Duration::from_secs(5),
                999
            ),
            PollDecision::StopGlass
        );
        assert_eq!(
            evaluate_poll(&mut record, Some(start), start + TRIAL_DURATION, 500),
            PollDecision::Prove
        );
        // Zero PIDs mean compositor unknown and must not false-trigger.
        assert_eq!(
            evaluate_poll(&mut record, Some(start), start + Duration::from_secs(5), 0),
            PollDecision::Continue
        );
    }

    #[test]
    fn poll_detects_restart_when_the_initial_compositor_pid_was_unknown() {
        let start = Instant::now();
        for trial_active in [true, false] {
            let mut record = GuardRecord {
                version: APP_VERSION.to_owned(),
                look_hash: 7,
                trial_active,
                held: false,
                dwm_pid: 0,
                cut_trials: 0,
            };
            let mut poll = |elapsed, pid| {
                evaluate_poll(
                    &mut record,
                    trial_active.then_some(start),
                    start + elapsed,
                    pid,
                )
            };
            assert_eq!(poll(Duration::from_secs(2), 0), PollDecision::Continue);
            assert_eq!(poll(Duration::from_secs(4), 123), PollDecision::Continue);
            assert_eq!(poll(Duration::from_secs(6), 0), PollDecision::Continue);
            assert_eq!(poll(TRIAL_DURATION, 456), PollDecision::StopGlass);
        }
    }

    #[test]
    fn repeated_session_ends_inside_the_trial_pause_the_look() {
        let cut = |cut_trials| {
            Ok(GuardRecord {
                version: APP_VERSION.to_owned(),
                look_hash: 7,
                trial_active: false,
                held: false,
                dwm_pid: 500,
                cut_trials,
            })
        };
        assert_eq!(
            evaluate_startup(Some(&cut(1)), APP_VERSION, 7),
            StartupDecision::Allow
        );
        assert_eq!(
            evaluate_startup(Some(&cut(MAX_CUT_TRIALS)), APP_VERSION, 7),
            StartupDecision::HoldInterruptedTrial
        );
        assert_eq!(
            evaluate_startup(Some(&cut(MAX_CUT_TRIALS)), APP_VERSION, 8),
            StartupDecision::Allow
        );
    }

    #[test]
    fn failed_probe_neither_proves_the_look_nor_counts_as_a_frozen_frame() {
        for (hr, presented) in [(Some(0), true), (Some(-1), false), (None, false)] {
            let mut probe = FrameProbe::pending();
            probe.started -= FROZEN_AFTER;
            assert!(!probe.presented());
            assert_eq!(
                evaluate_session_end(TRIAL_DURATION, Some(probe.waited())),
                SessionEndDecision::Hold
            );

            probe.clone().finish(hr);
            assert_eq!(probe.presented(), presented);
            assert_eq!(
                evaluate_session_end(TRIAL_DURATION, Some(probe.waited())),
                SessionEndDecision::Forget
            );
        }
    }

    #[test]
    fn session_end_holds_a_frozen_compositor_and_counts_a_cut_trial() {
        let late = TRIAL_DURATION + Duration::from_secs(30);
        assert_eq!(
            evaluate_session_end(Duration::from_secs(8), None),
            SessionEndDecision::CountCutTrial
        );
        assert_eq!(
            evaluate_session_end(late, Some(FROZEN_AFTER)),
            SessionEndDecision::Hold
        );
        // A frame that is only just being awaited, or never was, proves nothing.
        assert_eq!(
            evaluate_session_end(late, Some(Duration::from_millis(10))),
            SessionEndDecision::Forget
        );
        assert_eq!(evaluate_session_end(late, None), SessionEndDecision::Forget);
    }

    #[test]
    fn records_without_a_cut_trial_count_still_load() {
        let raw = r#"{"version":"0.3.8-stable","look_hash":1,"trial_active":false,"held":true,"dwm_pid":9}"#;
        let record = GuardRecord::from_json(raw).unwrap();
        assert!(record.held);
        assert_eq!(record.cut_trials, 0);
    }

    fn with_isolated_guard(test: &str, run: impl FnOnce(&Path)) {
        // The guard and the Safe Mode switch live for the whole process.
        let module = module_path!().split_once("::").unwrap().1;
        let name = format!("{module}::{test}");
        if !std::env::args().skip(1).eq(["--exact", &name]) {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name])
                .output()
                .unwrap();
            let output = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && output.contains(&name),
                "{output}{}",
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }

        let dir = std::env::temp_dir().join(format!("otb-glass-reuse-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        run(&dir.join(GUARD_FILE_NAME));
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn shutdown_checks_proven_glass_for_restarts() {
        with_isolated_guard("shutdown_checks_proven_glass_for_restarts", |path| {
            let proven = GuardRecord {
                version: APP_VERSION.to_owned(),
                look_hash: 7,
                trial_active: false,
                held: false,
                dwm_pid: 100,
                cut_trials: 0,
            };
            write_record_synced(path, &proven).unwrap();
            init_at(path.to_owned(), APP_VERSION.to_owned(), 7, false);
            shutdown_with_pid(|| panic!("no live glass yet"));
            assert_eq!(read_record(path), Some(Ok(proven.clone())));
            for pid in [0, 200, 300] {
                {
                    let mut state = GUARD.get().unwrap().lock().unwrap();
                    assert!(state.proven_this_session);
                    state.live_attached = true;
                    state.record.dwm_pid = 200;
                }
                shutdown_with_pid(|| pid);
                shutdown_with_pid(|| panic!("shutdown already sampled the compositor"));
                let record = read_record(path).unwrap();
                if pid == 300 {
                    assert_eq!(
                        evaluate_startup(Some(&record), APP_VERSION, 7),
                        StartupDecision::HoldExisting
                    );
                } else {
                    assert_eq!(record, Ok(proven.clone()));
                }
            }
            fs::remove_file(path).unwrap();
        });
    }

    #[test]
    fn normal_exit_clears_an_unfinished_trial() {
        with_isolated_guard("normal_exit_clears_an_unfinished_trial", |path| {
            init_at(path.to_owned(), APP_VERSION.to_owned(), 7, false);
            begin_trial();
            assert!(read_record(path).unwrap().unwrap().trial_active);
            shutdown_with_pid(|| 0);
            assert!(!path.exists());
        });
    }

    #[test]
    fn reused_host_starts_one_trial_per_look() {
        use crate::spatial_glass::SpatialGlassConfig;

        with_isolated_guard("reused_host_starts_one_trial_per_look", |path| {
            let mut settings = DockSettings {
                dock_background: SurfaceBackground::Glass,
                dock_glass_material: DockGlassMaterial::Original,
                ..DockSettings::default()
            };
            init_at(
                path.to_owned(),
                APP_VERSION.to_owned(),
                look_hash(&settings),
                false,
            );
            begin_trial();
            assert!(path.exists());

            settings.dock_glass_material = DockGlassMaterial::LightFrost;
            let frost = SpatialGlassConfig::default_glass(true, 0.5)
                .with_dock_material(settings.dock_glass_material);
            let look = look_hash(&settings);
            update_look(look);
            on_host_reuse(SpatialGlassConfig::disabled(true).enabled);
            assert!(!path.exists());
            on_host_reuse(frost.enabled);
            let record = read_record(path).expect("reused glass needs a trial marker");
            assert_eq!(
                evaluate_startup(Some(&record), APP_VERSION, look),
                StartupDecision::HoldInterruptedTrial
            );

            let started = || {
                let state = GUARD.get().unwrap().lock().unwrap();
                assert!(state.live_attached);
                state.trial_started.unwrap()
            };
            let first = started();
            // A second host or animation frame must not write a fresh marker.
            std::fs::remove_file(path).unwrap();
            update_look(look);
            on_host_reuse(frost.enabled);
            assert_eq!(started(), first);
            assert!(!path.exists());
        });
    }

    #[test]
    fn smart_glass_and_theme_changes_rearm_the_guard() {
        with_isolated_guard("smart_glass_and_theme_changes_rearm_the_guard", |path| {
            let mut settings = DockSettings {
                dock_background: SurfaceBackground::Glass,
                dock_glass_material: DockGlassMaterial::LightFrost,
                smart_glass: false,
                theme: AppTheme::Dark,
                ..DockSettings::default()
            };
            let proven = GuardRecord {
                version: APP_VERSION.to_owned(),
                look_hash: look_hash(&settings),
                trial_active: false,
                held: false,
                dwm_pid: 0,
                cut_trials: 0,
            };
            write_record_synced(path, &proven).unwrap();
            init_at(
                path.to_owned(),
                proven.version.clone(),
                proven.look_hash,
                false,
            );
            begin_trial();
            assert_eq!(read_record(path), Some(Ok(proven)));

            settings.smart_glass = true;
            let look = look_hash(&settings);
            update_look(look);
            on_host_reuse(true);
            let record = read_record(path).unwrap().unwrap();
            assert!(record.trial_active, "Smart Glass needs its own trial");
            assert_eq!(record.look_hash, look);
            fs::remove_file(path).unwrap();
            settings.clock_show_seconds = !settings.clock_show_seconds;
            update_look(look_hash(&settings));
            on_host_reuse(true);
            assert!(!path.exists());

            settings.theme = AppTheme::Light;
            let light = look_hash(&settings);
            update_look(light);
            on_host_reuse(true);
            let record = read_record(path)
                .expect("Light needs its own trial")
                .unwrap();
            assert!(record.trial_active);
            assert_eq!(record.look_hash, light);
            fs::remove_file(path).unwrap();
        });
    }

    #[test]
    fn legacy_glass_records_keep_crash_evidence_but_do_not_prove_new_modes() {
        for (theme, smart_glass) in [AppTheme::System, AppTheme::Dark, AppTheme::Light]
            .into_iter()
            .flat_map(|theme| [(theme, false), (theme, true)])
        {
            let settings = DockSettings {
                dock_background: SurfaceBackground::Glass,
                dock_glass_material: DockGlassMaterial::LightFrost,
                smart_glass,
                theme,
                ..DockSettings::default()
            };
            let look = look_hash(&settings);
            let mut record = GuardRecord {
                version: APP_VERSION.to_owned(),
                // Light Frost with the default controls, recorded before modes were hashed.
                look_hash: 1_958_644_741_018_516_894,
                trial_active: false,
                held: false,
                dwm_pid: 0,
                cut_trials: 0,
            };
            let startup = |r| evaluate_startup(Some(&Ok(r)), APP_VERSION, look);
            assert!(!record.matches_look(look));
            record.cut_trials = 1;
            assert!(record.matches_look(look));
            record.cut_trials = 0;
            record.held = true;
            assert_eq!(startup(record.clone()), StartupDecision::HoldExisting);
            record.held = false;
            record.trial_active = true;
            assert_eq!(startup(record), StartupDecision::HoldInterruptedTrial);
        }
    }

    #[test]
    fn safe_mode_never_rearms_reused_glass() {
        with_isolated_guard("safe_mode_never_rearms_reused_glass", |path| {
            init_at(path.to_owned(), APP_VERSION.to_owned(), 1, true);
            update_look(2);
            on_host_reuse(true);
            shutdown_with_pid(|| panic!("Safe Mode must not sample the compositor"));
            assert!(crate::spatial_glass::is_glass_disabled());
            assert!(!path.exists());
        });
    }

    #[test]
    fn look_hash_tracks_appearance_fields_only() {
        let mut a = DockSettings::default();
        let mut b = a.clone();
        b.clock_show_seconds = !a.clock_show_seconds;
        assert_eq!(look_hash(&a), look_hash(&b));

        a.dock_background = SurfaceBackground::Glass;
        a.dock_glass_material = DockGlassMaterial::LightFrost;
        b.dock_background = SurfaceBackground::Glass;
        b.dock_glass_material = DockGlassMaterial::Original;
        assert_ne!(look_hash(&a), look_hash(&b));

        for mut settings in [a, b] {
            let original = look_hash(&settings);
            settings.smart_glass = !settings.smart_glass;
            assert_ne!(look_hash(&settings), original);
            settings.theme = AppTheme::Dark;
            let dark = look_hash(&settings);
            settings.theme = AppTheme::Light;
            assert_ne!(look_hash(&settings), dark);
            settings.theme = AppTheme::System;
            let system = look_hash(&settings);
            settings.theme = AppTheme::Unknown;
            assert_eq!(look_hash(&settings), system);
        }
    }

    #[test]
    fn record_round_trips_and_syncs_to_disk() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "otb-glass-guard-test-{}-{stamp}",
            std::process::id(),
        ));
        let path = dir.join(GUARD_FILE_NAME);
        let record = GuardRecord {
            version: "0.3.8-stable".to_owned(),
            look_hash: 123_456,
            trial_active: true,
            held: false,
            dwm_pid: 4242,
            cut_trials: 0,
        };
        write_record_synced(&path, &record).unwrap();
        assert_eq!(read_record(&path), Some(Ok(record)));
        let _ = fs::remove_dir_all(&dir);
    }
}
