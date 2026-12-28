//! Explorer taskbar hiding, restoration, exact delta AppBar reservation, and
//! native Windows shell shortcut triggers (Start, Search, Task View).
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)] // best-effort filesystem/registration cleanup
#![allow(clippy::undocumented_unsafe_blocks)] // legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use opentaskbar_core::log;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect,
    MonitorFromWindow,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VK_CONTROL, VK_LEFT, VK_LWIN,
    VK_MENU, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows_sys::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABS_AUTOHIDE, SEE_MASK_FLAG_NO_UI, SEE_MASK_HMONITOR,
    SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHELLEXECUTEINFOW_0, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetSystemMetrics, HWND_BROADCAST, IsWindow, IsWindowVisible,
    RegisterWindowMessageW, SM_CMONITORS, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW,
    SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SendNotifyMessageW, SetWindowPos, ShowWindow, ShowWindowAsync,
};

use crate::{appbar, flyout_writer, journal, modifiers, native_tray, session, watchdog};

/// `TrayHost.SelfBroadcastWParam` / `RestoreBroadcastWParam`: the dock must
/// not mistake its own restore broadcast for an icon-collection ping.
const SELF_BROADCAST_WPARAM: usize = 1;
const RESTORE_BROADCAST_WPARAM: usize = 2;

static REGISTERED_APPBAR: AtomicUsize = AtomicUsize::new(0);
// A second removal must wait for the first result before treating an empty
// registration as proof that the shell reservation was removed.
static APPBAR_REMOVAL: Mutex<()> = Mutex::new(());
static BROADCAST_SEQUENCE: AtomicUsize = AtomicUsize::new(0);
/// Prevents duplicate restore/cleanup passes when both a UI exit handler and
/// `main()` invoke `end_replacement()`. Reset by `begin_replacement()`.
static END_REPLACEMENT_DONE: AtomicBool = AtomicBool::new(false);
/// Set once a real final-shutdown restore is verified and settled (or when no
/// restore was owed at shutdown). Reset by `begin_replacement()`.
///
/// Final shutdown intentionally leaves `taskbar-state.txt` on disk so the
/// out-of-process watchdog can re-verify after exit; tracking verified final
/// shutdown separately prevents subsequent `end_replacement()` calls from
/// re-running Explorer restore and allows the app to clear its forensic
/// `shutdown-in-progress.txt` marker on clean exit.
static FINAL_SHUTDOWN_VERIFIED: AtomicBool = AtomicBool::new(false);
/// Result of the most recent restore attempt. Kept internal because app call
/// sites use `restore_from_journal()` as a statement; only `end_replacement`
/// consumes it to authorize the clean-exit signal.
static LAST_RESTORE_VERIFIED: AtomicBool = AtomicBool::new(false);
/// Marks "no replacement baseline recorded by this process".
const NO_BASELINE: u32 = u32::MAX;
/// The taskbar state recorded when this process began replacing the taskbar.
/// Kept in memory as well as in the journal: the journal can vanish (watchdog,
/// manual cleanup) and a visible tray carrying *our* auto-hide state would then
/// be mistaken for the user's own setting and restored on exit.
static SESSION_BASELINE: AtomicU32 = AtomicU32::new(NO_BASELINE);
/// Cached physical pixel height of Explorer's non-auto-hidden bottom taskbar
/// (0 when unknown or when the native taskbar is not docked at the bottom edge).
static NATIVE_BOTTOM_HEIGHT_PX: AtomicI32 = AtomicI32::new(0);

/// `TaskbarCreated` broadcasts carry a source tag in `wParam`, matching reference
/// `TrayHost.BroadcastTaskbarCreated(source)`.
#[must_use]
pub fn broadcast_wparam(source: &str) -> usize {
    if source.eq_ignore_ascii_case("restore") {
        RESTORE_BROADCAST_WPARAM
    } else {
        SELF_BROADCAST_WPARAM
    }
}

use opentaskbar_core::wide;

fn find_primary_tray() -> HWND {
    // Never act on a fake Shell_TrayWnd owned by OpenTaskbar itself.
    native_tray::find().map_or(std::ptr::null_mut(), |lease| lease.hwnd as HWND)
}

/// Explorer only draws extra `Shell_SecondaryTrayWnd` bars on multi-monitor
/// setups, so single-monitor systems skip the full `EnumWindows` scan behind
/// [`native_tray::find_secondary_leases`] on every 800 ms hide pass.
fn has_secondary_trays() -> bool {
    // SAFETY: plain display metric query.
    unsafe { GetSystemMetrics(SM_CMONITORS) > 1 }
}

/// Shows or hides every secondary Explorer taskbar. Returns whether any tray
/// actually needed the requested transition, so callers can distinguish
/// "requested an async hide" from "everything was already hidden".
fn set_secondary_trays_visible(visible: bool) -> bool {
    if !has_secondary_trays() {
        return false;
    }
    let cmd = if visible { SW_SHOWNOACTIVATE } else { SW_HIDE };
    let mut changed = false;
    for lease in native_tray::find_secondary_leases() {
        if !lease.is_valid() {
            continue;
        }
        // SAFETY: lease-validated Explorer-owned secondary taskbar. Hiding uses
        // `ShowWindowAsync` so a busy Explorer cannot stall the dock poll timer.
        unsafe {
            if !visible && IsWindowVisible(lease.hwnd as HWND) != 0 {
                ShowWindowAsync(lease.hwnd as HWND, cmd);
                changed = true;
            } else if visible && IsWindowVisible(lease.hwnd as HWND) == 0 {
                ShowWindow(lease.hwnd as HWND, cmd);
                changed = true;
            }
        }
    }
    changed
}

/// Whether any live secondary Explorer taskbar is currently visible. Used by
/// hide enforcement so a hidden primary cannot settle the retry while a
/// secondary tray is still on screen.
fn secondary_trays_visible() -> bool {
    if !has_secondary_trays() {
        return false;
    }
    native_tray::find_secondary_leases().iter().any(|lease| {
        lease.is_valid() &&
        // SAFETY: lease-validated Explorer-owned secondary taskbar.
        unsafe { IsWindowVisible(lease.hwnd as HWND) } != 0
    })
}

pub fn get_taskbar_state() -> u32 {
    appbar::get_state("GetState") & appbar::SUPPORTED_STATE_MASK
}

fn hidden_secondary_tray() -> bool {
    has_secondary_trays()
        && native_tray::find_secondary_leases().iter().any(|lease| {
            lease.is_valid() &&
            // SAFETY: lease-validated Explorer-owned secondary taskbar.
            unsafe { IsWindowVisible(lease.hwnd as HWND) } == 0
        })
}

/// Keeps crash recovery behind a hidden taskbar. Called from the dock's poll
/// timer; costs one liveness query while everything is fine. A watchdog that
/// was ended from outside is started again, and if that fails the taskbar is
/// handed back. Returns `false` when that ended the replacement.
pub fn keep_recovery_armed() -> bool {
    if !session::replacement_active() || watchdog::is_armed() {
        return true;
    }
    log::warn("The watchdog is gone; starting it again.");
    heal_journal();
    watchdog::arm();
    if watchdog::is_armed() {
        return true;
    }
    log::error("No crash recovery available; restoring the native taskbar.");
    teardown_replacement();
    false
}

/// Whether this process has anything to give back. Without a takeover the
/// taskbar is not ours to show: the user may keep it hidden with another tool.
fn owes_restore() -> bool {
    session_baseline().is_some()
        || journal::has_pending()
        || watchdog::is_armed()
        || REGISTERED_APPBAR.load(Ordering::SeqCst) != 0
}

/// `IsNativeTaskbarVisible`: primary *and* every secondary tray must be
/// visible before a journal may be deleted.
fn native_taskbar_is_visible() -> bool {
    let Some(tray) = native_tray::try_acquire() else {
        return false;
    };
    if !tray.is_valid_primary() {
        return false;
    }
    // SAFETY: lease-validated Explorer taskbar.
    if unsafe { IsWindowVisible(tray.hwnd as HWND) } == 0 {
        return false;
    }
    if !has_secondary_trays() {
        return true;
    }
    // Deliberately the plain visibility test: this answers "is Explorer's UI
    // up right now" for journal staleness, and a stricter presentation rule
    // here could discard the user's saved taskbar state at takeover time.
    native_tray::find_secondary_leases()
        .iter()
        .all(|lease| !lease.is_valid() || unsafe { IsWindowVisible(lease.hwnd as HWND) } != 0)
}

/// Startup may be acknowledged only while recovery is armed and every
/// observed native tray is hidden. A missing primary tray is unverified.
pub fn replacement_is_verified() -> bool {
    if !session::replacement_active() || journal::read_state_valid().is_none() {
        return false;
    }
    let Some(primary) = native_tray::try_acquire() else {
        return false;
    };
    if !primary.is_valid_primary() {
        return false;
    }
    // SAFETY: The primary and secondary HWNDs are checked against their leases.
    (unsafe { IsWindowVisible(primary.hwnd as HWND) == 0 })
        && native_tray::find_secondary_leases()
            .iter()
            .all(|tray| tray.is_valid() && unsafe { IsWindowVisible(tray.hwnd as HWND) == 0 })
}

/// Journal + live shell state, applying stale-journal detection. This replaces
/// the old `unwrap_or(2)` guess: default state is 0 (visible taskbar).
pub fn active_state() -> u32 {
    journal::effective_state(get_taskbar_state(), native_taskbar_is_visible())
}

pub(crate) fn replacement_baseline() -> u32 {
    // A live replacement can briefly see a visible tray during Explorer recovery.
    // Keep using the pre-replacement state recorded by this session.
    session_baseline()
        .or_else(journal::read_state_valid)
        .unwrap_or_else(active_state)
}

fn session_baseline() -> Option<u32> {
    let state = SESSION_BASELINE.load(Ordering::SeqCst);
    (state != NO_BASELINE).then_some(state & journal::SUPPORTED_STATE_MASK)
}

/// Resolve a restore without treating an unavailable shell query as state zero.
/// A live session's baseline takes precedence over the dock's current state.
#[must_use]
pub const fn restore_target(
    session_baseline: Option<u32>,
    journal_state: Option<u32>,
    current_state: Option<u32>,
    visible: bool,
) -> Option<u32> {
    if let Some(state) = session_baseline {
        return Some(state & journal::SUPPORTED_STATE_MASK);
    }
    match (journal_state, current_state) {
        (Some(saved), Some(current)) => Some(journal::resolve_state(saved, visible, current)),
        (Some(saved), None) => Some(saved & journal::SUPPORTED_STATE_MASK),
        (None, Some(current)) => Some(current & journal::SUPPORTED_STATE_MASK),
        (None, None) => None,
    }
}

/// Rewrites a recovery journal that disappeared while this session still hides
/// the taskbar, so a crash after that point restores the user's state.
pub(crate) fn heal_journal() {
    if let Some(state) = session_baseline()
        && journal::read_state_valid().is_none()
    {
        let _ = journal::write_state(state);
    }
}

pub fn set_taskbar_state(state: u32) -> bool {
    // GetState -> SETSTATE -> GetState, no fake HWND fallback when Explorer is absent.
    appbar::set_and_verify_state(state, "SetState")
}

/// Returns Explorer's currently reserved bottom taskbar strip height in physical pixels.
pub fn native_bottom_taskbar_height_px() -> i32 {
    let mut data = appbar::create_data(0);
    // SAFETY: properly sized APPBARDATA for ABM_GETTASKBARPOS through the
    // hung-probe choke point.
    let ok = appbar::send(appbar::ABM_GETTASKBARPOS, &mut data, "GetTaskbarPos");
    if ok == 0 || data.uEdge != ABE_BOTTOM {
        return 0;
    }
    (data.rc.bottom - data.rc.top).max(0)
}

/// Minimum and maximum logical DIP thickness accepted for a native bottom taskbar.
/// When Explorer's taskbar is auto-hidden, `ABM_GETTASKBARPOS` can report a 2 px
/// edge strip; rejecting collapsed or implausibly large measurements prevents
/// `DockHeightMode::Fill` from collapsing the dock.
const MIN_NATIVE_TASKBAR_DIPS: f32 = 24.0;
const MAX_NATIVE_TASKBAR_DIPS: f32 = 160.0;

fn taskbar_height_dips(height_px: i32, dpi: u32) -> Option<f32> {
    if height_px <= 0 || dpi == 0 {
        return None;
    }
    let dips = height_px as f32 * 96.0 / dpi as f32;
    (dips.is_finite() && (MIN_NATIVE_TASKBAR_DIPS..=MAX_NATIVE_TASKBAR_DIPS).contains(&dips))
        .then_some(dips)
}

/// Returns the native taskbar thickness in logical DIPs, independent of which
/// monitor's dock is being sized.
pub fn native_bottom_taskbar_height_dips() -> Option<f32> {
    let height_px = native_bottom_taskbar_height_px();
    let tray = find_primary_tray();
    let dpi = if tray.is_null() {
        0
    } else {
        // SAFETY: `find_primary_tray` returns the current Explorer taskbar lease.
        unsafe { GetDpiForWindow(tray) }
    };
    taskbar_height_dips(height_px, dpi)
}

/// Samples Explorer's live bottom taskbar height when it represents a real
/// non-collapsed bottom bar (rejecting the 2 px auto-hide strip) and updates
/// the session cache. Returns `0` when the native taskbar is not on the bottom
/// edge or is currently collapsed.
pub(crate) fn capture_native_bottom_height() -> i32 {
    let height_px = native_bottom_taskbar_height_px();
    if height_px <= 0 {
        NATIVE_BOTTOM_HEIGHT_PX.store(0, Ordering::Release);
        return 0;
    }
    let tray = find_primary_tray();
    let dpi = if tray.is_null() {
        0
    } else {
        // SAFETY: `find_primary_tray` returns the current Explorer taskbar lease.
        unsafe { GetDpiForWindow(tray) }
    };
    if taskbar_height_dips(height_px, dpi).is_some() {
        NATIVE_BOTTOM_HEIGHT_PX.store(height_px, Ordering::Release);
        height_px
    } else {
        // The live measurement was rejected (collapsed strip, implausible
        // size): drop any cached height so later decisions re-measure
        // instead of trusting a pre-change monitor/DPI value forever.
        NATIVE_BOTTOM_HEIGHT_PX.store(0, Ordering::Release);
        0
    }
}

/// Returns the best known physical pixel height of Explorer's non-auto-hidden
/// bottom taskbar without toggling Explorer's state.
pub(crate) fn known_native_bottom_taskbar_height_px() -> i32 {
    let cached = NATIVE_BOTTOM_HEIGHT_PX.load(Ordering::Acquire);
    if cached > 0 {
        return cached;
    }
    if (get_taskbar_state() & ABS_AUTOHIDE) == 0 {
        return capture_native_bottom_height();
    }
    0
}

/// Commits the exact delta bottom strip needed beyond Explorer's existing
/// bottom reservation (or full strip when Explorer released its strip via
/// [`session::releases_native_strip`]). Reasserting QUERYPOS/SETPOS on every
/// call (also when the same HWND is already registered) heals a stale
/// work-area strip left behind by a previous Explorer instance or settings edit.
fn commit_bottom_appbar(dock_hwnd: usize, desired_total_px: i32) -> bool {
    if dock_hwnd == 0 {
        return false;
    }
    let strip_px = desired_total_px.max(0);
    if strip_px == 0 {
        return unregister_appbar();
    }

    // No ABN_* WndProc is registered by the Rust dock (reconcile is driven by
    // WinEvent hooks), so advertise no callback message instead of a dead one.
    if REGISTERED_APPBAR.load(Ordering::SeqCst) != dock_hwnd {
        if !unregister_appbar() {
            return false;
        }
        let mut abd = appbar::create_data(dock_hwnd);
        if appbar::send(appbar::ABM_NEW, &mut abd, "Register") != 0 {
            REGISTERED_APPBAR.store(dock_hwnd, Ordering::SeqCst);
        }
        // ABM_NEW can fail while Explorer still tracks this HWND as an
        // AppBar, e.g. an ABM_REMOVE during ClearRegistration did not land,
        // leaving a stale server-side registration that makes every later
        // ABM_NEW fail. Fall through to QUERYPOS/SETPOS instead of aborting:
        // they reassert the strip on the existing registration, and success
        // below re-tracks the HWND. Without this a single failed REMOVE
        // stranded the work area at zero thickness until the dock restarted.
    }

    let mut abd = appbar::create_data(dock_hwnd);
    // SAFETY: querying primary screen dimensions.
    let (scr_w, scr_h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let requested = RECT {
        left: 0,
        top: (scr_h - strip_px).max(0),
        right: scr_w,
        bottom: scr_h,
    };
    abd.uEdge = ABE_BOTTOM;
    abd.rc = requested;
    if appbar::send(appbar::ABM_QUERYPOS, &mut abd, "Register/QUERYPOS") == 0 {
        unregister_appbar();
        return false;
    }
    let Some(delta_rc) = appbar::bottom_delta_rect(abd.rc, requested) else {
        clear_appbar_registration();
        if abd.rc.bottom < requested.top {
            // An existing bottom reservation (e.g. Explorer's un-released 48 px
            // strip after a transient `ABM_GETTASKBARPOS` failure) is taller than
            // the dock; fail so reconcile/rollback retries cleanly instead of
            // leaving an uncovered wallpaper gap above the dock.
            return false;
        }
        // Explorer's hidden bottom strip already matches `requested.top` exactly.
        return true;
    };
    abd.rc = delta_rc;
    if appbar::send(appbar::ABM_SETPOS, &mut abd, "Register/SETPOS") == 0 {
        unregister_appbar();
        return false;
    }
    // Re-track even when ABM_NEW failed above: a successful SETPOS proves
    // Explorer holds (or accepted) this HWND's registration, so the next
    // commit must skip ABM_NEW rather than fail against the stale entry.
    REGISTERED_APPBAR.store(dock_hwnd, Ordering::SeqCst);
    true
}

/// Reserves exactly the dock's height at the bottom of the primary monitor.
pub fn register_bottom_appbar(dock_hwnd: usize, desired_total_px: i32) -> bool {
    if dock_hwnd == 0 || desired_total_px <= 0 {
        return false;
    }
    commit_bottom_appbar(dock_hwnd, desired_total_px)
}

fn run_after_recovery_journal<E>(
    journal_valid: bool,
    write_journal: impl FnOnce() -> Result<(), E>,
    start_replacement: impl FnOnce(),
) -> Result<(), E> {
    if !journal_valid {
        write_journal()?;
    }
    start_replacement();
    Ok(())
}

fn remove_registration(registered: &AtomicUsize, remove: impl FnOnce(usize) -> bool) -> bool {
    let hwnd = registered.swap(0, Ordering::SeqCst);
    if hwnd == 0 {
        return true;
    }
    if remove(hwnd) {
        return true;
    }
    // A failed liveness probe skips the shell call. Retain the owner so a
    // later restore can retry instead of forgetting a live reservation.
    let _ = registered.compare_exchange(0, hwnd, Ordering::SeqCst, Ordering::SeqCst);
    false
}

fn unregister_appbar() -> bool {
    let _removal = APPBAR_REMOVAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    remove_registration(&REGISTERED_APPBAR, |hwnd| {
        let mut abd = appbar::create_data(hwnd);
        appbar::send(appbar::ABM_REMOVE, &mut abd, "Unregister") != 0
    })
}

pub fn ensure_hidden() -> bool {
    // Once shutdown has torn the session down, no caller (dock poll timer,
    // hide-retry worker, reconcile) may hide Explorer's taskbar again.
    let Some(_operation) = session::begin_shell_operation(session::replacement_generation()) else {
        return false;
    };
    let mut hid = false;
    let tray = find_primary_tray();
    if !tray.is_null() {
        // SAFETY: checking visibility and asynchronously hiding Explorer's
        // primary taskbar so a momentarily busy shell never blocks `TIMER_POLL`.
        unsafe {
            if IsWindowVisible(tray) != 0 {
                ShowWindowAsync(tray, SW_HIDE);
                hid = true;
            }
        }
    }
    hid |= set_secondary_trays_visible(false);
    hid
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplacementStart {
    Started,
    ShellPending,
    Unavailable,
}

pub fn begin_replacement(
    dock_hwnd: usize,
    auto_hide: bool,
    desired_total_px: i32,
) -> ReplacementStart {
    if session::shutdown_started() || !session::shell_restore_idle() {
        return ReplacementStart::Unavailable;
    }
    if desired_total_px < 0 {
        if session::replacement_active() {
            teardown_replacement();
        }
        return ReplacementStart::Unavailable;
    }
    END_REPLACEMENT_DONE.store(false, Ordering::SeqCst);
    FINAL_SHUTDOWN_VERIFIED.store(false, Ordering::SeqCst);
    let prev = if session::replacement_active() {
        replacement_baseline()
    } else {
        let Some(current) = appbar::try_get_state("BeginReplacement/GetState") else {
            log::warn("Cannot determine the native taskbar state; replacement was not started.");
            return ReplacementStart::ShellPending;
        };
        journal::effective_state(current, native_taskbar_is_visible())
    };
    let journal_state = journal::read_state_valid();
    // A parseable journal from a previous (crashed) session can still be
    // stale: `prev` already resolved it against the live taskbar state, so
    // rewrite whenever the file does not hold exactly that resolved state;
    // otherwise this session's crash would restore the superseded bits.
    let journal_valid = journal_state == Some(prev & journal::SUPPORTED_STATE_MASK);
    if !session::replacement_active() {
        let Some(lease) = native_tray::try_acquire() else {
            return ReplacementStart::ShellPending;
        };
        // A hidden tray cannot supply a trustworthy baseline. Preserve the
        // prior journal and let recovery finish before a new takeover.
        if !native_tray::tray_is_presented(&lease) {
            log::warn("Cannot record native taskbar content while the tray is not presented.");
            return ReplacementStart::ShellPending;
        }
        // A restore shows every bar. One that something else keeps hidden would
        // then appear against the user's choice, so do not take over at all.
        if hidden_secondary_tray() {
            log::warn("A secondary taskbar is hidden already; replacement was not started.");
            return ReplacementStart::ShellPending;
        }
        let Some(content) = native_tray::replacement_content(&lease, prev & ABS_AUTOHIDE != 0)
        else {
            return ReplacementStart::ShellPending;
        };
        // Explorer may create the taskbar content after the tray itself.
        // Keep the native taskbar available until there is a usable baseline.
        if !native_tray::content_is_ready_for_replacement(content) {
            log::debug("Native taskbar content is not ready; replacement was deferred.");
            return ReplacementStart::ShellPending;
        }
        if let Err(error) = journal::write_content(content) {
            log::warn(format!("Could not record native taskbar content: {error}"));
            return ReplacementStart::Unavailable;
        }
    }
    let configured = std::cell::Cell::new(false);
    if let Err(err) = run_after_recovery_journal(
        journal_valid,
        || journal::write_state(prev),
        || {
            configured.set(session::configure_replacement(
                dock_hwnd,
                auto_hide,
                desired_total_px,
            ));
        },
    ) {
        opentaskbar_core::log::warn(format!(
            "Could not write taskbar-state recovery journal; refusing to replace the native taskbar: {err}"
        ));
        return ReplacementStart::Unavailable;
    }
    if !configured.get() {
        opentaskbar_core::log::warn(
            "Previous shell operations are still completing; leaving the native taskbar available.",
        );
        return ReplacementStart::Unavailable;
    }
    if session_baseline().is_none() {
        // `prev` already carries the stale-journal resolution; storing the raw
        // journal state here would resurrect a superseded auto-hide bit on
        // exit (issue #407).
        SESSION_BASELINE.store(prev & journal::SUPPORTED_STATE_MASK, Ordering::SeqCst);
    }
    if (prev & ABS_AUTOHIDE) == 0 {
        let _ = capture_native_bottom_height();
    }
    // The shell-hook drivers are armed only after the recovery journal is durable.
    // Record where Windows put its own flyouts *before* we anchor them. The
    // writer is a no-op unless `native_flyout_reposition` is enabled.
    flyout_writer::write_start();
    flyout_writer::write_search();
    flyout_writer::write_control_center();
    watchdog::arm();
    if !watchdog::is_armed() {
        // Fail closed: without a live watchdog a crash could leave the
        // native taskbar hidden with no recovery path. Refuse to replace
        // it rather than hiding it unprotected.
        opentaskbar_core::log::error(
            "Watchdog could not be armed; refusing to replace the native taskbar without crash recovery.",
        );
        teardown_replacement();
        return ReplacementStart::Unavailable;
    }
    // Guarantee the Explorer-restart watcher before hiding starts: an
    // intermediate teardown no longer uninstalls it, and a failed first
    // install (or a real-shutdown uninstall in a reused process) must not
    // silently lose reconcile for the rest of the process lifetime. The
    // install itself is idempotent and retries with bounded backoff.
    if !session::ensure_shell_hooks_installed() {
        // Deliberately not fail-closed, unlike the watchdog gate above: the
        // hooks only add Explorer-restart reconcile, while crash recovery
        // (journal + watchdog) stays armed either way. Without them the
        // failure direction is a visible native taskbar after an Explorer
        // restart, annoying, not stranded-hidden, and the next
        // `begin_replacement` retries the bounded install. Log it so the
        // dead watcher is diagnosable instead of silently absent.
        opentaskbar_core::log::warn(
            "Shell-event hooks unavailable; continuing replacement without \
             Explorer-restart reconcile. The bounded install retry runs again \
             on the next begin_replacement.",
        );
    }
    if !apply_appbar_height(dock_hwnd, auto_hide, desired_total_px, prev) {
        // Explorer can be busy or hung here (display wake, shell restart, or
        // even our own queued AppBar work). Restoring on the first skipped
        // call ended the replacement for good: nothing re-armed it later, so
        // the native taskbar stayed visible next to the dock (issue #598).
        // Keep the session armed and reuse the bounded degraded reconciler,
        // which re-asserts state, registration and hiding with backoff.
        opentaskbar_core::log::warn(
            "Explorer did not answer the AppBar calls; keeping the taskbar replacement armed and retrying.",
        );
        // Reconcile repairs state/registration; hide retry verifies the native
        // trays actually stayed hidden instead of trusting an async request.
        session::start_hide_retry(true);
        session::restart_degraded_reconcile("BeginReplacement");
        return ReplacementStart::Started;
    }
    // Bounded startup settle: 40 attempts / 10 consecutive clean passes.
    session::start_hide_retry(true);
    ReplacementStart::Started
}

/// Restores Explorer from the journal. The outcome is recorded internally for
/// `end_replacement` and is deliberately not returned: the existing app call
/// sites (startup heal, panic path and the live "Restore taskbar" action) use
/// this as a statement. A manual restore never signals the watchdog.
///
/// A dead process's AppBar registration cannot be removed here: the tracking
/// HWND is process-local and the native watchdog never sends `ABM_REMOVE`.
/// Whether Explorer drops a dead owner's registration by itself is verified
/// at runtime by [`log_work_area_after_restore`], not assumed.
pub fn restore_from_journal() {
    LAST_RESTORE_VERIFIED.store(false, Ordering::SeqCst);
    let Some(_guard) = session::begin_shell_restore() else {
        return;
    };
    restore_from_journal_owned();
}

pub(crate) fn restore_from_journal_owned() {
    LAST_RESTORE_VERIFIED.store(false, Ordering::SeqCst);
    // `ms = 0` hid how long the restore took. This measures the pass up to the
    // verified gate; the settle re-check is logged separately (Restore/Settled
    // or Restore/Unstable).
    let started = Instant::now();
    let can_commit = session::replacement_workers_stopped();
    let mut appbar_removed = unregister_appbar();
    // Flyouts are hosted by long-lived shell processes, so put them back first.
    let flyouts_restored = flyout_writer::restore_from_journal();
    // Default state 0, stale journal ignored when the tray is already visible
    // with a different state (reference ForceRestore) - unless this session
    // recorded the state itself, which a visible tray cannot override.
    let baseline = session_baseline();
    let current = if baseline.is_none() {
        appbar::try_get_state("Restore/GetState")
    } else {
        None
    };
    let Some(prev) = restore_target(
        baseline,
        journal::read_state_valid(),
        current,
        native_taskbar_is_visible(),
    ) else {
        // A failed probe is not a zero-valued user preference. Leave recovery
        // pending until the shell can report its state.
        log::warn("Cannot determine the taskbar state during restore.");
        return;
    };
    let saved_content = journal::read_content();
    let content = saved_content.unwrap_or(0);
    // When no content mask was recorded (older journal or missing file), still
    // try revealing classic taskbar children that belong to the verified tray.
    let reveal_mask = saved_content.unwrap_or(
        native_tray::START_CONTENT
            | native_tray::TASK_LIST_CONTENT
            | native_tray::TASK_BAND_CONTENT,
    );
    // Keep the whole lease (HWND + PID + class), not just the HWND: between
    // rounds Explorer may destroy its tray and the OS recycle the handle to
    // an unrelated visible window, whose visibility must never authorize
    // deleting the journal or signalling the watchdog clean exit.
    let mut final_content: Option<u32> = None;
    let (ok, verified) = match native_tray::try_acquire() {
        None => (false, false),
        Some(lease) => {
            let tray = lease.hwnd as HWND;
            // Mirror `watchdog.c` RestoreNativeTaskbars: at most 3 rounds of
            // ABM_SETSTATE + SW_SHOW + SetWindowPos, requiring two consecutive
            // visible observations of both the tray and its recorded children.
            // There is NO sleep after the final round.
            let mut state_verified = false;
            let visible_verified =
                session::verify_restored_content_with(lease, session::RESTORE_ATTEMPTS, || {
                    if !lease.is_valid_primary() {
                        state_verified = false;
                        return false;
                    }
                    // A shell too busy to take the first removal still reserves
                    // the dock's strip, so ask again in every round.
                    appbar_removed = appbar_removed || unregister_appbar();
                    state_verified = set_taskbar_state(prev);
                    if !lease.is_valid_primary() {
                        state_verified = false;
                        return false;
                    }
                    // SAFETY: restoring Explorer's primary taskbar window with SWP_SHOWWINDOW | SWP_FRAMECHANGED.
                    unsafe {
                        ShowWindow(tray, SW_SHOW);
                        SetWindowPos(
                            tray,
                            std::ptr::null_mut(),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE
                                | SWP_NOSIZE
                                | SWP_NOZORDER
                                | SWP_NOACTIVATE
                                | SWP_SHOWWINDOW
                                | SWP_FRAMECHANGED,
                        );
                    }
                    set_secondary_trays_visible(true);
                    let observed = native_tray::primary_content(&lease, reveal_mask);
                    native_tray::content_is_restored(content, observed)
                });
            // One final reveal-free observation feeds the log only: a second query
            // could wait another 900 ms in the XAML UIA path.
            final_content = native_tray::primary_content(&lease, 0);
            // Explorer can re-apply its own taskbar state while the tray is
            // revealed (auto-hide in particular), so assert the recorded state
            // once more after the last reveal instead of trusting the value set
            // before it.
            let state_after_reveal = visible_verified && set_taskbar_state(prev);
            let ok = appbar_removed && state_verified && state_after_reveal && visible_verified;
            let verified = ok
                && can_commit
                && session::replacement_workers_stopped()
                && (saved_content.is_some() || !journal::has_pending())
                && lease.is_valid_primary();
            (ok, verified)
        }
    };
    opentaskbar_core::shell_result!(
        "Restore",
        "Journal",
        ok,
        verified,
        ms = log::elapsed_ms(started),
        content = content,
        visible = visible_bits(final_content),
    );
    // Always publish the post-restore numbers: a verified restore can still be
    // followed by a wrong work area, and the old verified-only log made that
    // look healthy. This stays diagnostic - other AppBars may legitimately
    // reserve space, so it cannot be the success gate.
    log_work_area_after_restore(prev);
    // Never publish a clean-exit authorization here: a live "Restore taskbar"
    // action uses this same function, and must leave the watchdog armed. Only
    // `end_replacement` (the real shutdown path) publishes verification.
    // Never drop the only recovery clue while Explorer is still re-hiding the tray.
    if !verified {
        return;
    }
    // Before committing the journal/clean-exit authorization, re-check without
    // revealing: Explorer can re-hide the content right after the final reveal,
    // and the single sample above would then authorize deleting the only
    // recovery clue. On ambiguity both the journal and the watchdog authority
    // are kept.
    let settle_started = Instant::now();
    let mut last_visible: Option<u32> = None;
    let mut last_presented = false;
    let mut cause = "no-lease";
    let settled = native_tray::try_acquire().is_some_and(|lease| {
        cause = "budget-expired";
        session::verify_settled(
            session::RESTORE_SETTLE_ATTEMPTS,
            Duration::from_millis(session::HIDE_RETRY_SETTLE_SLEEP_MS),
            Instant::now() + Duration::from_millis(session::RESTORE_SETTLE_BUDGET_MS),
            || {
                if !lease.is_valid_primary() {
                    last_visible = None;
                    last_presented = false;
                    cause = "lease-dead";
                    return None;
                }
                last_visible = native_tray::primary_content(&lease, 0);
                last_presented = native_tray::tray_is_presented(&lease);
                let Some(bits) = last_visible else {
                    cause = "content-query-failed";
                    return None;
                };
                if !last_presented {
                    cause = "not-presented";
                    return Some(false);
                }
                if !native_tray::content_is_restored(content, Some(bits)) {
                    cause = "content-mismatch";
                    return Some(false);
                }
                if !session::secondary_trays_presented() {
                    cause = "secondary-not-presented";
                    return Some(false);
                }
                // Explorer can reapply auto-hide while the tray still looks
                // visible. Observe the saved state without setting it again.
                let observed = appbar::try_get_state("Restore/SettleState");
                if !appbar::state_verified(prev, observed) {
                    cause = if observed.is_some() {
                        "state-mismatch"
                    } else {
                        "state-query-failed"
                    };
                    return Some(false);
                }
                // The AppBar call can outlive the tray we just inspected.
                if !lease.is_valid_primary() {
                    cause = "lease-dead";
                    return None;
                }
                Some(true)
            },
        )
    });
    let commit = session::restore_commit(
        verified && settled,
        session::shutdown_started(),
        flyouts_restored,
    );
    if !settled {
        opentaskbar_core::shell_event!(
            "Restore/Unstable",
            cause = cause,
            content = content,
            visible = visible_bits(last_visible),
            presented = last_presented,
            ms = log::elapsed_ms(settle_started),
        );
        log::warn(
            "Restore did not settle; keeping the recovery journal and the watchdog authority.",
        );
        // Deliberately no `TaskbarCreated` broadcast: it can churn the very
        // content that just failed to settle. The next successful restore or
        // the watchdog broadcasts after its own verification.
        return;
    }
    opentaskbar_core::shell_event!(
        "Restore/Settled",
        visible = visible_bits(last_visible),
        presented = last_presented,
        ms = log::elapsed_ms(settle_started),
    );
    if commit.clear_journal {
        if let Err(error) = journal::clear() {
            log::warn(format!(
                "Could not clear the taskbar recovery journal: {error}"
            ));
            return;
        }
        SESSION_BASELINE.store(NO_BASELINE, Ordering::SeqCst);
    }
    // Final shutdown leaves the journal for the watchdog to verify again
    // after the process exits and queued shell messages have had time to run.
    if commit.authorize_exit {
        LAST_RESTORE_VERIFIED.store(true, Ordering::SeqCst);
    }
    broadcast_taskbar_created("restore");
}

/// Formats observed content bits for telemetry; `none` means no observation.
fn visible_bits(visible: Option<u32>) -> String {
    visible.map_or_else(|| "none".to_owned(), |bits| format!("{bits}"))
}

fn broadcast_taskbar_created(source: &str) {
    let msg_name = wide("TaskbarCreated");
    // SAFETY: notifying apps to re-register tray icons with Explorer.
    unsafe {
        let msg = RegisterWindowMessageW(msg_name.as_ptr());
        if msg != 0 {
            let sequence = BROADCAST_SEQUENCE.fetch_add(1, Ordering::Relaxed) + 1;
            SendNotifyMessageW(
                HWND_BROADCAST,
                msg,
                broadcast_wparam(source),
                sequence as isize,
            );
        }
    }
}

/// Records what the work area still reserves after a restore.
///
/// A previous process's AppBar registration cannot be removed from here:
/// `REGISTERED_APPBAR` is process-local and the native watchdog never sends
/// `ABM_REMOVE`. Whether Explorer drops a dead owner's registration is an
/// unverified platform assumption, so this event publishes the numbers a live
/// run needs (reserved vs. the taskbar's own thickness, the taskbar rect and
/// whether a tray is actually presented) instead of silently treating the work
/// area as released. It is diagnostic only: other AppBars may legitimately
/// reserve space, so it cannot decide success.
fn log_work_area_after_restore(restored_state: u32) {
    let presented =
        native_tray::try_acquire().is_some_and(|lease| native_tray::tray_is_presented(&lease));
    let mut data = appbar::create_data(0);
    // SAFETY: properly sized APPBARDATA for a read-only ABM_GETTASKBARPOS
    // through the hung-probe choke point.
    if appbar::send(
        appbar::ABM_GETTASKBARPOS,
        &mut data,
        "Restore/GetTaskbarPos",
    ) == 0
    {
        // Explorer did not answer (hung or absent): publish that instead of
        // staying silent exactly when the restore is least trustworthy.
        opentaskbar_core::shell_event!(
            "WorkAreaAfterRestore",
            cause = "no-taskbar-pos",
            state = restored_state,
            presented = presented
        );
        return;
    }
    let taskbar = data.rc;
    let edge = data.uEdge;
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    // SAFETY: `taskbar` is a screen rect filled by the shell and `info` is
    // sized for the call; both out-params are valid for this scope.
    let monitor = unsafe { MonitorFromRect(&taskbar, MONITOR_DEFAULTTONEAREST) };
    if monitor.is_null()
        || unsafe { GetMonitorInfoW(monitor, std::ptr::from_mut(&mut info).cast()) } == 0
    {
        return;
    }
    let (work, bounds) = (info.rcWork, info.rcMonitor);
    let (reserved, own) = match edge {
        ABE_TOP => (work.top - bounds.top, taskbar.bottom - taskbar.top),
        ABE_LEFT => (work.left - bounds.left, taskbar.right - taskbar.left),
        ABE_RIGHT => (bounds.right - work.right, taskbar.right - taskbar.left),
        _ => (bounds.bottom - work.bottom, taskbar.bottom - taskbar.top),
    };
    let reserved = reserved.max(0);
    let own = own.max(0);
    // Auto-hide leaves only the activation strip reserved; anything beyond it
    // is either another app's AppBar or a registration whose owner died.
    let expected = if restored_state & ABS_AUTOHIDE != 0 {
        2
    } else {
        own
    };
    let extra = (reserved - expected).max(0);
    opentaskbar_core::shell_event!(
        "WorkAreaAfterRestore",
        edge = edge,
        reserved = reserved,
        taskbar = own,
        extra = extra,
        state = restored_state,
        rect = format!(
            "{},{},{},{}",
            taskbar.left, taskbar.top, taskbar.right, taskbar.bottom
        ),
        presented = presented
    );
    if extra > 2 {
        log::warn(format!(
            "Work area still reserves {extra} px beyond the taskbar at edge {edge} after a \
             restore; a dead owner's AppBar may still be registered and only an Explorer \
             restart drops it."
        ));
    }
}

/// Clears the stale work-area reservation registered against a taskbar that no
/// longer exists. Called by `TaskbarCreated` before the fresh registration.
pub fn clear_appbar_registration() {
    let _removal = APPBAR_REMOVAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let hwnd = REGISTERED_APPBAR.swap(0, Ordering::SeqCst);
    clear_detached_appbar(hwnd);
}

/// A stale recovery pass must never remove a newer dock's registration.
pub(crate) fn clear_appbar_registration_for(hwnd: usize) {
    let _removal = APPBAR_REMOVAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if hwnd != 0
        && REGISTERED_APPBAR
            .compare_exchange(hwnd, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    {
        clear_detached_appbar(hwnd);
    }
}

fn clear_detached_appbar(hwnd: usize) {
    if hwnd == 0 {
        return;
    }
    let mut abd = appbar::create_data(hwnd);
    // Zero-thickness SETPOS releases the old strip before ABM_REMOVE.
    abd.rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    appbar::send(appbar::ABM_SETPOS, &mut abd, "ClearRegistration/SETPOS");
    if appbar::send(appbar::ABM_REMOVE, &mut abd, "ClearRegistration/REMOVE") == 0 {
        opentaskbar_core::log::warn(format!(
            "AppBar ABM_REMOVE did not land for hwnd {hwnd:#x}; keeping local tracking so the next commit reasserts via QUERYPOS/SETPOS"
        ));
        // The remove did not land (Explorer busy/recreating its tray, the
        // send gate also reports 0 without calling SHAppBarMessage when the
        // probe times out). Explorer therefore likely still tracks this
        // HWND, and every later ABM_NEW would fail against that stale
        // registration. Keep the HWND tracked so the next commit skips
        // ABM_NEW and reasserts the strip via QUERYPOS/SETPOS instead of
        // stranding the work area at zero thickness until restart.
        let _ = REGISTERED_APPBAR.compare_exchange(0, hwnd, Ordering::SeqCst, Ordering::SeqCst);
    }
}

/// Pure classification of one hide-enforcement observation.
#[must_use]
pub const fn classify_hide_observation(
    has_taskbar: bool,
    was_visible: bool,
    hid: bool,
) -> session::HideObservation {
    if !has_taskbar {
        session::HideObservation::MissingTaskbar
    } else if !was_visible {
        session::HideObservation::AlreadyHidden
    } else if hid {
        session::HideObservation::HidVisible
    } else {
        session::HideObservation::StillVisible
    }
}

/// Live observation consumed by `session::run_hide_retry_step`.
pub fn hide_observation() -> session::HideObservation {
    let Some(tray) = native_tray::try_acquire() else {
        return session::HideObservation::MissingTaskbar;
    };
    // SAFETY: lease-validated Explorer taskbar; `ensure_hidden` revalidates.
    let was_visible =
        unsafe { IsWindowVisible(tray.hwnd as HWND) != 0 } || secondary_trays_visible();
    let hid = was_visible && ensure_hidden();
    classify_hide_observation(true, was_visible, hid)
}

/// Distinguishes an intermediate in-process teardown from final process exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FinishKind {
    Intermediate,
    FinalShutdown,
}

/// Pure policy for skipping a redundant [`finish_replacement`] pass.
///
/// Once a final shutdown restore has been verified, later shutdown paths (for
/// example `dock::run` teardown and `main()` final cleanup) must skip even
/// though `taskbar-state.txt` stays on disk for the watchdog's post-exit check.
/// An unverified intermediate teardown or failed first shutdown attempt still
/// allows a real final shutdown call to retry while the journal is pending.
#[must_use]
pub(crate) const fn should_skip_redundant_finish(
    already_done: bool,
    kind: FinishKind,
    final_verified: bool,
    journal_pending: bool,
) -> bool {
    let final_shutdown = matches!(kind, FinishKind::FinalShutdown);
    already_done && (final_verified || !(final_shutdown && journal_pending))
}

/// Pure policy for clearing the app's forensic `shutdown-in-progress.txt`
/// marker once [`end_replacement`] returns.
///
/// Clears the marker when no recovery journal is pending or when the final
/// shutdown restore has already been verified (leaving the journal solely for
/// the watchdog's post-exit double-check). Unverified or crashed shutdowns keep
/// the marker intact.
#[must_use]
pub const fn should_clear_shutdown_marker(
    journal_pending: bool,
    final_shutdown_verified: bool,
) -> bool {
    !journal_pending || final_shutdown_verified
}

/// True when the current process has verified its final-shutdown taskbar
/// restore (or owed no restore at shutdown).
#[must_use]
pub fn final_shutdown_verified() -> bool {
    FINAL_SHUTDOWN_VERIFIED.load(Ordering::SeqCst)
}

fn finish_replacement(wait_for_workers: bool, final_shutdown: bool) {
    // Always tear the replacement session down first (hide timers and
    // reconcile workers) before restoring: otherwise the SHOW event of the
    // restore re-arms the hide timer and the taskbar disappears again. The
    // shell hooks may stay installed across an intermediate teardown, their
    // handler no-ops while no session is active, and only a real shutdown
    // uninstalls them, still before the restore so no late hook event can
    // race it.
    if final_shutdown {
        session::begin_shutdown();
    }
    if wait_for_workers {
        session::end_replacement_session();
    } else {
        session::abort_replacement_session();
    }
    if final_shutdown {
        session::shutdown_shell_hooks();
    }
    // Idempotent: a second shutdown path (e.g. ContextAction::Exit followed by
    // main() cleanup) must not run a redundant journal restore once a final
    // shutdown restore has already been verified, even though the journal file
    // stays on disk for the watchdog. An earlier unverified teardown or failed
    // restore still gets one fresh attempt during final shutdown.
    let already_done = END_REPLACEMENT_DONE.swap(true, Ordering::SeqCst);
    let kind = if final_shutdown {
        FinishKind::FinalShutdown
    } else {
        FinishKind::Intermediate
    };
    if should_skip_redundant_finish(
        already_done,
        kind,
        FINAL_SHUTDOWN_VERIFIED.load(Ordering::SeqCst),
        journal::has_pending(),
    ) {
        return;
    }
    if !owes_restore() {
        let _ = flyout_writer::restore();
        if final_shutdown && !journal::has_pending() {
            FINAL_SHUTDOWN_VERIFIED.store(true, Ordering::SeqCst);
        }
        return;
    }
    // Restore first, verify second, signal third. The legacy notify call in
    // main.rs runs before this function and is intentionally a no-op.
    restore_from_journal();
    let verified = LAST_RESTORE_VERIFIED.swap(false, Ordering::SeqCst);
    let flyouts_restored = flyout_writer::restore();
    let fully_verified = verified && flyouts_restored && session::shell_restore_idle();
    watchdog::set_restore_verified(fully_verified);
    if final_shutdown {
        if fully_verified {
            FINAL_SHUTDOWN_VERIFIED.store(true, Ordering::SeqCst);
        }
        watchdog::notify_final_exit();
    } else {
        watchdog::notify_clean_exit();
    }
    // Do not leave a stale authorization for a later premature call.
    watchdog::set_restore_verified(false);
}

/// Real process shutdown: restores Explorer, signals the watchdog clean
/// exit and uninstalls the shell hooks. App exit paths call this.
pub fn end_replacement() {
    finish_replacement(true, true);
}

pub(crate) fn abort_replacement() {
    finish_replacement(false, false);
}

/// Intermediate in-process teardown (height-0 transition, watchdog-arm
/// failure): same restore and watchdog signalling as [`end_replacement`], but
/// the shell hooks stay installed so a later `begin_replacement` resumes
/// Explorer-restart reconcile without a process restart.
fn teardown_replacement() {
    finish_replacement(true, false);
}

// ---- Native Windows shell triggers ----

// Serialize injection so one worker cannot release another worker's Win key.
static CHORD_INJECTION: Mutex<()> = Mutex::new(());
/// Set once the dock is shutting down: no new chord may start after the final
/// held-key drain, or it could inject a keydown that outlives the process.
static CHORDS_STOPPED: AtomicBool = AtomicBool::new(false);

/// The Windows key must carry `KEYEVENTF_EXTENDEDKEY`; without it injected
/// keydowns are swallowed by Explorer's shell keyboard handling.
fn is_extended_key(vk: u16) -> bool {
    matches!(vk, VK_LWIN | VK_RWIN)
}

fn key_input(vk: u16, up: bool, extended: bool) -> INPUT {
    let mut flags = if up { KEYEVENTF_KEYUP } else { 0 };
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    // SAFETY: maps a virtual-key value without accessing caller memory.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_key(vk: u16, up: bool) -> bool {
    let input = key_input(vk, up, is_extended_key(vk));
    // SAFETY: one properly sized INPUT structure for SendInput.
    unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) == 1 }
}

/// Sends the keys with a ~20 ms down/up separation: a single batched
/// `SendInput` of all events makes Explorer treat Win-key chords as a single
/// synthetic press instead of a shell shortcut.
///
/// Every successful keydown/keyup is recorded in [`modifiers`]. If any
/// `SendInput` fails (partial keydown or keyup), the finally path drains the
/// tracker and injects key-ups for the still-held keys, so a stuck modifier
/// can never survive a failed chord.
pub(crate) fn send_chord(keys: &[u16]) -> bool {
    let _injection = CHORD_INJECTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if CHORDS_STOPPED.load(Ordering::Acquire) {
        return false;
    }
    // A prior failed synthetic UP is still owned. Release it before another
    // chord can generate a duplicate DOWN, or decline this shortcut if UIPI
    // continues to reject the release.
    if modifiers::held_count() != 0 {
        release_held_keys_locked();
        if modifiers::held_count() != 0 {
            log::warn("Deferring shell chord: a synthetic key-up is still pending.");
            return false;
        }
    }
    inject_chord(keys)
}

fn inject_chord(keys: &[u16]) -> bool {
    if keys.is_empty() {
        return false;
    }
    let mut ok = true;
    // Only keys this chord actually pressed may be released: a failed keydown
    // must never send a key-up for a modifier the user is physically holding.
    let mut pressed: Vec<u16> = Vec::with_capacity(keys.len());

    for &vk in keys {
        if !send_key(vk, false) {
            ok = false;
            break;
        }
        modifiers::note_down(vk);
        pressed.push(vk);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    // Reverse key-ups, always attempted even if a keydown or keyup failed.
    for &vk in pressed.iter().rev() {
        if send_key(vk, true) {
            modifiers::note_up(vk);
        } else {
            ok = false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    if !ok {
        // send_chord already holds CHORD_INJECTION.
        release_held_keys_locked();
    }
    ok
}

fn spawn_shortcut(action: impl FnOnce() + Send + 'static) -> bool {
    // The dock thread owns the low-level hooks and must keep pumping messages
    // while SendInput and the inter-key delays run.
    match std::thread::Builder::new()
        .name("opentaskbar-shell-shortcut".into())
        .stack_size(256 * 1024)
        .spawn(action)
    {
        Ok(_) => true,
        Err(err) => {
            log::warn(format!("Could not start shell shortcut worker: {err}"));
            false
        }
    }
}

fn schedule_chord<const N: usize>(keys: [u16; N]) -> bool {
    spawn_shortcut(move || {
        if !send_chord(&keys) {
            log::warn(format!("Could not inject shell shortcut {keys:?}."));
        }
    })
}

/// Releases every key still tracked as held by an injected chord and clears
/// the tracker. Wire this to the session-unlock handler (alongside
/// `session::install_shell_hooks`) so a lock that swallowed key-ups cannot
/// leave Win/Ctrl/Alt stuck down. Safe to call repeatedly: a second call with
/// nothing held is a no-op.
pub fn release_held_keys() {
    // Session lock/unlock may race a worker sending a chord. Never drain
    // that worker's in-flight keys before its own matching key-ups.
    let _injection = CHORD_INJECTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    release_held_keys_locked();
}

/// Final shutdown drain: stops new chords, waits for an in-flight chord to
/// finish (bounded by its few key events) and releases every synthetic key it
/// still tracks. Without this, a chord interrupted by process exit could leave
/// Win/Ctrl/Alt logically down for the rest of the user's session.
pub fn release_held_keys_for_shutdown() {
    CHORDS_STOPPED.store(true, Ordering::Release);
    let _injection = CHORD_INJECTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    release_held_keys_locked();
}

fn release_held_keys_locked() {
    // Keep unsuccessful releases in the ledger. Taking the whole Vec before
    // SendInput discarded exactly the failed UP needed on the next cleanup.
    let held = modifiers::held_for_release();
    if !held.is_empty() {
        log::info(format!("Releasing {} synthetic shell key(s).", held.len()));
    }
    for vk in held {
        if send_key(vk, true) {
            modifiers::note_up(vk);
        } else {
            log::warn(format!(
                "Could not release owned synthetic key 0x{vk:02X}; retaining for retry."
            ));
        }
    }
}

const SEARCH_CHORD: [u16; 2] = [VK_LWIN, b'S' as u16];
const SEARCH_MODIFIER_WAIT: Duration = Duration::from_millis(250);
const SEARCH_POLL_INTERVAL: Duration = Duration::from_millis(20);
static SEARCH_OPEN: Mutex<()> = Mutex::new(());
static SEARCH_REQUEST: AtomicUsize = AtomicUsize::new(0);

pub fn cancel_search_open() {
    SEARCH_REQUEST.fetch_add(1, Ordering::AcqRel);
}

fn poll_search_condition(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        std::thread::sleep(SEARCH_POLL_INTERVAL.min(remaining));
    }
}

fn search_modifiers_released() -> bool {
    [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
        .into_iter()
        // SAFETY: queries the current down state of valid virtual keys.
        .all(|vk| unsafe { GetAsyncKeyState(i32::from(vk)) >= 0 })
}

fn try_search_chord(
    modifiers_released: impl FnOnce() -> bool,
    send: impl FnOnce() -> bool,
    verify: impl FnOnce() -> bool,
) -> bool {
    modifiers_released() && send() && verify()
}

fn search_is_visible_on_owner_monitor(owner_hwnd: usize) -> bool {
    // SAFETY: monitor queries tolerate a destroyed owner or Search HWND.
    let monitor = unsafe { MonitorFromWindow(owner_hwnd as HWND, MONITOR_DEFAULTTONULL) };
    !monitor.is_null()
        && crate::flyout_reposition::active_search_window().is_some_and(|hwnd| unsafe {
            MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONULL) == monitor
        })
}

fn launch_search_protocol(owner_hwnd: usize) -> bool {
    let uri = wide("ms-search:");
    // SAFETY: initialize this shortcut worker for shell protocol activation.
    // The default request uses the NUL-terminated URI and an optional owner
    // checked by IsWindow. The request and URI live through ShellExecuteExW.
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let owner = owner_hwnd as HWND;
        let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONULL);
        let mut request = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI
                | SEE_MASK_NOASYNC
                | if monitor.is_null() {
                    0
                } else {
                    SEE_MASK_HMONITOR
                },
            Anonymous: SHELLEXECUTEINFOW_0 { hMonitor: monitor },
            hwnd: if IsWindow(owner) != 0 {
                owner
            } else {
                std::ptr::null_mut()
            },
            lpFile: uri.as_ptr(),
            nShow: SW_SHOW,
            ..Default::default()
        };
        let launched = ShellExecuteExW(&mut request) != 0;
        if initialized {
            CoUninitialize();
        }
        launched
    }
}

/// Opens Windows Search on a worker so input and shell hooks can keep pumping.
pub fn open_search_with_owner(owner_hwnd: usize) {
    let generation = SEARCH_REQUEST
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    spawn_shortcut(move || {
        let current = || {
            SEARCH_REQUEST.load(Ordering::Acquire) == generation
                // SAFETY: only a live originating Dock can request a shell action.
                && unsafe { IsWindow(owner_hwnd as HWND) != 0 }
        };
        let Ok(_request) = SEARCH_OPEN.lock() else {
            log::warn("Windows Search request lock was poisoned.");
            return;
        };
        // The anchor worker transfers the active host between displays.
        // Sending Win+S here would toggle that same keyboard host closed.
        if !current() || crate::flyout_reposition::active_search_window().is_some() {
            return;
        }
        let finished = || !current() || search_is_visible_on_owner_monitor(owner_hwnd);
        let mut sent = false;
        let verified = try_search_chord(
            || {
                poll_search_condition(SEARCH_MODIFIER_WAIT, || {
                    !current() || search_modifiers_released()
                })
            },
            || {
                sent = current() && send_chord(&SEARCH_CHORD);
                sent
            },
            || poll_search_condition(Duration::from_millis(500), finished),
        );
        if sent {
            if !verified {
                log::warn("Windows Search input was sent but the target monitor was not verified.");
            }
        } else if current() {
            if !launch_search_protocol(owner_hwnd) {
                log::warn("Windows Search launch failed.");
            } else if !poll_search_condition(Duration::from_millis(900), finished) {
                log::warn(
                    "Windows Search launch was accepted but the target monitor was not verified.",
                );
            }
        }
    });
}

pub fn open_task_view() {
    schedule_chord([VK_LWIN, VK_TAB]);
}

pub fn show_desktop() {
    schedule_chord([VK_LWIN, u16::from(b'D')]);
}

pub fn open_run_dialog() {
    schedule_chord([VK_LWIN, u16::from(b'R')]);
}

pub fn previous_desktop() {
    schedule_chord([VK_CONTROL, VK_LWIN, VK_LEFT]);
}

pub fn next_desktop() {
    schedule_chord([VK_CONTROL, VK_LWIN, VK_RIGHT]);
}

/// Propagates a live auto-hide/height settings change into the shell replacement
/// session and heals Explorer's current state in one call. Never rebuilds the
/// dock or re-arms hooks: a later `TaskbarCreated` / degraded reconcile reads
/// the updated config instead of stale startup values.
pub fn update_replacement_settings(dock_hwnd: usize, auto_hide: bool, desired_total_px: i32) {
    update_appbar_height(dock_hwnd, auto_hide, desired_total_px);
}

/// Applies a changed replacement configuration without restoring Explorer's taskbar.
/// Reasserts both the state and work-area reservation when the config changes.
pub fn update_appbar_height(dock_hwnd: usize, auto_hide: bool, desired_total_px: i32) {
    if desired_total_px < 0 {
        if session::replacement_active() {
            teardown_replacement();
        }
        return;
    }
    if session::update_replacement_config(dock_hwnd, auto_hide, desired_total_px)
        && !apply_appbar_height(
            dock_hwnd,
            auto_hide,
            desired_total_px,
            replacement_baseline(),
        )
    {
        // Same transient-Explorer case as begin_replacement: keep the session
        // and let the bounded degraded reconciler retry the new geometry.
        opentaskbar_core::log::warn(
            "Explorer did not answer the AppBar height update; keeping the taskbar replacement armed and retrying.",
        );
        session::start_hide_retry(true);
        session::restart_degraded_reconcile("UpdateHeight");
    }
}

pub(crate) fn apply_appbar_height(
    dock_hwnd: usize,
    auto_hide: bool,
    desired_total_px: i32,
    prev: u32,
) -> bool {
    // Startup and settings updates also publish shell state. Track them just
    // like hook reconciles so shutdown cannot verify a restore while one is
    // still inside a shell call.
    let Some(_operation) = session::begin_shell_operation(session::replacement_generation()) else {
        return false;
    };
    let native_h = known_native_bottom_taskbar_height_px();
    let releases = session::releases_native_strip(auto_hide, desired_total_px, native_h);
    let desired = session::reconcile_desired_state(prev, releases);
    if auto_hide {
        if !appbar::set_and_verify_state(desired, "UpdateHeight/State") {
            return false;
        }
        // Temporarily enable Explorer's ABS_AUTOHIDE while our dock is in
        // auto-hide mode so Windows releases the ~48px bottom work-area strip
        // instead of leaving maximized windows stopped above empty wallpaper.
        // The recovery journal still holds `prev` for teardown/watchdog restore.
        // Zero the old rectangle first: a stale ABM_SETPOS can reserve the strip
        // independently of ABS_AUTOHIDE and survive an Explorer restart.
        clear_appbar_registration();
        ensure_hidden();
        return true;
    }
    if releases {
        if !appbar::set_and_verify_state(desired, "UpdateHeight/State") {
            return false;
        }
        if !commit_bottom_appbar(dock_hwnd, desired_total_px) {
            if !appbar::set_and_verify_state(prev, "UpdateHeight/Rollback") {
                log::warn(
                    "Could not verify taskbar state rollback after AppBar height update failure.",
                );
            }
            clear_appbar_registration();
            return false;
        }
        ensure_hidden();
        return true;
    }
    // Commit our AppBar delta *before* verifying Explorer's baseline state so
    // `rcWork` never jumps through a transient 0 px strip; then confirm Explorer's
    // live height did not grow past our dock (e.g. after a live DPI scale increase).
    if !commit_bottom_appbar(dock_hwnd, desired_total_px) {
        return false;
    }
    if !appbar::set_and_verify_state(desired, "UpdateHeight/State") {
        clear_appbar_registration();
        return false;
    }
    ensure_hidden();
    if desired_total_px > 0 && capture_native_bottom_height() > desired_total_px {
        if !appbar::set_and_verify_state(
            session::reconcile_desired_state(prev, true),
            "UpdateHeight/ReleaseShorter",
        ) {
            return false;
        }
        if !commit_bottom_appbar(dock_hwnd, desired_total_px) {
            clear_appbar_registration();
            return false;
        }
        ensure_hidden();
    }
    true
}

pub fn new_desktop() {
    schedule_chord([VK_CONTROL, VK_LWIN, u16::from(b'D')]);
}

/// Opens Windows 11 Quick Settings (Control Center).
pub fn open_control_center() {
    schedule_chord([VK_LWIN, u16::from(b'A')]);
}

/// Returns the shell shortcut that opens Notification Center on the given OS.
/// Windows 11 separates Notification Center (`Win+N`) from Quick Settings (`Win+A`),
/// while Windows 10 hosts notifications inside Action Center (`Win+A`).
fn notifications_chord(is_win11: bool) -> [u16; 2] {
    if is_win11 {
        [VK_LWIN, u16::from(b'N')]
    } else {
        [VK_LWIN, u16::from(b'A')]
    }
}

/// Returns `true` on Windows 11 or newer (version >= 10.0.22000), cached per process.
fn is_windows_11() -> bool {
    static IS_WIN11: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS_WIN11.get_or_init(|| {
        use windows_sys::Win32::System::SystemInformation::{
            OSVERSIONINFOEXW, VER_BUILDNUMBER, VER_MAJORVERSION, VER_MINORVERSION,
            VerSetConditionMask, VerifyVersionInfoW,
        };
        const VER_GREATER_EQUAL: u8 = 3;
        let mut info: OSVERSIONINFOEXW = unsafe { std::mem::zeroed() };
        info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOEXW>() as u32;
        info.dwMajorVersion = 10;
        info.dwMinorVersion = 0;
        info.dwBuildNumber = 22000;
        // SAFETY: pure bit packing of the version condition mask; no pointers involved.
        let mut mask: u64 = unsafe { VerSetConditionMask(0, VER_MAJORVERSION, VER_GREATER_EQUAL) };
        // SAFETY: same pure bit packing as above.
        mask = unsafe { VerSetConditionMask(mask, VER_MINORVERSION, VER_GREATER_EQUAL) };
        // SAFETY: same pure bit packing as above.
        mask = unsafe { VerSetConditionMask(mask, VER_BUILDNUMBER, VER_GREATER_EQUAL) };
        // SAFETY: `info` is properly initialized with its struct size.
        unsafe {
            VerifyVersionInfoW(
                &raw mut info,
                VER_MAJORVERSION | VER_MINORVERSION | VER_BUILDNUMBER,
                mask,
            ) != 0
        }
    })
}

pub fn open_notifications() {
    schedule_chord(notifications_chord(is_windows_11()));
}

/// Opens Windows' hidden background-apps tray overflow popup.
pub fn open_tray_overflow() {
    let win11_cls = wide("TopLevelWindowForOverflowXamlIsland");
    let win10_cls = wide("NotifyIconOverflowWindow");
    unsafe {
        let mut overflow = FindWindowW(win11_cls.as_ptr(), std::ptr::null());
        if overflow.is_null() {
            overflow = FindWindowW(win10_cls.as_ptr(), std::ptr::null());
        }
        if !overflow.is_null() && IsWindowVisible(overflow) != 0 {
            ShowWindow(overflow, SW_HIDE);
            return;
        }
    }
    // Trigger Explorer's native notification-area chevron via Win+B then Space.
    spawn_shortcut(|| {
        let _injection = CHORD_INJECTION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inject_chord(&[VK_LWIN, u16::from(b'B')]) {
            std::thread::sleep(std::time::Duration::from_millis(60));
            inject_chord(&[VK_SPACE]);
        }
    });
}

#[cfg(test)]
#[path = "../tests/unit/taskbar_tests.rs"]
mod tests;
