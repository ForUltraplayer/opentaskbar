//! Pure, bounded state-machine logic for taskbar replacement/recovery.
//!
//! Mirrors the important constants and decisions of reference
//! `TaskbarReplacementSession`: hide retries (20 normal / 40 startup-settle
//! attempts with 2 / 10 consecutive clean passes), a 45-attempt degraded
//! reconcile budget, `TaskbarCreated` reconciliation, side-dock work-area
//! reservation, and verified restore requiring two consecutive clean passes.
//! The pure decisions stay unit-testable; this module also owns the bounded
//! production drivers so the budgets are not left as dead constants.
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)] // best-effort filesystem/registration cleanup
#![allow(clippy::undocumented_unsafe_blocks)]
// legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments
// These step tuples mirror the reference state machine's independent flags.
#![allow(clippy::struct_excessive_bools)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HANDLE, HMODULE, HWND};
use windows_sys::Win32::Graphics::Gdi::{RDW_ALLCHILDREN, RDW_FRAME, RDW_INVALIDATE, RedrawWindow};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Shell::ABS_AUTOHIDE;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetClassNameW, GetMessageW, IsHungAppWindow, IsWindowVisible, MSG,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SW_SHOW, ShowWindow, WM_QUIT,
};

use opentaskbar_core::log;

use crate::{appbar, native_tray, taskbar};

pub const MAX_DEGRADED_RECONCILE_ATTEMPTS: u32 = 45;
pub const NORMAL_HIDE_REQUIRED_CLEAN_PASSES: u32 = 2;
pub const STARTUP_SETTLE_REQUIRED_CLEAN_PASSES: u32 = 10;
pub const NORMAL_HIDE_MAX_ATTEMPTS: u32 = 20;
pub const STARTUP_SETTLE_MAX_ATTEMPTS: u32 = 40;
pub const RESTORE_ATTEMPTS: u32 = 3;
pub const RESTORE_REQUIRED_CLEAN_PASSES: u32 = 2;
pub const RECONCILE_PASS_COUNT: u32 = 2;
pub const HIDE_RETRY_SETTLE_SLEEP_MS: u64 = 60;
/// Restore settle re-check after a successful verification: at most this many
/// reveal-free samples, one [`HIDE_RETRY_SETTLE_SLEEP_MS`] apart, still
/// requiring [`RESTORE_REQUIRED_CLEAN_PASSES`] consecutive clean samples.
pub const RESTORE_SETTLE_ATTEMPTS: u32 = 3;
/// Total budget for the settle re-check. One sample can block up to ~900 ms in
/// the XAML UIA path, so the deadline bounds sleeps and sample starts, not a
/// sample already in flight.
pub const RESTORE_SETTLE_BUDGET_MS: u64 = 1500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideObservation {
    MissingTaskbar,
    AlreadyHidden,
    HidVisible,
    StillVisible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryDecision {
    pub should_retry: bool,
    pub delay_ms: u32,
    pub exhausted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HideRetryStep {
    pub stop_timer: bool,
    pub settled: bool,
    pub needs_degraded_reconcile: bool,
    pub exhausted: bool,
    pub next_delay_ms: u32,
    pub next_consecutive_clean: u32,
}

/// Bounded backoff for a missing/busy Explorer taskbar (~60 s total), then stop
/// with zero idle cost while `EVENT_OBJECT_SHOW` and `TaskbarCreated` stay armed.
pub fn evaluate_degraded_reconcile_retry(attempt_number: u32) -> RetryDecision {
    let attempt = attempt_number.max(1);
    if attempt > MAX_DEGRADED_RECONCILE_ATTEMPTS {
        return RetryDecision {
            should_retry: false,
            delay_ms: 0,
            exhausted: true,
        };
    }
    let delay_ms = if attempt <= 10 {
        500
    } else if attempt <= 25 {
        1000
    } else {
        2000
    };
    RetryDecision {
        should_retry: true,
        delay_ms,
        exhausted: false,
    }
}

pub fn hide_retry_initial_delay_ms(require_stable_settle: bool) -> u32 {
    if require_stable_settle { 500 } else { 250 }
}

/// Whether a tray that just became visible is hidden at once instead of waiting for the
/// first retry step. Explorer shows its taskbar when Start opens over a fullscreen app;
/// waiting the 250 ms retry delay left it on screen. Only a freshly restarted Explorer,
/// still settling its XAML shell, keeps the delayed, stability-checked path.
#[must_use]
pub const fn hide_shown_tray_immediately(require_stable_settle: bool) -> bool {
    !require_stable_settle
}

/// Pure step function for bounded hide enforcement. Requires consecutive clean
/// observations so startup / `TaskbarCreated` enforcement does not stop before
/// Explorer finishes XAML shell init, but still stops with zero idle cost once
/// trays stay hidden or the bounded budget ends.
pub fn evaluate_hide_retry_step(
    observation: HideObservation,
    attempt_number: u32,
    consecutive_clean: u32,
    require_stable_settle: bool,
) -> HideRetryStep {
    let attempt = attempt_number.max(1);
    let clean = consecutive_clean;

    if observation == HideObservation::MissingTaskbar {
        return HideRetryStep {
            stop_timer: true,
            settled: false,
            needs_degraded_reconcile: true,
            exhausted: false,
            next_delay_ms: 0,
            next_consecutive_clean: 0,
        };
    }

    let required_clean = if require_stable_settle {
        STARTUP_SETTLE_REQUIRED_CLEAN_PASSES
    } else {
        NORMAL_HIDE_REQUIRED_CLEAN_PASSES
    };
    let max_attempts = if require_stable_settle {
        STARTUP_SETTLE_MAX_ATTEMPTS
    } else {
        NORMAL_HIDE_MAX_ATTEMPTS
    };
    let next_delay_ms = if require_stable_settle {
        if attempt <= 6 {
            500
        } else if attempt <= 20 {
            1000
        } else {
            1500
        }
    } else if attempt <= 6 {
        250
    } else if attempt <= 14 {
        500
    } else {
        1000
    };

    if observation == HideObservation::AlreadyHidden {
        let next_clean = clean + 1;
        if next_clean >= required_clean || attempt >= max_attempts {
            return HideRetryStep {
                stop_timer: true,
                settled: true,
                needs_degraded_reconcile: false,
                exhausted: false,
                next_delay_ms: 0,
                next_consecutive_clean: next_clean,
            };
        }
        return HideRetryStep {
            stop_timer: false,
            settled: false,
            needs_degraded_reconcile: false,
            exhausted: false,
            next_delay_ms,
            next_consecutive_clean: next_clean,
        };
    }

    // A visible tray resets the stability streak. `HidVisible` only means the
    // asynchronous hide was requested, not observed: never report it settled at
    // the budget boundary. Hand off to reconcile instead.
    if attempt >= max_attempts {
        return HideRetryStep {
            stop_timer: true,
            settled: false,
            needs_degraded_reconcile: false,
            exhausted: true,
            next_delay_ms: 0,
            next_consecutive_clean: 0,
        };
    }

    HideRetryStep {
        stop_timer: false,
        settled: false,
        needs_degraded_reconcile: false,
        exhausted: false,
        next_delay_ms,
        next_consecutive_clean: 0,
    }
}

pub fn should_re_register_taskbar(
    is_registered: bool,
    registered_hwnd: usize,
    registered_pid: u32,
    current_hwnd: usize,
    current_pid: u32,
) -> bool {
    if !is_registered {
        return true;
    }
    if registered_hwnd == 0 || current_hwnd == 0 {
        return false;
    }
    registered_hwnd != current_hwnd || registered_pid != current_pid
}

/// Work-area strip for a vertical (left/right) dock, expressed in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SideReservation {
    pub edge: i32,
    pub coordinate: i32,
    pub width: i32,
}

pub fn compute_side_reservation(edge: i32, screen_width: i32, dock_width: i32) -> SideReservation {
    if dock_width <= 0 {
        return SideReservation::default();
    }
    SideReservation {
        edge,
        coordinate: if edge == 1 {
            0
        } else {
            (screen_width - dock_width).max(0)
        },
        width: dock_width,
    }
}

fn required_secondary_trays(recorded: usize, displays: i32) -> usize {
    // A disconnected display cannot present a tray. A failed display query
    // does not prove that a display went away.
    if displays > 0 {
        recorded.min(displays as usize - 1)
    } else {
        recorded
    }
}

fn secondary_tray_target() -> usize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS};
    let recorded = SECONDARY_TRAYS_AT_BEGIN.load(Ordering::SeqCst);
    if recorded == 0 {
        return 0;
    }
    // SAFETY: read-only system metric with no pointer arguments.
    required_secondary_trays(recorded, unsafe { GetSystemMetrics(SM_CMONITORS) })
}

/// Recheck without revealing. A secondary can disappear after the last show.
pub(crate) fn secondary_trays_presented() -> bool {
    let expected = secondary_tray_target();
    expected == 0
        || native_tray::find_secondary_leases_for_restore(expected)
            .iter()
            .filter(|tray| native_tray::secondary_tray_is_presented(tray))
            .count()
            >= expected
}

/// Pure restore-streak update. `RestoreWithVerification` only declares
/// success after two consecutive clean passes (a transient re-hide resets it).
#[must_use]
pub const fn restore_observation(visible: bool, consecutive: u32) -> (u32, bool) {
    let next = if visible { consecutive + 1 } else { 0 };
    (next, next >= RESTORE_REQUIRED_CLEAN_PASSES)
}

/// Sleep before the next settle sample, clamped to the remaining budget.
///
/// `None` means the budget is already spent, so no new sample may start. The
/// deadline bounds sleeps and sample starts; a sample already running can
/// still overshoot it by its own cost (up to ~900 ms in the XAML UIA path).
#[must_use]
fn settle_sleep_remaining(now: Instant, deadline: Instant, interval: Duration) -> Option<Duration> {
    let remaining = deadline.checked_duration_since(now)?;
    if remaining.is_zero() {
        return None;
    }
    Some(interval.min(remaining))
}

/// Bounded, reveal-free settle re-check after [`verify_restored_with`] has
/// reported success.
///
/// Explorer can re-hide the content right after the final reveal, so one
/// positive sample must not authorize deleting the recovery journal or
/// releasing the watchdog. Samples are taken one `interval` apart (the first
/// one after the final reveal) and a non-clean sample resets the streak.
/// `observe` returns `None` when the tray lease died, which counts as
/// non-clean. Stops on two consecutive clean samples or once `deadline` has
/// passed. Sleeps are clamped to the remaining budget and a sample never
/// starts after the deadline; nothing is slept after the final sample.
pub fn verify_settled(
    attempts: u32,
    interval: Duration,
    deadline: Instant,
    mut observe: impl FnMut() -> Option<bool>,
) -> bool {
    let total = attempts.max(1);
    let mut consecutive = 0u32;
    for _ in 0..total {
        let Some(sleep_for) = settle_sleep_remaining(Instant::now(), deadline, interval) else {
            return false;
        };
        thread::sleep(sleep_for);
        // The budget may have expired while sleeping: starting an observation
        // now would overshoot it by the observation's full cost.
        if Instant::now() >= deadline {
            return false;
        }
        let (next, settled) = restore_observation(observe() == Some(true), consecutive);
        consecutive = next;
        if settled {
            return true;
        }
    }
    false
}

/// What a restore pass may do to the recovery journal and the watchdog after
/// its observations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestoreCommit {
    pub clear_journal: bool,
    pub authorize_exit: bool,
}

/// Journal/clean-exit policy: only a restored pass may clear the journal
/// (unless this is the final shutdown, which leaves it to the watchdog) and
/// authorize the watchdog exit.
#[must_use]
pub const fn restore_commit(
    restored: bool,
    shutdown: bool,
    flyouts_restored: bool,
) -> RestoreCommit {
    RestoreCommit {
        clear_journal: restored && !shutdown,
        authorize_exit: restored && flyouts_restored,
    }
}

/// Reveals the primary tray and asks for verification in one bounded pass.
/// This is the shared engine for [`verify_restored`] and the restore loop in
/// `taskbar`. `restore_once` re-applies AppBar state/geometry before each
/// observation.
///
/// The lease's identity (HWND + owning PID + primary-tray class) is
/// re-validated before and after every round: if Explorer's tray was
/// destroyed and the HWND recycled mid-restore, visibility of whatever now
/// lives at that address proves nothing about the real taskbar, so the pass
/// fails immediately and the caller keeps its journal/watchdog recovery.
pub(crate) fn verify_restored_content_with(
    tray: native_tray::TaskbarLease,
    attempts: u32,
    mut restore_and_check: impl FnMut() -> bool,
) -> bool {
    let tray_hwnd = tray.hwnd as HWND;
    let total = attempts.max(1);
    let mut consecutive = 0u32;
    for attempt in 0..total {
        if !tray.is_valid_primary() {
            return false;
        }
        let content_ok = restore_and_check();
        if !tray.is_valid_primary() {
            return false;
        }
        // SAFETY: querying/revealing a validated Explorer taskbar window.
        unsafe {
            if IsWindowVisible(tray_hwnd) == 0 {
                ShowWindow(tray_hwnd, SW_SHOW);
            }
            // The tray can be visible while Explorer keeps a stale paint state
            // from when it was hidden externally (the reported blank-taskbar
            // case). Invalidate the bar and every child so Explorer repaints
            // them; no RDW_UPDATENOW here, a hung shell must not block restore.
            RedrawWindow(
                tray_hwnd,
                std::ptr::null(),
                std::ptr::null_mut(),
                RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN,
            );
        }
        let expected = secondary_tray_target();
        let mut presented_secondaries = 0usize;
        for secondary in native_tray::find_secondary_leases_for_restore(expected) {
            if !secondary.is_valid_secondary() {
                continue;
            }
            // SAFETY: secondary tray was lease-validated immediately above.
            unsafe {
                ShowWindow(secondary.hwnd as HWND, SW_SHOW);
            }
            // Visible and actually on its monitor, not merely WS_VISIBLE.
            if native_tray::secondary_tray_is_presented(&secondary) {
                presented_secondaries += 1;
            }
        }
        // Every secondary seen at takeover must be back. Comparing only against
        // the trays that exist now would accept a missing one.
        let secondaries_ok = presented_secondaries >= expected;
        // SAFETY: checking the window we just revealed; `tray_is_presented`
        // also rejects a cloaked or off-monitor taskbar.
        let visible = content_ok && secondaries_ok && native_tray::tray_is_presented(&tray);
        let (next, verified) = restore_observation(visible, consecutive);
        consecutive = next;
        if verified {
            return true;
        }
        // Never sleep after the last round: shutdown must not pay a 60 ms tax
        // for a pass that cannot change the answer.
        if attempt + 1 < total {
            std::thread::sleep(Duration::from_millis(HIDE_RETRY_SETTLE_SLEEP_MS));
        }
    }
    false
}

/// Verifies that Explorer's taskbar really came back. Two consecutive visible
/// observations are required before the caller may clear the journal.
pub fn verify_restored_with(
    tray: native_tray::TaskbarLease,
    attempts: u32,
    mut restore_once: impl FnMut(),
) -> bool {
    verify_restored_content_with(tray, attempts, || {
        restore_once();
        true
    })
}

/// Verifies that Explorer's taskbar really came back. Two consecutive visible
/// observations are required before the caller may clear the journal.
pub fn verify_restored(tray: native_tray::TaskbarLease, attempts: u32) -> bool {
    verify_restored_with(tray, attempts, || {})
}

/// Desired Explorer state for one replacement pass, computed once. Publishing
/// `previous` first and then re-applying `ABS_AUTOHIDE` in the same pass made
/// Explorer briefly reserve the bottom strip again on every reconcile; a single
/// SETSTATE removes that state churn (and the failed-reply window between the
/// two sends).
#[must_use]
pub const fn reconcile_desired_state(previous: u32, auto_hide: bool) -> u32 {
    if auto_hide {
        previous | ABS_AUTOHIDE
    } else {
        previous
    }
}

/// Whether Explorer's own bottom strip must be released with `ABS_AUTOHIDE`.
///
/// Leaving `ABS_AUTOHIDE` enabled when the dock is always-visible and at least
/// as tall as Explorer's hidden taskbar makes custom-frame apps such as Windows
/// Terminal shrink their maximized bottom by ~2 px (for the Windows auto-hide
/// trigger zone) while Chromium-based windows behind them fill to `rcWork.bottom`,
/// exposing a thin strip of background text below the foreground window.
///
/// Release Explorer's strip ONLY when:
/// - `desired_total_px > 0` (this session owns the primary bottom edge), AND
/// - either the dock itself auto-hides, OR the dock is genuinely shorter than
///   Explorer's native bottom taskbar (`native_bottom_px > desired_total_px`).
#[must_use]
pub const fn releases_native_strip(
    auto_hide: bool,
    desired_total_px: i32,
    native_bottom_px: i32,
) -> bool {
    if desired_total_px <= 0 {
        return false;
    }
    auto_hide || native_bottom_px > desired_total_px
}

/// Pure policy for the AppBar registration in a reconcile pass. Auto-hide is an
/// absolute veto: even a stale registration would keep the bottom work area
/// reserved while the UI reports *Always*.
#[must_use]
pub const fn may_register_appbar(
    auto_hide: bool,
    state_verified: bool,
    dock_hwnd: usize,
    desired_total_px: i32,
) -> bool {
    state_verified && !auto_hide && dock_hwnd != 0 && desired_total_px > 0
}

/// One bounded recovery attempt: re-assert AppBar state, enforce hiding and
/// return whether the shell answered. Pure from the caller's perspective, so the
/// UI loop can drive it on a timer without blocking. Captures the current
/// session generation at entry; callers that snapshot the config earlier
/// (the two-pass `TaskbarCreated` driver, the degraded worker) must use
/// [`reconcile_once_with_generation`] with the token taken in the same
/// snapshot so a pass resumed after teardown cannot commit.
pub fn reconcile_once(
    dock_hwnd: usize,
    auto_hide: bool,
    desired_total_px: i32,
    reason: &str,
) -> bool {
    let token = replacement_generation();
    reconcile_once_with_generation(token, dock_hwnd, auto_hide, desired_total_px, reason)
}

/// [`reconcile_once`] for a pass that already snapshotted its config: the
/// pass may commit AppBar state/reservation or hide the tray only while
/// `token` is still the live session generation. The check repeats before
/// every commit (state publish, AppBar register/clear, final hide) because
/// the hook pump thread runs this synchronously and Explorer-busy sends can
/// take seconds, a teardown/restore that completes mid-pass (journal
/// cleared, watchdog clean-exit signalled) must not be undone by the stale
/// pass re-reserving the strip or re-applying `ABS_AUTOHIDE` afterwards,
/// when no recovery path remains armed. A send already in flight can still
/// land once (the checks are not held across the Win32 call, so teardown
/// never blocks on a hung Explorer); a registration that lands stale is
/// cleared again best-effort below.
fn reconcile_once_with_generation(
    token: u64,
    dock_hwnd: usize,
    auto_hide: bool,
    desired_total_px: i32,
    reason: &str,
) -> bool {
    let Some(_operation) = begin_shell_operation(token) else {
        return false;
    };
    let start = std::time::Instant::now();
    // After teardown a late TaskbarCreated / hook pass must not re-register
    // the AppBar or hide the taskbar that shutdown just restored.
    if !session_token_still_current(token) {
        return false;
    }
    if desired_total_px < 0 {
        taskbar::abort_replacement();
        return false;
    }
    if native_tray::try_acquire().is_none() {
        log::result("Reconcile", reason, false, false, &[]);
        return false;
    }
    // A `TaskbarCreated` arrives as soon as Explorer creates the taskbar
    // window, before its content exists. Registering an AppBar against and
    // hiding that half-built shell repeats the early-replacement race that
    // `begin_replacement` avoids. Defer to the existing bounded worker; the
    // native taskbar stays usable in the meantime.
    if !native_tray::is_shell_initialized() {
        log::result(
            "Reconcile",
            reason,
            false,
            false,
            &[("cause", "shell-initializing".to_owned())],
        );
        start_degraded_reconcile_for(reason, token);
        return false;
    }
    // Verified state publication (GetState -> SETSTATE -> GetState) replaces the
    // old blind send so a failed Explorer reply cannot silently leave auto-hide off.
    // One send with the *desired* state: never publish `previous` and then flip
    // ABS_AUTOHIDE back on in the same pass. `replacement_baseline()` (upstream's
    // stale-journal fix) keeps the pre-replacement state during Explorer recovery.
    taskbar::heal_journal();
    let previous = taskbar::replacement_baseline();
    let native_h = taskbar::known_native_bottom_taskbar_height_px();
    let releases = releases_native_strip(auto_hide, desired_total_px, native_h);
    let desired = reconcile_desired_state(previous, releases);
    // Gate before the state commit: a pass resumed after teardown/restore
    // must not re-apply `ABS_AUTOHIDE` to the taskbar shutdown just restored.
    if !session_token_still_current(token) {
        return false;
    }
    let mut state_verified = appbar::set_and_verify_state(desired, &format!("{reason}/SetState"));
    if state_verified && !auto_hide && !releases {
        taskbar::ensure_hidden();
        if desired_total_px > 0 && taskbar::capture_native_bottom_height() > desired_total_px {
            if !session_token_still_current(token) {
                return false;
            }
            state_verified = appbar::set_and_verify_state(
                reconcile_desired_state(previous, true),
                &format!("{reason}/ReleaseShorter"),
            );
        }
    }
    if !state_verified {
        // Explorer is still busy (typically right after `TaskbarCreated`). Giving the
        // taskbar back here left it on screen for good; keep it hidden and retry.
        retry_reconcile_later(reason, start, token);
        return false;
    }
    // Gate before the AppBar commit (register or clear): neither may land
    // once this session has been torn down.
    if !session_token_still_current(token) {
        return false;
    }
    if may_register_appbar(auto_hide, state_verified, dock_hwnd, desired_total_px) {
        if !taskbar::register_bottom_appbar(dock_hwnd, desired_total_px) {
            taskbar::clear_appbar_registration_for(dock_hwnd);
            retry_reconcile_later(reason, start, token);
            return false;
        }
        if !session_token_still_current(token) {
            // The registration landed while teardown/restore completed around
            // it. Undo the stale reservation best-effort: after a clean-exit
            // restore no journal/watchdog recovery remains to remove it.
            taskbar::clear_appbar_registration_for(dock_hwnd);
            return false;
        }
    } else if auto_hide || desired_total_px <= 0 {
        // Heal a bottom reservation left behind by an earlier non-auto-hide pass
        // (or a stale ABM_SETPOS that survived an Explorer restart).
        taskbar::clear_appbar_registration_for(dock_hwnd);
    }
    if !session_token_still_current(token) {
        return false;
    }
    taskbar::ensure_hidden();
    log::result(
        "Reconcile",
        reason,
        true,
        false,
        &[
            ("ms", log::elapsed_ms(start).to_string()),
            ("dock_hwnd", format!("{dock_hwnd:#x}")),
            ("desired_total_px", desired_total_px.to_string()),
            ("auto_hide", auto_hide.to_string()),
        ],
    );
    true
}

/// A failed reconcile keeps the replacement: the native taskbar stays hidden and
/// the bounded degraded worker tries again instead of handing the taskbar back.
/// A pass whose session ended while it was failing must not arm anything for
/// the (possibly new) live session, its own begin paths own recovery.
fn retry_reconcile_later(reason: &str, start: std::time::Instant, token: u64) {
    if !session_token_still_current(token) {
        return;
    }
    taskbar::ensure_hidden();
    let (attempt, dock_hwnd, desired_total_px, auto_hide) = {
        let state = runtime();
        (
            state.degraded_attempts,
            state.config.dock_hwnd,
            state.config.desired_total_px,
            state.config.auto_hide,
        )
    };
    log::result(
        "Reconcile",
        reason,
        false,
        false,
        &[
            ("ms", log::elapsed_ms(start).to_string()),
            ("attempt", attempt.to_string()),
            ("dock_hwnd", format!("{dock_hwnd:#x}")),
            ("desired_total_px", desired_total_px.to_string()),
            ("auto_hide", auto_hide.to_string()),
        ],
    );
    start_degraded_reconcile_for(reason, token);
}

/// The degraded worker stops as soon as one attempt reconciles; only failures
/// keep spending the bounded budget.
#[must_use]
pub const fn degraded_step_decision(budget: RetryDecision, reconciled: bool) -> RetryDecision {
    if reconciled {
        RetryDecision {
            should_retry: false,
            delay_ms: 0,
            exhausted: false,
        }
    } else {
        budget
    }
}

// ---- Bounded production drivers --------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ReplacementConfig {
    dock_hwnd: usize,
    auto_hide: bool,
    desired_total_px: i32,
}

#[derive(Debug)]
struct RuntimeState {
    config: ReplacementConfig,
    /// Final shutdown is sticky, including while a dock rebuild is in flight.
    shutting_down: bool,
    /// Monotonic session generation (mirrors the flyout generation tokens):
    /// bumped on every `configure_replacement` and every session stop, under
    /// the same mutex that snapshots `config`, so a (config, generation)
    /// pair is always consistent. Reconcile passes capture it and must
    /// re-validate before committing; a pass from a torn-down session stays
    /// stale even after a new session begins.
    generation: u64,
    hide_attempts: u32,
    hide_clean: u32,
    hide_stable_settle: bool,
    degraded_attempts: u32,
    degraded_restart: bool,
    degraded_pending: bool,
    degraded_spawn_failures: u8,
    shell_operations: usize,
    /// A stale operation is restoring the shell after its last writer exits.
    restoring: bool,
    restore_pending: bool,
    /// Identity of the AppBar registration bound to the previous Explorer tray.
    registered_hwnd: usize,
    registered_pid: u32,
}

impl RuntimeState {
    const fn new() -> Self {
        Self {
            config: ReplacementConfig {
                dock_hwnd: 0,
                auto_hide: false,
                desired_total_px: 0,
            },
            shutting_down: false,
            generation: 0,
            hide_attempts: 0,
            hide_clean: 0,
            hide_stable_settle: false,
            degraded_attempts: 0,
            degraded_restart: false,
            degraded_pending: false,
            degraded_spawn_failures: 0,
            shell_operations: 0,
            restoring: false,
            restore_pending: false,
            registered_hwnd: 0,
            registered_pid: 0,
        }
    }

    fn finish_shell_operation(&mut self, token: u64, active: bool) -> bool {
        self.shell_operations -= 1;
        if self.generation == token || active || self.shell_operations != 0 {
            return false;
        }
        if self.restoring {
            self.restore_pending = true;
            return false;
        }
        self.restoring = true;
        true
    }
}

static RUNTIME: Mutex<RuntimeState> = Mutex::new(RuntimeState::new());
static HIDE_RETRY_ACTIVE: AtomicBool = AtomicBool::new(false);
static DEGRADED_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Secondary Explorer taskbars observed when this replacement session took
/// over. Restore verification must see at least this many of them presented
/// again: iterating only the trays that currently exist silently accepts one
/// that Explorer failed to recreate.
static SECONDARY_TRAYS_AT_BEGIN: AtomicUsize = AtomicUsize::new(0);

/// A worker from an earlier session must hand off to the current session
/// after releasing its slot. Otherwise a start during teardown can be lost.
struct HideWorkerGuard(u64);

impl Drop for HideWorkerGuard {
    fn drop(&mut self) {
        let restart = {
            let state = runtime();
            HIDE_RETRY_ACTIVE.store(false, Ordering::Release);
            replacement_active() && state.generation != self.0
        };
        if restart {
            start_hide_retry(true);
        }
    }
}

/// True between `configure_replacement` (with a dock) and
/// `end_replacement_session`. Every hide path checks it, so nothing can hide
/// Explorer's taskbar again once shutdown has started restoring it.
static REPLACEMENT_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Slice used by the background workers so a teardown is observed quickly
/// instead of after a full 250-2000 ms backoff sleep.
const WORKER_SLEEP_SLICE_MS: u64 = 25;
/// Upper bound `end_replacement_session` waits for in-flight workers.
const WORKER_STOP_TIMEOUT_MS: u64 = 1500;

/// Whether a replacement session currently owns Explorer's taskbar.
pub fn replacement_active() -> bool {
    REPLACEMENT_ACTIVE.load(Ordering::SeqCst)
}

/// Current replacement-session generation. Compare a captured token with
/// [`session_token_is_current`].
pub(crate) fn replacement_generation() -> u64 {
    runtime().generation
}

/// Pure currency check for a captured session token, mirroring the flyout
/// `token_is_current(token, current)` pattern: only a live session whose
/// generation has not advanced accepts the token, and generation 0 (never
/// configured) is never current.
#[must_use]
pub const fn session_token_is_current(token: u64, current: u64, active: bool) -> bool {
    active && token != 0 && token == current
}

fn session_token_still_current(token: u64) -> bool {
    let state = runtime();
    session_token_is_current(token, state.generation, replacement_active())
}

/// Prevent a new session from taking ownership while an old Win32 operation
/// is in flight. No runtime mutex is held across a shell call.
pub(crate) struct ShellOperation(u64);

pub(crate) fn begin_shell_operation(token: u64) -> Option<ShellOperation> {
    let mut state = runtime();
    if state.restoring || !session_token_is_current(token, state.generation, replacement_active()) {
        return None;
    }
    state.shell_operations += 1;
    drop(state);
    Some(ShellOperation(token))
}

pub(crate) struct ShellRestore;

pub(crate) fn begin_shell_restore() -> Option<ShellRestore> {
    let mut state = runtime();
    if state.restoring {
        return None;
    }
    state.restoring = true;
    drop(state);
    Some(ShellRestore)
}

pub(crate) fn shell_restore_idle() -> bool {
    !runtime().restoring
}

impl Drop for ShellRestore {
    fn drop(&mut self) {
        let retry = {
            let mut state = runtime();
            state.restoring = false;
            let retry =
                state.restore_pending && state.shell_operations == 0 && !replacement_active();
            state.restore_pending = false;
            state.restoring = retry;
            retry
        };
        if retry {
            let _guard = ShellRestore;
            taskbar::restore_from_journal_owned();
        }
    }
}

impl Drop for ShellOperation {
    fn drop(&mut self) {
        let restore = {
            let mut state = runtime();
            state.finish_shell_operation(self.0, replacement_active())
        };
        if restore {
            // Allow verification to observe zero writers while preventing a
            // new replacement from starting before this restore finishes.
            let _guard = ShellRestore;
            taskbar::restore_from_journal_owned();
        }
    }
}

/// Sleeps up to `ms`, returning `false` as soon as the session is torn down.
fn sleep_while_active(ms: u64, token: u64) -> bool {
    let mut remaining = ms;
    while remaining > 0 {
        if !session_token_still_current(token) {
            return false;
        }
        let slice = remaining.min(WORKER_SLEEP_SLICE_MS);
        std::thread::sleep(Duration::from_millis(slice));
        remaining -= slice;
    }
    session_token_still_current(token)
}

/// Tears the replacement session down before Explorer's taskbar is restored:
/// disarms every hide path and waits (bounded) for the hide-retry /
/// degraded-reconcile workers to leave. Without this the
/// `EVENT_OBJECT_SHOW` raised by the restore itself re-armed the hide timer
/// and hid the taskbar again right after shutdown. Idempotent.
///
/// The WinEvent shell hooks deliberately stay installed: they are a
/// process-lifetime watcher, and their handler is a no-op while no session
/// is active. Uninstalling them here lost Explorer-restart reconcile for
/// the rest of the process lifetime whenever a session ended mid-process
/// (height-0 transition, failed `begin_replacement` rollback) and a later
/// `begin_replacement` resumed replacement. Only the real-shutdown path
/// uninstalls them, via [`shutdown_shell_hooks`].
pub fn end_replacement_session() {
    stop_replacement_session(true);
}

/// Reject any later replacement, including a startup or rebuild that resumed
/// after the application began its final shutdown.
pub(crate) fn begin_shutdown() {
    let mut state = runtime();
    state.shutting_down = true;
    REPLACEMENT_ACTIVE.store(false, Ordering::SeqCst);
    drop(state);
}

pub(crate) fn shutdown_started() -> bool {
    runtime().shutting_down
}

pub(crate) fn abort_replacement_session() {
    stop_replacement_session(false);
}

fn stop_replacement_session(wait_for_workers: bool) {
    {
        let mut state = runtime();
        REPLACEMENT_ACTIVE.store(false, Ordering::SeqCst);
        state.degraded_pending = false;
        state.degraded_restart = false;
        // Invalidate every in-flight reconcile pass before workers are
        // awaited: the hook pump thread is not one of them, so its resumed
        // pass must observe the bump instead of committing after restore.
        state.generation = state.generation.wrapping_add(1);
        state.config = ReplacementConfig::default();
        state.hide_attempts = 0;
        state.hide_clean = 0;
        state.hide_stable_settle = false;
        state.degraded_attempts = 0;
    }
    if !wait_for_workers {
        return;
    }
    let deadline = std::time::Instant::now() + Duration::from_millis(WORKER_STOP_TIMEOUT_MS);
    while (HIDE_RETRY_ACTIVE.load(Ordering::Acquire)
        || DEGRADED_ACTIVE.load(Ordering::Acquire)
        || runtime().shell_operations != 0)
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(WORKER_SLEEP_SLICE_MS));
    }
}

fn runtime() -> std::sync::MutexGuard<'static, RuntimeState> {
    RUNTIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Records the live dock geometry when replacement starts so the hook-driven
/// reconcile can re-assert it without app-crate wiring.
pub fn configure_replacement(dock_hwnd: usize, auto_hide: bool, desired_total_px: i32) -> bool {
    let mut state = runtime();
    if state.shutting_down || state.restoring || state.shell_operations != 0 {
        return false;
    }
    let was_active = replacement_active();
    // A new (or renewed) session supersedes passes captured under the old
    // generation even if the previous session was never torn down first.
    // Live `update_replacement_config` edits deliberately do not bump: an
    // in-flight pass finishing with its snapshot config is harmless, and
    // the next pass picks the edit up.
    state.degraded_pending = false;
    state.degraded_restart = false;
    state.degraded_spawn_failures = 0;
    state.generation = state.generation.wrapping_add(1);
    state.config = ReplacementConfig {
        dock_hwnd,
        auto_hide,
        desired_total_px,
    };
    state.hide_attempts = 0;
    state.hide_clean = 0;
    state.degraded_attempts = 0;
    REPLACEMENT_ACTIVE.store(dock_hwnd != 0, Ordering::SeqCst);
    drop(state);
    if dock_hwnd != 0 {
        let observed = native_tray::find_secondary_leases().len();
        if was_active {
            // A rebuild or newly attached display may add secondaries; never
            // lower the expectation from a begin while the session is live.
            SECONDARY_TRAYS_AT_BEGIN.fetch_max(observed, Ordering::SeqCst);
        } else {
            SECONDARY_TRAYS_AT_BEGIN.store(observed, Ordering::SeqCst);
        }
    }
    true
}

/// Propagates a live settings change into the replacement session **without**
/// rebuilding the dock, re-arming hooks or resetting any retry budget. Called
/// by the main dock's settings reload so a later Explorer restart / reconcile
/// cannot fall back to the startup auto-hide value and reserve the bottom edge.
/// Returns `true` only when an active session's config was actually updated; a
/// dock with no active session is a no-op.
pub(crate) fn update_replacement_config(
    dock_hwnd: usize,
    auto_hide: bool,
    desired_total_px: i32,
) -> bool {
    let mut state = runtime();
    if !replacement_active() {
        return false;
    }
    // A zero HWND keeps the bound dock. An explicit HWND must match the
    // session's dock so a stale caller cannot retarget recovery.
    if dock_hwnd != 0 && state.config.dock_hwnd != dock_hwnd {
        return false;
    }
    let config = ReplacementConfig {
        dock_hwnd: state.config.dock_hwnd,
        auto_hide,
        desired_total_px,
    };
    if state.config == config {
        return false;
    }
    state.config = config;
    true
}

/// Drops the HWND/PID bound to the *old* Explorer instance. A recycled HWND
/// must never be treated as a still-valid registration (`MarkUnregistered`).
pub fn clear_cached_taskbar_identity() -> (usize, u32) {
    let mut state = runtime();
    let identity = (state.registered_hwnd, state.registered_pid);
    state.registered_hwnd = 0;
    state.registered_pid = 0;
    identity
}

pub fn note_taskbar_identity(hwnd: usize, pid: u32) {
    let mut state = runtime();
    state.registered_hwnd = hwnd;
    state.registered_pid = pid;
}

/// Pure budget reset used by `TaskbarCreated`: one new shell instance means the
/// degraded budget and the hide streak both start over. The counts are ignored
/// by design, so they are not parameters.
#[must_use]
pub const fn reset_budgets() -> (u32, u32) {
    (0, 0)
}

/// `TaskbarCreated` / tray-show path: clear the caches tied to the old taskbar,
/// reset the 45-attempt degraded budget, then run the two bounded reconcile
/// passes reference uses so a secondary tray recreated mid-pass is caught too.
pub fn reconcile_after_taskbar_created() -> bool {
    reconcile_after_taskbar_created_for(replacement_generation())
}

fn reconcile_after_taskbar_created_for(token: u64) -> bool {
    // Config and generation are one snapshot: both passes below run under
    // this token, so a teardown (or a new session) between or during the
    // passes stops the stale driver instead of letting pass two commit
    // the old session's geometry into the new one.
    let config = {
        let mut state = runtime();
        if !session_token_is_current(token, state.generation, replacement_active()) {
            return false;
        }
        state.degraded_pending = false;
        let (degraded, hide) = reset_budgets();
        state.degraded_attempts = degraded;
        state.hide_attempts = hide;
        state.hide_clean = 0;
        state.hide_stable_settle = true;
        state.config
    };
    let Some(_operation) = begin_shell_operation(token) else {
        return false;
    };
    if !session_token_still_current(token) {
        return false;
    }
    let _ = clear_cached_taskbar_identity();
    // A new Explorer instance means every cached tray HWND may belong to the
    // previous shell; drop them before the reconcile passes below.
    native_tray::invalidate_discovery_cache();
    taskbar::clear_appbar_registration();
    let mut succeeded = false;
    for _ in 0..RECONCILE_PASS_COUNT {
        succeeded = reconcile_once_with_generation(
            token,
            config.dock_hwnd,
            config.auto_hide,
            config.desired_total_px,
            "TaskbarCreated",
        ) || succeeded;
        if !session_token_still_current(token) {
            return succeeded;
        }
    }
    if let Some(tray) = native_tray::try_acquire() {
        note_taskbar_identity(tray.hwnd, tray.pid);
    }
    succeeded
}

/// Executes one hide-enforcement step against the live taskbar and advances the
/// 20/40-attempt budgets. Returns the decision so a timer can schedule the next
/// delay; `stop_timer` means the streak settled or the budget ended.
pub fn run_hide_retry_step() -> HideRetryStep {
    run_hide_retry_step_for(replacement_generation())
}

fn run_hide_retry_step_for(token: u64) -> HideRetryStep {
    let Some(_operation) = begin_shell_operation(token) else {
        return HideRetryStep {
            stop_timer: true,
            settled: false,
            needs_degraded_reconcile: false,
            exhausted: false,
            next_delay_ms: 0,
            next_consecutive_clean: 0,
        };
    };
    let (attempt, clean, stable) = {
        let state = runtime();
        (
            state.hide_attempts,
            state.hide_clean,
            state.hide_stable_settle,
        )
    };
    let step = evaluate_hide_retry_step(taskbar::hide_observation(), attempt, clean, stable);
    {
        let mut state = runtime();
        if !session_token_is_current(token, state.generation, replacement_active()) {
            return HideRetryStep {
                stop_timer: true,
                settled: false,
                needs_degraded_reconcile: false,
                exhausted: false,
                next_delay_ms: 0,
                next_consecutive_clean: 0,
            };
        }
        state.hide_clean = step.next_consecutive_clean;
        if step.stop_timer || step.needs_degraded_reconcile {
            state.hide_attempts = 0;
            state.hide_stable_settle = false;
        } else {
            state.hide_attempts = attempt + 1;
        }
    }
    if step.needs_degraded_reconcile {
        start_degraded_reconcile_for("HideRetry", token);
    } else if step.exhausted {
        // The hide budget ended with a tray still visible (or unverified).
        // This is a fresh trigger, so reset a budget an earlier reconcile
        // episode may have spent; otherwise the handoff would be inert.
        restart_degraded_reconcile_for("HideRetryExhausted", token);
    }
    step
}

/// Starts the bounded hide timer (250/500 ms initial delay). Idempotent: a
/// second trigger while the worker is running only refreshes the config.
pub fn start_hide_retry(require_stable_settle: bool) {
    start_hide_retry_with_delay(require_stable_settle, None);
}

/// Same worker, but its first hide observation runs immediately. Used for a
/// same-instance tray SHOW so the WinEvent hook thread never blocks on Win32.
fn start_hide_retry_now(require_stable_settle: bool) {
    start_hide_retry_with_delay(require_stable_settle, Some(0));
}

fn start_hide_retry_with_delay(require_stable_settle: bool, initial_override: Option<u32>) {
    // Only the worker that acquires ownership may reset the attempt budget.
    let token = {
        let mut state = runtime();
        let token = state.generation;
        if !session_token_is_current(token, state.generation, replacement_active())
            || HIDE_RETRY_ACTIVE.swap(true, Ordering::SeqCst)
        {
            return;
        }
        state.hide_attempts = 0;
        state.hide_clean = 0;
        state.hide_stable_settle = require_stable_settle;
        token
    };
    if let Err(error) = thread::Builder::new()
        .name("opentaskbar-hide-retry".into())
        .spawn(move || {
            let _active = HideWorkerGuard(token);
            let initial = initial_override
                .unwrap_or_else(|| hide_retry_initial_delay_ms(runtime().hide_stable_settle));
            let mut active = sleep_while_active(u64::from(initial), token);
            while active {
                let step = run_hide_retry_step_for(token);
                if step.stop_timer {
                    break;
                }
                active = sleep_while_active(u64::from(step.next_delay_ms), token);
            }
        })
    {
        {
            let mut state = runtime();
            HIDE_RETRY_ACTIVE.store(false, Ordering::Release);
            if replacement_active() {
                state.degraded_pending = true;
            }
        }
        log::warn(format!("Could not start taskbar hide retry: {error}"));
    }
}

/// One degraded reconcile attempt, bounded at 45 tries. When exhausted the
/// worker stops (zero idle cost); the shell hooks stay armed, a new
/// `TaskbarCreated` resets the budget, and an exhausted episode is re-armed
/// from the existing poll timer once Explorer answers again.
pub fn run_degraded_reconcile_step() -> RetryDecision {
    run_degraded_reconcile_step_for(replacement_generation())
}

fn run_degraded_reconcile_step_for(token: u64) -> RetryDecision {
    let (attempt, config) = {
        let mut state = runtime();
        if !session_token_is_current(token, state.generation, replacement_active()) {
            return RetryDecision {
                should_retry: false,
                exhausted: false,
                delay_ms: 0,
            };
        }
        state.degraded_attempts += 1;
        (state.degraded_attempts, state.config)
    };
    let decision = evaluate_degraded_reconcile_retry(attempt);
    if !decision.should_retry {
        return decision;
    }
    let tray_changed = native_tray::try_acquire().is_some_and(|tray| {
        let state = runtime();
        should_re_register_taskbar(
            state.registered_hwnd != 0,
            state.registered_hwnd,
            state.registered_pid,
            tray.hwnd,
            tray.pid,
        )
    });
    let reconciled = if tray_changed {
        reconcile_after_taskbar_created_for(token)
    } else {
        reconcile_once_with_generation(
            token,
            config.dock_hwnd,
            config.auto_hide,
            config.desired_total_px,
            "DegradedReconcile",
        )
    };
    degraded_step_decision(decision, reconciled)
}

/// Clears the worker-active flag and, if a restart raced the final budget
/// check, starts the replacement episode from the exiting worker itself. This
/// closes the window where a request could see the worker still active and be
/// lost when that worker then exited.
struct DegradedActiveGuard(u64);

impl Drop for DegradedActiveGuard {
    fn drop(&mut self) {
        let restart = {
            let state = runtime();
            DEGRADED_ACTIVE.store(false, Ordering::Release);
            replacement_active() && (state.generation != self.0 || state.degraded_restart)
        };
        if restart {
            start_degraded_reconcile("restart");
        }
    }
}

/// Requests a fresh bounded episode. The request and budget belong to the
/// generation protected by the runtime lock, including during worker exit.
pub(crate) fn restart_degraded_reconcile(reason: &str) {
    restart_degraded_reconcile_for(reason, replacement_generation());
}

fn restart_degraded_reconcile_for(reason: &str, token: u64) {
    {
        let mut state = runtime();
        if !session_token_is_current(token, state.generation, replacement_active()) {
            return;
        }
        state.degraded_attempts = 0;
        state.degraded_pending = false;
        state.degraded_restart = true;
    }
    start_degraded_reconcile_for(reason, token);
}

/// Re-arm an exhausted episode only for the session observed before the
/// responsiveness check. A new session may have started during that check.
pub fn rearm_degraded_if_pending() {
    let token = {
        let state = runtime();
        if !state.degraded_pending || !replacement_active() {
            return;
        }
        state.generation
    };
    if !explorer_trays_responding() {
        return;
    }
    {
        let mut state = runtime();
        if !session_token_is_current(token, state.generation, replacement_active())
            || !state.degraded_pending
        {
            return;
        }
        state.degraded_pending = false;
        state.degraded_attempts = 0;
        state.degraded_restart = true;
    }
    start_degraded_reconcile_for("ExplorerResponsive", token);
}

/// Primary and every secondary tray must have a responsive owning thread.
/// Checking only `Shell_TrayWnd` misses a hung secondary Explorer taskbar.
fn explorer_trays_responding() -> bool {
    let Some(primary) = native_tray::try_acquire() else {
        return false;
    };
    if !primary.is_valid_primary() {
        return false;
    }
    // SAFETY: read-only responsiveness query for the validated shell tray.
    if unsafe { IsHungAppWindow(primary.hwnd as HWND) } != 0 {
        return false;
    }
    native_tray::find_secondary_leases().iter().all(|tray| {
        // SAFETY: a stale lease cannot confirm the availability of this tray.
        tray.is_valid() && unsafe { IsHungAppWindow(tray.hwnd as HWND) } == 0
    })
}

fn start_degraded_reconcile(reason: &str) {
    start_degraded_reconcile_for(reason, replacement_generation());
}

fn start_degraded_reconcile_for(reason: &str, token: u64) {
    let token = {
        let state = runtime();
        if !session_token_is_current(token, state.generation, replacement_active())
            || DEGRADED_ACTIVE.swap(true, Ordering::SeqCst)
        {
            return;
        }
        drop(state);
        token
    };
    log::event("DegradedStart", &[("reason", reason.to_owned())]);
    if let Err(error) = thread::Builder::new()
        .name("opentaskbar-degraded-reconcile".into())
        .spawn(move || {
            let _active = DegradedActiveGuard(token);
            {
                let mut state = runtime();
                if session_token_is_current(token, state.generation, replacement_active()) {
                    state.degraded_spawn_failures = 0;
                }
            }
            while session_token_still_current(token) {
                {
                    let mut state = runtime();
                    if !session_token_is_current(token, state.generation, replacement_active()) {
                        break;
                    }
                    if state.degraded_restart {
                        state.degraded_restart = false;
                    }
                    drop(state);
                }
                let decision = run_degraded_reconcile_step_for(token);
                if !decision.should_retry {
                    if decision.exhausted {
                        let unavailable = !explorer_trays_responding();
                        let mut state = runtime();
                        if session_token_is_current(token, state.generation, replacement_active())
                            && !state.degraded_restart
                        {
                            state.degraded_pending = unavailable;
                        }
                    }
                    break;
                }
                if !sleep_while_active(u64::from(decision.delay_ms), token) {
                    break;
                }
            }
        })
    {
        {
            let mut state = runtime();
            DEGRADED_ACTIVE.store(false, Ordering::Release);
            if replacement_active() {
                state.degraded_spawn_failures = state.degraded_spawn_failures.saturating_add(1);
                state.degraded_pending = state.degraded_spawn_failures < 3;
                if session_token_is_current(token, state.generation, replacement_active()) {
                    state.degraded_restart = false;
                }
            }
        }
        log::warn(format!("Could not start taskbar reconciliation: {error}"));
    }
}

// ---- WinEvent shell hooks -------------------------------------------------------

const EVENT_OBJECT_CREATE: u32 = 0x8000;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_REORDER: u32 = 0x8004;
const EVENT_SYSTEM_DESKTOPSWITCH: u32 = 0x0020;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

type WinEventProc = unsafe extern "system" fn(HANDLE, u32, HWND, i32, i32, u32, u32);

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        hmod: HMODULE,
        callback: Option<WinEventProc>,
        id_process: u32,
        id_thread: u32,
        flags: u32,
    ) -> HANDLE;
    fn UnhookWinEvent(hook: HANDLE) -> i32;
}

/// Stored as a plain fn pointer in a mutex instead of a `*mut ()` + transmute:
/// a fn pointer is `Send`/`Copy`, needs no cast, and cannot dangle for the
/// lifetime of the process-owned hook.
static SHELL_CHANGE_CALLBACK: Mutex<Option<fn()>> = Mutex::new(None);
static HOOKS_INSTALLED: AtomicBool = AtomicBool::new(false);
static HOOK_INSTALL_PENDING: AtomicBool = AtomicBool::new(false);
/// True while the WinEvent pump thread is alive (until `UnhookWinEvent` returns).
static SHELL_HOOK_RUNNING: AtomicBool = AtomicBool::new(false);
/// Thread id of the WinEvent pump, so shutdown can post `WM_QUIT` to it.
static SHELL_HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
/// Join handle of the WinEvent pump. Kept so real shutdown can confirm the
/// thread exited instead of only waiting for its running flag.
static SHELL_HOOK_JOIN: Mutex<Option<thread::JoinHandle<()>>> = Mutex::new(None);
/// Set by `uninstall_shell_hooks` so a concurrent install stops before entering `GetMessageW`.
static HOOK_STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Raw WinEvent handle. The pump thread installs each one and unhooks it exactly
/// once when its message loop ends, so sharing them through a mutex is safe.
struct HookHandle(HANDLE);

// SAFETY: the handle is immutable once installed and closed only by the
// owning message-pump thread via `uninstall_win_event_hook`.
unsafe impl Send for HookHandle {}
unsafe impl Sync for HookHandle {}

static HOOK_HANDLE: Mutex<Vec<HookHandle>> = Mutex::new(Vec::new());

/// Test-only seam for `SetWinEventHook` failure: the 20/40 hide budgets and the
/// 45-attempt degraded budget depend on this hook, so a failed installation
/// must leave `HOOKS_INSTALLED` false and remain retryable.
#[cfg(test)]
static FORCE_HOOK_FAILURE: AtomicBool = AtomicBool::new(false);

/// Real hook state, not a "we tried once" flag.
pub fn are_shell_hooks_installed() -> bool {
    HOOKS_INSTALLED.load(Ordering::SeqCst)
}

fn set_shell_change_callback(callback: Option<fn()>) {
    if let Ok(mut slot) = SHELL_CHANGE_CALLBACK.lock() {
        *slot = callback;
    }
}

/// The app callback registered by [`install_shell_hooks`]. Retained across
/// hook uninstall/reinstall cycles so a later `begin_replacement` can
/// restore the exact watcher the app asked for; only real shutdown (via
/// [`shutdown_shell_hooks`]) or an explicit `set_shell_change_callback(None)`
/// drops it.
#[cfg(test)]
fn registered_shell_change_callback() -> Option<fn()> {
    SHELL_CHANGE_CALLBACK.lock().ok().and_then(|slot| *slot)
}

/// Bounded in-process retry budget for installing the WinEvent watcher:
/// three attempts with short backoff between them, never an open-ended loop
/// on the caller's thread.
pub const SHELL_HOOK_INSTALL_MAX_ATTEMPTS: u32 = 3;
/// How long one install attempt may take to publish `HOOKS_INSTALLED`
/// before it counts as failed and the bounded retry spends its next attempt.
const SHELL_HOOK_INSTALL_WAIT_MS: u64 = 250;
const SHELL_HOOK_INSTALL_POLL_MS: u64 = 5;
/// Upper bound real shutdown waits for the hook pump thread to unhook itself.
const SHELL_HOOK_STOP_TIMEOUT_MS: u64 = 1500;

/// Backoff after a failed install attempt, or `None` once the bounded budget
/// is spent. Pure so the retry policy is unit-testable without real threads.
#[must_use]
pub const fn shell_hook_install_retry_delay_ms(failed_attempt: u32) -> Option<u64> {
    match failed_attempt {
        1 => Some(50),
        2 => Some(150),
        _ => None,
    }
}

/// Default reaction to a tray create/show event: a new Explorer instance needs
/// the full two-pass reconcile; a re-shown tray of the *same* instance only
/// needs the bounded hide-retry timer (20/40 attempts).
fn on_shell_tray_change() {
    // Before `configure_replacement` or after `end_replacement_session` there is
    // no active replacement session: do not arm any background budget or re-hide.
    if !replacement_active() || runtime().config.dock_hwnd == 0 {
        return;
    }
    // Any shell tray create/show may be a restarted Explorer or a new
    // per-monitor taskbar: drop cached discovery before re-reading it. Per-use
    // validation remains the safety net for events this best-effort hook misses.
    native_tray::invalidate_discovery_cache();
    let Some(tray) = native_tray::try_acquire() else {
        start_degraded_reconcile("ShellChange");
        return;
    };
    let (replaced, old_hwnd, old_pid) = {
        let state = runtime();
        (
            should_re_register_taskbar(
                state.registered_hwnd != 0,
                state.registered_hwnd,
                state.registered_pid,
                tray.hwnd,
                tray.pid,
            ),
            state.registered_hwnd,
            state.registered_pid,
        )
    };
    if replaced {
        // The trigger matters forensically: a tray identity change is what
        // makes the reconcile below clear and re-register the AppBar, and
        // without the old/new pair a lost work-area reservation cannot be
        // attributed after the fact.
        log::event(
            "TrayIdentityChanged",
            &[
                ("old_hwnd", format!("{old_hwnd:#x}")),
                ("old_pid", old_pid.to_string()),
                ("new_hwnd", format!("{:#x}", tray.hwnd)),
                ("new_pid", tray.pid.to_string()),
            ],
        );
        // The hook must never perform synchronous AppBar calls. The existing
        // bounded worker handles the new Explorer generation.
        restart_degraded_reconcile("TaskbarCreated");
    } else {
        let stable = runtime().hide_stable_settle;
        if hide_shown_tray_immediately(stable) {
            // Hide off the hook thread: the retry worker runs its first hide
            // observation immediately instead of the hook blocking on Win32.
            start_hide_retry_now(stable);
        } else {
            start_hide_retry(stable);
        }
        // The retry worker still confirms the tray stays hidden.
    }
}

/// Invokes the built-in reconcile driver and the app callback, containing any
/// panic: unwinding across an `extern "system"` WinEvent callback is undefined
/// behaviour and would abort the process, so the hook must swallow it.
fn invoke_shell_change_callback() {
    let _ = std::panic::catch_unwind(on_shell_tray_change);
    let callback = SHELL_CHANGE_CALLBACK.lock().ok().and_then(|slot| *slot);
    if let Some(callback) = callback {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(callback));
    }
}

unsafe extern "system" fn on_shell_event(
    _hook: HANDLE,
    event: u32,
    hwnd: HWND,
    object_id: i32,
    _child_id: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_SYSTEM_DESKTOPSWITCH {
        // Window membership changes for every HWND on a desktop switch.
        crate::tracker::invalidate_virtual_desktop_membership();
        crate::window_events::note_change();
        return;
    }
    if matches!(event, EVENT_OBJECT_HIDE | EVENT_OBJECT_REORDER) {
        // Top-level visibility/z-order changed: window-set caches must refresh.
        if object_id == 0 {
            crate::window_events::note_change();
        }
        return;
    }
    if object_id != 0
        || hwnd.is_null()
        || (event != EVENT_OBJECT_CREATE && event != EVENT_OBJECT_SHOW)
    {
        return;
    }
    if event == EVENT_OBJECT_SHOW {
        crate::window_events::note_change();
    }
    let mut class_buffer = [0u16; 64];
    // SAFETY: bounded UTF-16 buffer on a live window from the OS hook.
    let length =
        unsafe { GetClassNameW(hwnd, class_buffer.as_mut_ptr(), class_buffer.len() as i32) };
    if length <= 0 {
        return;
    }
    // Compared in place: this system-wide hook sees every window creation in the
    // session, so it must not allocate a `String` per event.
    if !is_shell_tray_class(&class_buffer[..length as usize]) {
        return;
    }
    invoke_shell_change_callback();
}

/// Case-insensitive ASCII comparison of a raw UTF-16 class name against
/// `expected`, without allocating.
fn utf16_eq_ignore_ascii_case(actual: &[u16], expected: &str) -> bool {
    fn fold(unit: u16) -> u16 {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
            unit + 32
        } else {
            unit
        }
    }
    let mut expected_units = expected.encode_utf16();
    for &unit in actual {
        match expected_units.next() {
            Some(other) if fold(unit) == fold(other) => {}
            _ => return false,
        }
    }
    expected_units.next().is_none()
}

/// True for the primary or a secondary Explorer taskbar window class.
fn is_shell_tray_class(class: &[u16]) -> bool {
    utf16_eq_ignore_ascii_case(class, "Shell_TrayWnd")
        || utf16_eq_ignore_ascii_case(class, "Shell_SecondaryTrayWnd")
}

/// WinEvent ranges the shell watcher subscribes to. `EVENT_OBJECT_DESTROY`
/// (`0x8001`) sits between CREATE and SHOW: one CREATE..SHOW range would wake
/// this thread cross-process for every window destruction only to discard it.
/// SHOW..REORDER covers show, hide and z-order changes, and the desktop-switch
/// range invalidates virtual-desktop membership.
const SHELL_HOOK_EVENT_RANGES: [(u32, u32); 3] = [
    (EVENT_OBJECT_CREATE, EVENT_OBJECT_CREATE),
    (EVENT_OBJECT_SHOW, EVENT_OBJECT_REORDER),
    (EVENT_SYSTEM_DESKTOPSWITCH, EVENT_SYSTEM_DESKTOPSWITCH),
];

/// Registers the OS hooks and publishes `HOOKS_INSTALLED` only when
/// `SetWinEventHook` returned a handle for every range. Kept separate from the
/// message pump so the failure path can be exercised directly by unit tests.
fn install_win_event_hook() -> bool {
    #[cfg(test)]
    if FORCE_HOOK_FAILURE.load(Ordering::SeqCst) {
        log::warn("Injected SetWinEventHook failure; shell hooks not installed.");
        return false;
    }
    let mut hooks = Vec::with_capacity(SHELL_HOOK_EVENT_RANGES.len());
    for (event_min, event_max) in SHELL_HOOK_EVENT_RANGES {
        // SAFETY: out-of-context hook; `on_shell_event` contains any callback panic
        // with `catch_unwind` before it can cross the FFI boundary.
        let hook = unsafe {
            SetWinEventHook(
                event_min,
                event_max,
                std::ptr::null_mut(),
                Some(on_shell_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_null() {
            for installed in hooks {
                // SAFETY: a hook this thread installed above and never published.
                unsafe {
                    UnhookWinEvent(installed);
                }
            }
            log::warn("SetWinEventHook failed; Explorer-restart reconcile is disabled for now.");
            return false;
        }
        hooks.push(hook);
    }
    if let Ok(mut slot) = HOOK_HANDLE.lock() {
        slot.extend(hooks.into_iter().map(HookHandle));
    }
    HOOKS_INSTALLED.store(true, Ordering::SeqCst);
    true
}

fn uninstall_win_event_hook() {
    HOOKS_INSTALLED.store(false, Ordering::SeqCst);
    let handles = HOOK_HANDLE
        .lock()
        .map(|mut slot| std::mem::take(&mut *slot))
        .unwrap_or_default();
    for hook in handles {
        // SAFETY: the hook handle is owned by this thread.
        unsafe {
            UnhookWinEvent(hook.0);
        }
    }
}

/// Installs an out-of-context WinEvent watcher for `Shell_TrayWnd` creation and
/// show events on a dedicated message-pump thread. The callback must be cheap
/// and non-blocking: it normally just queues a bounded reconcile pass.
/// Idempotent: a repeat call (or one racing an in-flight install) only
/// refreshes the registered callback and never spawns a second pump thread.
pub fn install_shell_hooks(on_shell_change: fn()) {
    set_shell_change_callback(Some(on_shell_change));
    spawn_shell_hook_thread_once();
}

/// Spawns the hook pump thread unless the hooks are already installed or an
/// install is in flight. Returns whether the hooks are installed or an
/// install attempt is now running; a failed spawn leaves both flags clear
/// so the next call can retry.
fn spawn_shell_hook_thread_once() -> bool {
    if HOOKS_INSTALLED.load(Ordering::SeqCst) || HOOK_INSTALL_PENDING.swap(true, Ordering::SeqCst) {
        return HOOKS_INSTALLED.load(Ordering::SeqCst)
            || HOOK_INSTALL_PENDING.load(Ordering::SeqCst);
    }
    HOOK_STOP_REQUESTED.store(false, Ordering::SeqCst);
    SHELL_HOOK_RUNNING.store(true, Ordering::SeqCst);
    let spawned = std::thread::Builder::new()
        .name("opentaskbar-shell-events".into())
        .spawn(|| {
            struct RunningGuard;
            impl Drop for RunningGuard {
                fn drop(&mut self) {
                    SHELL_HOOK_THREAD.store(0, Ordering::SeqCst);
                    SHELL_HOOK_RUNNING.store(false, Ordering::Release);
                    HOOK_INSTALL_PENDING.store(false, Ordering::Release);
                }
            }
            let _running = RunningGuard;
            let mut message: MSG = unsafe { std::mem::zeroed() };
            // Force OS message queue creation before publishing our thread ID
            // so `PostThreadMessageW(WM_QUIT)` from `uninstall_shell_hooks`
            // never races a queue-less thread.
            // SAFETY: owned MSG on this thread's message queue.
            unsafe {
                PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            }
            // SAFETY: plain thread-id query.
            SHELL_HOOK_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
            if HOOK_STOP_REQUESTED.load(Ordering::SeqCst) || !install_win_event_hook() {
                return;
            }
            HOOK_INSTALL_PENDING.store(false, Ordering::Release);
            // A teardown that raced the hook installation is observed here.
            // SAFETY: owned MSG on this thread's message queue.
            while HOOKS_INSTALLED.load(Ordering::SeqCst)
                && !HOOK_STOP_REQUESTED.load(Ordering::SeqCst)
                && unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0
            {
                // SAFETY: message was retrieved from our own queue.
                unsafe {
                    DispatchMessageW(&message);
                }
            }
            uninstall_win_event_hook();
        });
    match spawned {
        Ok(handle) => {
            if let Ok(mut slot) = SHELL_HOOK_JOIN.lock() {
                // A previous pump already exited; dropping its finished handle
                // detaches nothing.
                *slot = Some(handle);
            }
        }
        Err(err) => {
            log::warn(format!(
                "Shell-event hook thread could not be started: {err}"
            ));
            HOOK_INSTALL_PENDING.store(false, Ordering::Release);
            SHELL_HOOK_RUNNING.store(false, Ordering::Release);
            return false;
        }
    }
    true
}

/// Bounded wait for one install attempt: succeeds as soon as the pump thread
/// publishes `HOOKS_INSTALLED`, fails fast when the thread exits without
/// installing (so the retry does not burn the whole wait), and gives up at
/// the deadline either way.
fn wait_for_shell_hook_install(wait_ms: u64) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_millis(wait_ms);
    loop {
        if are_shell_hooks_installed() {
            return true;
        }
        let install_in_flight = HOOK_INSTALL_PENDING.load(Ordering::Acquire)
            || SHELL_HOOK_RUNNING.load(Ordering::Acquire);
        if !install_in_flight {
            return false;
        }
        if std::time::Instant::now() >= deadline {
            return are_shell_hooks_installed();
        }
        std::thread::sleep(Duration::from_millis(SHELL_HOOK_INSTALL_POLL_MS));
    }
}

/// Guarantees the WinEvent watcher is installed, reinstalling it (with the
/// callback registered by [`install_shell_hooks`]) when a previous teardown
/// or a failed first install left it missing. Idempotent when already
/// installed. Installation failures are retried in-process with bounded
/// backoff ([`shell_hook_install_retry_delay_ms`]); if the budget is spent
/// the hooks stay uninstalled and retryable by the next call. Returns the
/// real installed state.
pub(crate) fn ensure_shell_hooks_installed() -> bool {
    if are_shell_hooks_installed() {
        return true;
    }
    for attempt in 1..=SHELL_HOOK_INSTALL_MAX_ATTEMPTS {
        spawn_shell_hook_thread_once();
        if wait_for_shell_hook_install(SHELL_HOOK_INSTALL_WAIT_MS) {
            return true;
        }
        if let Some(delay_ms) = shell_hook_install_retry_delay_ms(attempt) {
            log::warn(format!(
                "Shell-event hook install attempt {attempt} failed; retrying in {delay_ms} ms."
            ));
            std::thread::sleep(Duration::from_millis(delay_ms));
        }
    }
    log::error(
        "Shell-event hooks could not be installed after bounded retries; \
         Explorer-restart reconcile is unavailable until a later begin_replacement retries.",
    );
    are_shell_hooks_installed()
}

/// Stops the WinEvent watcher installed by [`install_shell_hooks`] and posts
/// `WM_QUIT` to the pump thread, which unhooks itself. The registered app
/// callback is retained so [`ensure_shell_hooks_installed`] can restore the
/// same watcher after an intermediate session teardown; only real shutdown
/// drops it (see [`shutdown_shell_hooks`]).
pub fn uninstall_shell_hooks() {
    HOOK_STOP_REQUESTED.store(true, Ordering::SeqCst);
    let thread_id = SHELL_HOOK_THREAD.swap(0, Ordering::SeqCst);
    HOOKS_INSTALLED.store(false, Ordering::SeqCst);
    if thread_id != 0 {
        // SAFETY: posting WM_QUIT to our own pump thread; failure (no queue
        // yet) is covered by the HOOK_STOP_REQUESTED / HOOKS_INSTALLED checks.
        unsafe {
            PostThreadMessageW(thread_id, WM_QUIT, 0, 0);
        }
    }
}

/// A bounded worker wait can expire inside a native AppBar call. A restore
/// started before those writers exit cannot authorize a clean shutdown.
pub(crate) fn replacement_workers_stopped() -> bool {
    // Intermediate teardown keeps the hook installed with replacement inactive.
    // Final shutdown must wait for the pump itself, not its published thread ID.
    let state = runtime();
    (!state.shutting_down || !SHELL_HOOK_RUNNING.load(Ordering::Acquire))
        && !replacement_active()
        && !HIDE_RETRY_ACTIVE.load(Ordering::Acquire)
        && !DEGRADED_ACTIVE.load(Ordering::Acquire)
        && state.shell_operations == 0
}

/// Real-shutdown hook teardown: uninstalls the watcher, drops the app
/// callback registration and waits (bounded) for the pump thread to leave.
/// Intermediate session teardowns must not call this, they keep the hooks
/// installed so a later `begin_replacement` resumes Explorer-restart
/// reconcile without a process restart.
pub(crate) fn shutdown_shell_hooks() {
    uninstall_shell_hooks();
    set_shell_change_callback(None);
    let deadline = std::time::Instant::now() + Duration::from_millis(SHELL_HOOK_STOP_TIMEOUT_MS);
    while SHELL_HOOK_RUNNING.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(WORKER_SLEEP_SLICE_MS));
    }
    join_shell_hook_thread(SHELL_HOOK_RUNNING.load(Ordering::Acquire));
}

/// Joins the pump thread once its running flag cleared. `SHELL_HOOK_RUNNING`
/// is cleared inside the thread's last drop, so the join only confirms exit
/// and returns promptly; if the thread is still running at the deadline the
/// handle is dropped exactly like before instead of blocking shutdown past
/// `SHELL_HOOK_STOP_TIMEOUT_MS`.
fn join_shell_hook_thread(still_running: bool) {
    let handle = SHELL_HOOK_JOIN.lock().ok().and_then(|mut slot| slot.take());
    let Some(handle) = handle else {
        return;
    };
    if still_running {
        log::warn("Shell-event hook thread did not stop within the shutdown deadline; detaching.");
        return;
    }
    if handle.join().is_err() {
        log::warn("Shell-event hook thread panicked before exit.");
    }
}

#[cfg(test)]
#[path = "../tests/unit/session_tests.rs"]
mod tests;
