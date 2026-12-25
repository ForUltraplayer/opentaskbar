#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
#![allow(clippy::fn_params_excessive_bools)]
use crate::dock::flyouts::hide_dock_tooltip;
use crate::dock::*;

use opentaskbar_ui::motion::{Curve, MotionChannel};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Number of hidden docks eligible for edge reveal. Fullscreen-suppressed docks
/// are excluded so mouse motion in a video/game does not wake the dock UI.
static HIDDEN_DOCK_COUNT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Per-HWND edge-reveal set on the dock UI thread. Repeated evaluations and
    /// fullscreen transitions must not desync or leak `HIDDEN_DOCK_COUNT`.
    static HIDDEN_DOCK_HWNDS: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
}

pub(crate) fn hidden_dock_count() -> usize {
    HIDDEN_DOCK_COUNT.load(Ordering::Relaxed)
}

pub(crate) fn reset_hidden_dock_count() {
    HIDDEN_DOCK_HWNDS.with(|set| set.borrow_mut().clear());
    HIDDEN_DOCK_COUNT.store(0, Ordering::Relaxed);
}

fn sync_hidden_dock_count(hwnd: usize, hidden: bool) {
    if hwnd == 0 {
        if hidden {
            HIDDEN_DOCK_COUNT.fetch_add(1, Ordering::Relaxed);
        } else {
            HIDDEN_DOCK_COUNT
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    Some(n.saturating_sub(1))
                })
                .ok();
        }
        return;
    }
    let count = HIDDEN_DOCK_HWNDS.with(|set| {
        let mut set = set.borrow_mut();
        if hidden {
            set.insert(hwnd);
        } else {
            set.remove(&hwnd);
        }
        set.len()
    });
    HIDDEN_DOCK_COUNT.store(count, Ordering::Relaxed);
}

/// Pure auto-hide decision combining fullscreen suppression, Start-menu fallback,
/// Win-key reveal, edge hover, and Smart overlap.
///
/// - `win_key_hold` always reveals the dock, overriding both fullscreen and
///   `start_menu_fallback` so pressing Win when "Show dock on Windows key" is ON
///   reliably brings the dock back.
/// - Fullscreen owns the monitor's pointer input. Only the explicit Win-key
///   reveal can override it; passive edge/hover/drag state must not.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_auto_hide_should_hide(
    auto_hide: AutoHideMode,
    fullscreen_on_own_monitor: bool,
    start_menu_fallback: bool,
    pointer_busy: bool,
    at_edge: bool,
    overlap: bool,
    start_menu_open: bool,
    interaction_locked: bool,
    win_key_hold: bool,
) -> bool {
    if win_key_hold {
        return false;
    }
    if fullscreen_on_own_monitor {
        return true;
    }
    if start_menu_fallback {
        return true;
    }
    revealed_guard_should_hide(
        auto_hide,
        pointer_busy,
        at_edge,
        overlap,
        start_menu_open,
        interaction_locked,
        win_key_hold,
    )
}

/// Returns `true` when `tracking_mouse` is stale because Windows dropped
/// `WM_MOUSELEAVE` after the pointer already left the dock and preview.
#[must_use]
const fn should_reconcile_stale_mouse_tracking(
    tracking_mouse: bool,
    drag_active: bool,
    cursor_over_dock_or_preview: bool,
) -> bool {
    tracking_mouse && !drag_active && !cursor_over_dock_or_preview
}

/// Maximum duration an attention flash (`HSHELL_FLASH`) holds an auto-hidden
/// dock revealed before retracting on its own if ignored.
const ATTENTION_REVEAL_TIMEOUT: Duration = Duration::from_secs(15);

/// Returns `true` when an active attention flash should temporarily reveal an
/// auto-hidden dock (never over a fullscreen app or Start fallback).
#[must_use]
const fn attention_reveal_should_hold(
    enabled: bool,
    fullscreen_on_own_monitor: bool,
    start_menu_fallback: bool,
    has_recent_attention: bool,
) -> bool {
    enabled && !fullscreen_on_own_monitor && !start_menu_fallback && has_recent_attention
}

/// Checks whether a maximized window (`IsZoomed`) belongs to the dock's monitor.
/// Prevents a maximized window on Monitor 1 from falsely triggering Smart overlap
/// on Monitor 2. When `monitor_handle == 0` (synthetic single-monitor fallback),
/// all windows are treated as belonging to that monitor.
#[must_use]
pub(crate) const fn zoomed_window_matches_monitor(
    window_monitor: usize,
    dock_monitor: usize,
) -> bool {
    dock_monitor == 0 || window_monitor == dock_monitor
}

/// Edge reveal band check for both primary and secondary monitors (including
/// negative coordinates on monitors left of or above the primary display).
#[must_use]
pub(crate) fn cursor_at_monitor_edge(
    edge: DockEdge,
    monitor: &MonitorInfo,
    x: i32,
    y: i32,
    dpi: f32,
) -> bool {
    layout::is_at_edge_trigger(edge, monitor, x, y, dpi.max(0.5))
}

/// Pure hit-test policy. A dock that is hiding / hidden must be completely
/// transparent to pointer input - including the screen-edge band that the old
/// `hide_progress > 0.5` branch kept as `HTCLIENT`. Using the target flag (not
/// the slide progress) also makes the dock hittable again the instant a reveal
/// starts. An interactive drag that began while the dock was still visible
/// keeps its grab so drag/hover behaviour is unchanged.
#[must_use]
pub(crate) const fn dock_input_transparent(
    target_hidden: bool,
    drag_active: bool,
    resize_active: bool,
    scroll_pan_active: bool,
) -> bool {
    target_hidden && !(drag_active || resize_active || scroll_pan_active)
}

/// Requested native input/visibility state for the dock HWND. Tracked separately
/// from the real Win32 state so native calls only happen on transitions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NativeDockVisibility {
    /// Fully visible and accepting pointer input.
    Interactive,
    /// Visible but with `WS_EX_TRANSPARENT` set during the tuck/reveal slide.
    Passthrough,
    /// Removed from cross-process hit testing with `ShowWindow(SW_HIDE)`.
    Hidden,
}

/// True when the native dock HWND should be hidden with `ShowWindow(SW_HIDE)` so
/// it is completely removed from cross-process hit testing.
///
/// Fullscreen suppression takes priority over an active interaction: the existing
/// auto-hide policy already gives fullscreen ownership of the monitor's pointer
/// input in every mode (`resolve_auto_hide_should_hide`). Keeping a dock visible
/// under a fullscreen app just because a drag is still active would defeat that
/// policy and leave an invisible input blocker on screen. The hide path releases
/// capture and clears drag state, so no stuck grab survives.
///
/// Normal auto-hide hides the HWND once the tuck animation completes
/// (`hide_progress >= 0.99`), while `WS_EX_TRANSPARENT` keeps the HWND
/// click-through during the tuck itself.
#[must_use]
pub(crate) const fn dock_native_window_should_hide(
    target_hidden: bool,
    fullscreen_on_own_monitor: bool,
    hide_progress: f32,
    interaction_locked: bool,
) -> bool {
    if !target_hidden {
        return false;
    }
    if fullscreen_on_own_monitor {
        return true;
    }
    !interaction_locked && hide_progress >= 0.99
}

/// Single authoritative mapping from auto-hide inputs to the desired native HWND
/// state. Kept pure so the state machine can be tested without a real HWND.
///
/// `fullscreen_any_monitor` is `true` when a fullscreen app covers *some* monitor
/// of the current desktop. It only escalates an already hidden dock's
/// `Passthrough` to `Hidden`: `WS_EX_TRANSPARENT` is not cross-process
/// click-through for a topmost layered window, so a visually hidden dock must
/// remove its HWND whenever a fullscreen app (game/video) could receive the
/// clicks. It never changes the visual target or own-monitor reveal gating.
#[must_use]
pub(crate) const fn native_dock_visibility(
    target_hidden: bool,
    fullscreen_on_own_monitor: bool,
    hide_progress: f32,
    interaction_locked: bool,
    fullscreen_any_monitor: bool,
) -> NativeDockVisibility {
    if dock_native_window_should_hide(
        target_hidden,
        fullscreen_on_own_monitor,
        hide_progress,
        interaction_locked,
    ) {
        return NativeDockVisibility::Hidden;
    }
    // A hidden dock that still holds an interaction grab keeps its HWND
    // interactive until the grab ends, matching `dock_input_transparent`.
    if target_hidden && !interaction_locked {
        if fullscreen_any_monitor {
            return NativeDockVisibility::Hidden;
        }
        return NativeDockVisibility::Passthrough;
    }
    NativeDockVisibility::Interactive
}

/// Cached Win32 state for the dock HWND and its auxiliary Show Desktop corner.
/// Separating the desired state from the last successfully applied native state
/// prevents per-frame Win32 queries/writes and avoids committing failed calls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct NativeWindowCache {
    pub visibility: NativeDockVisibility,
    pub passthrough: Option<bool>,
    pub corner_visible: Option<bool>,
}

impl NativeWindowCache {
    pub(crate) const fn new_visible(corner_visible: bool) -> Self {
        Self {
            visibility: NativeDockVisibility::Interactive,
            passthrough: Some(false),
            corner_visible: Some(corner_visible),
        }
    }

    pub(crate) const fn invalidate(&mut self, currently_hidden: bool) {
        self.visibility = if currently_hidden {
            NativeDockVisibility::Hidden
        } else {
            NativeDockVisibility::Interactive
        };
        self.passthrough = None;
        self.corner_visible = None;
    }

    /// Reconciles the native window state against `desired` and `corner_visible`,
    /// invoking native callbacks only on actual transitions. Callbacks return
    /// `true` when the native post-condition is verified.
    pub(crate) fn reconcile(
        &mut self,
        desired: NativeDockVisibility,
        corner_visible: bool,
        mut apply_passthrough: impl FnMut(bool) -> bool,
        mut apply_hidden: impl FnMut(bool) -> bool,
        mut apply_corner_visible: impl FnMut(bool) -> bool,
    ) {
        let want_hidden = desired == NativeDockVisibility::Hidden;
        // Skip stripping `WS_EX_TRANSPARENT` when hiding (`SW_HIDE` removes the
        // window anyway); reconcile the style before showing again.
        let desired_passthrough = if want_hidden {
            self.passthrough
        } else {
            Some(desired == NativeDockVisibility::Passthrough)
        };

        if desired == self.visibility
            && desired_passthrough == self.passthrough
            && Some(corner_visible) == self.corner_visible
        {
            return;
        }

        if let Some(passthrough) = desired_passthrough
            && self.passthrough != Some(passthrough)
            && apply_passthrough(passthrough)
        {
            self.passthrough = Some(passthrough);
        }

        let was_hidden = self.visibility == NativeDockVisibility::Hidden;
        if want_hidden != was_hidden {
            if apply_hidden(want_hidden) {
                self.visibility = desired;
            }
        } else {
            // Interactive <-> Passthrough needs no ShowWindow call.
            self.visibility = desired;
        }

        if self.corner_visible != Some(corner_visible) && apply_corner_visible(corner_visible) {
            self.corner_visible = Some(corner_visible);
        }
    }
}

/// Pure policy for the Show Desktop corner layered HWND.
///
/// Its idle pixels use `alpha = 1` (visually invisible but hit-testable), so
/// it must be hidden whenever the dock HWND is removed from cross-process hit
/// testing (fullscreen suppression or completed auto-hide tuck).
#[must_use]
pub(crate) const fn show_desktop_corner_should_be_visible(
    show_desktop_button: bool,
    fullscreen_on_own_monitor: bool,
    dock_visibility: NativeDockVisibility,
) -> bool {
    show_desktop_button
        && !fullscreen_on_own_monitor
        && !matches!(dock_visibility, NativeDockVisibility::Hidden)
}

/// Pure policy for the low-level `WH_MOUSE_LL` edge reveal: a pointer moving in
/// the monitor's trigger band asks a hidden dock to come back. A dock that is
/// already revealed needs no work, so the UI-thread handler can skip it.
#[must_use]
pub(crate) const fn edge_reveal_requested(
    at_edge: bool,
    target_hidden: bool,
    fullscreen_on_own_monitor: bool,
) -> bool {
    at_edge && target_hidden && !fullscreen_on_own_monitor
}

/// Pure check: true only when a window rect has positive width and height.
/// Auxiliary `StartMenuExperienceHost` CoreWindows can briefly report a
/// `(0, 0, 0, 0)` rect whose origin maps to the primary monitor via
/// `MonitorFromWindow`; rejecting empty rects prevents poisoning Monitor 2.
#[must_use]
pub(crate) const fn window_rect_is_non_empty(left: i32, top: i32, right: i32, bottom: i32) -> bool {
    right > left && bottom > top
}

/// Resolves the monitor hosting a live, non-empty HWND, returning `0` (unknown)
/// for dead or zero-sized auxiliary shell windows.
#[must_use]
fn live_window_monitor(hwnd: usize) -> usize {
    if hwnd == 0 {
        return 0;
    }
    let handle = hwnd as HWND;
    // SAFETY: read-only Win32 window queries for a cached shell HWND.
    unsafe {
        if IsWindow(handle) == 0 {
            return 0;
        }
        let mut rc: RECT = std::mem::zeroed();
        if GetWindowRect(handle, &mut rc) == 0
            || !window_rect_is_non_empty(rc.left, rc.top, rc.right, rc.bottom)
        {
            return 0;
        }
        MonitorFromWindow(handle, MONITOR_DEFAULTTONEAREST) as usize
    }
}

/// True when the Start menu is open on the dock's own monitor. A closed menu
/// never matches. The `0` handles cover the synthetic single-monitor fallback
/// and an unknown Start HWND monitor: both match rather than dead-lock the
/// Win-key hold for every single-monitor user.
#[must_use]
pub(crate) const fn start_menu_matches_monitor(
    start_menu_open: bool,
    start_monitor: usize,
    dock_monitor: usize,
) -> bool {
    if !start_menu_open {
        return false;
    }
    dock_monitor == 0 || start_monitor == 0 || start_monitor == dock_monitor
}

/// Win-key hold: the short grace window or an open Start menu on this dock's
/// monitor keeps the dock revealed for the whole menu session, but only while
/// the setting is on. Holding through the open Start session also covers the
/// UIPI fallback — an elevated fullscreen app can block the low-level keyboard
/// hook entirely, while the WinEvent Start hook still fires — and the Windows 11
/// bottom-center Start that never anchors above the dock.
#[must_use]
pub(crate) const fn effective_win_key_hold(
    reveal_dock_on_win_key: bool,
    win_key_grace_active: bool,
    start_menu_open_on_own_monitor: bool,
) -> bool {
    reveal_dock_on_win_key && (win_key_grace_active || start_menu_open_on_own_monitor)
}

/// Multi-monitor scoping for the Win-key reveal: a dock that is not
/// fullscreen-suppressed arms exactly as before. A fullscreen-suppressed dock
/// only arms when the monitor that received the Win tap (the foreground
/// window's, else the cursor's) is its own, so pressing Win on Monitor 2 never
/// flashes the dock over a fullscreen game on Monitor 1.
#[must_use]
pub(crate) const fn should_arm_win_key_reveal_on_monitor(
    fullscreen_on_own_monitor: bool,
    target_monitor: usize,
    dock_monitor: usize,
) -> bool {
    if !fullscreen_on_own_monitor {
        return true;
    }
    dock_monitor == 0 || target_monitor == 0 || target_monitor == dock_monitor
}

/// Revealed-guard arming: the 200 ms guard must also tick for a dock revealed
/// over a fullscreen app while auto-hide is `Disabled`, or while an active
/// Win-key hold is in effect, so the dock re-hides cleanly once Start closes
/// and the grace expires. A hiding/hidden dock never needs the guard.
#[must_use]
pub(crate) const fn should_arm_revealed_guard(
    auto_hide: AutoHideMode,
    target_hidden: bool,
    fullscreen_on_own_monitor: bool,
    win_key_hold_active: bool,
) -> bool {
    // `matches!` keeps this `const fn`: `AutoHideMode`'s PartialEq is not const.
    !target_hidden
        && (!matches!(auto_hide, AutoHideMode::Disabled)
            || fullscreen_on_own_monitor
            || win_key_hold_active)
}

/// How one auto-hide target change plays out. Pure: no window, no COM.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HideSlidePlan {
    /// Reduced motion, or the slide already rests at its target: the progress
    /// jumped to `0.0` (shown) or `1.0` (hidden) and no curve exists.
    Snap(f32),
    /// The compositor plays the progress curve; the UI thread only arms one
    /// settle timer at `deadline` and stays otherwise idle (0 frames).
    Native { progress: Curve, deadline: Instant },
    /// The CPU steps the same spring once per frame: the glass host is active
    /// (its WinRT tree cannot follow an `IDCompositionAnimation`) or the
    /// compositor curves could not be bound by the caller.
    Stepped,
}

/// Replans the auto-hide slide channel for `target_hidden` (hide = `1.0`,
/// reveal = `0.0`) with the shared presets: a `Gentle` tuck hides the dock, a
/// `Fluid` reveal brings it back. A direction change samples the playing
/// flight first, so position and velocity carry over and an edge hit mid-show
/// or mid-hide never snaps. With `enabled` false the channel jumps to its
/// target and no curve is built (reduced motion: zero animation).
#[must_use]
pub(crate) fn plan_hide_slide(
    motion: &mut MotionChannel,
    target_hidden: bool,
    native_available: bool,
    now: Instant,
    enabled: bool,
) -> HideSlidePlan {
    let target = if target_hidden { 1.0 } else { 0.0 };
    let params = if target_hidden {
        SPRING_HIDE_TUCK
    } else {
        SPRING_HIDE_REVEAL
    };
    motion.set_target_with(target, params, now, enabled);
    if !motion.active {
        return HideSlidePlan::Snap(motion.value);
    }
    if !native_available {
        return HideSlidePlan::Stepped;
    }
    HideSlidePlan::Native {
        progress: motion.curve(),
        deadline: motion.deadline().unwrap_or(now),
    }
}

/// Whether the auto-hide slide needs UI-thread frames: only the stepped
/// fallback does. A native flight plays on the compositor clock and a settled
/// channel needs nothing, so an idle dock wakes the producer for none of them.
#[must_use]
pub(crate) const fn hide_slide_needs_frames(native_flight: bool, active: bool) -> bool {
    !native_flight && active
}

impl DockState {
    pub(crate) fn evaluate_auto_hide(&mut self) {
        self.evaluate_auto_hide_inner(true);
    }

    /// 200 ms revealed-guard tick: only cached shell data may be read here.
    /// No overlap rescan, no Start-process validation (hot path).
    pub(crate) fn evaluate_auto_hide_guard(&mut self) {
        self.evaluate_auto_hide_inner(false);
    }

    /// Reads `is_anchored()` at most once every `ANCHOR_CACHE_TTL`, and never from
    /// the 200 ms guard tick: the >=2 s PID -> exe cache lives in the shell API,
    /// and this snapshot keeps its process query off the guard tick too.
    pub(crate) fn anchored_for_decision(
        &mut self,
        now: Instant,
        allow_cross_process: bool,
    ) -> bool {
        if !allow_cross_process {
            return self.cached_anchored.is_some_and(|(_, value)| value);
        }
        let stale = self
            .cached_anchored
            .is_none_or(|(at, _)| now.saturating_duration_since(at) >= layout::ANCHOR_CACHE_TTL);
        if stale {
            let anchored = opentaskbar_shell::flyout_reposition::is_anchored();
            self.cached_anchored = Some((now, anchored));
        }
        self.cached_anchored.is_some_and(|(_, value)| value)
    }

    /// A dock's *visual* auto-hide input: a fullscreen app covering **only its own**
    /// monitor. Scans are throttled with the same 1 s budget as the overlap scan
    /// and never run from the 200 ms revealed-guard tick. Every dock (and the
    /// Dynamic Island) shares one single-pass walk of the z-order per second.
    pub(crate) fn refresh_fullscreen_state(&mut self, now: Instant) {
        if self
            .last_fullscreen_scan
            .is_none_or(|t| now.saturating_duration_since(t) >= layout::OVERLAP_SCAN_MIN_INTERVAL)
        {
            self.apply_fullscreen_scan(now, false);
        }
    }

    /// Unthrottled fullscreen refresh for explicit, debounced user gestures
    /// (`WM_APP_WINKEY_REVEAL`) so monitor scoping never reads a stale flag. It
    /// bypasses the shared walk cache and refreshes it for the other docks.
    pub(crate) fn refresh_fullscreen_state_now(&mut self, now: Instant) {
        self.apply_fullscreen_scan(now, true);
    }

    fn apply_fullscreen_scan(&mut self, now: Instant, force_rescan: bool) {
        self.last_fullscreen_scan = Some(now);
        self.fullscreen_on_own_monitor =
            win32::is_any_fullscreen_on_monitor_cached(&self.monitor, force_rescan);
        self.sync_fullscreen_watch();
        self.refresh_fullscreen_any_monitor();
    }

    /// Keeps one resize watch on the foreground app, owned by the main dock (its
    /// notices reach every dock). An app can enter or leave fullscreen inside the
    /// same window, as a browser video does, without any foreground change.
    /// Replaced only when the foreground app changes.
    fn sync_fullscreen_watch(&mut self) {
        let pid = if self.is_secondary {
            None
        } else {
            foreground_app_pid()
        };
        if self.fullscreen_watch.as_ref().map(|watch| watch.pid) == pid {
            return;
        }
        // A screen capture (Win+Shift+S) floats over the app the user is in; keep
        // watching that app so leaving its fullscreen after the capture is seen at
        // once instead of by the next 1 s scan.
        if self.fullscreen_watch.is_some()
            && pid.is_some()
            && win32::is_screen_capture_overlay_active_foreground()
        {
            return;
        }
        // Dropping the previous watch unhooks it.
        self.fullscreen_watch = pid.and_then(FullscreenWatch::start);
        if pid.is_some() && self.fullscreen_watch.is_none() {
            opentaskbar_core::log::warn(
                "Fullscreen resize watch unavailable; in-window fullscreen changes are seen by the 1 s scan",
            );
        }
    }

    /// Fullscreen scan and auto-hide decision for a fullscreen change notice, bypassing
    /// the 1 s scan budget so the dock hides or returns as the user switches apps.
    pub(crate) fn recheck_fullscreen_now(&mut self) {
        self.refresh_fullscreen_state_now(Instant::now());
        self.evaluate_auto_hide();
    }

    /// Refreshes the native-only multi-monitor coverage input.
    ///
    /// The scan for monitors *other than* this dock's runs only when the dock is
    /// visually hidden and still holds its HWND (a delayed auto-hide dock), so
    /// idle multi-monitor cost matches the single-monitor path. Results are kept
    /// across skipped ticks and refresh at the same 1 s budget; a fullscreen app
    /// opening on another monitor can therefore delay a hidden dock's native hide
    /// by at most one interval, and fullscreen exit converges on the next scan.
    pub(crate) fn refresh_fullscreen_any_monitor(&mut self) {
        if self.all_monitors.len() <= 1 || self.hwnd == 0 || self.is_suspended() {
            self.cached_fullscreen_any_monitor = false;
            return;
        }
        let interaction_locked = self.interaction_locked();
        let undecided = !self.target_hidden || interaction_locked || self.hide_motion.value < 0.99;
        if undecided {
            // The dock is visible or interactive: focus must stay per monitor,
            // so another monitor's fullscreen app is ignored.
            self.cached_fullscreen_any_monitor = false;
            return;
        }
        // Mode switches can replace the dock HWND; re-hide it rather than leave a
        // stale `true` behind when the new HWND is visible.
        self.cached_fullscreen_any_monitor = self.fullscreen_on_own_monitor
            || self
                .all_monitors
                .iter()
                .any(|monitor| win32::is_any_fullscreen_on_monitor_cached(monitor, false));
    }

    /// Arms the one Win-key grace window. Every producer (low-level hook, direct
    /// Win32 key path, keyboard navigation) goes through this gate, so the
    /// `reveal_dock_on_win_key` / auto-hide settings can never be bypassed.
    pub(crate) fn arm_win_key_reveal(&mut self) {
        if win_key_reveal_enabled(
            self.settings.reveal_dock_on_win_key,
            self.settings.auto_hide,
        ) {
            self.win_key_reveal_until =
                Some(Instant::now() + Duration::from_millis(layout::WIN_KEY_GRACE_MS));
        }
    }

    /// Replans the auto-hide slide after `target_hidden` changed. A native
    /// flight is one root-offset/opacity curve pair plus one commit and one
    /// settle timer; with the glass host active (or the binding failed) the
    /// same spring steps on the CPU. Reduced motion jumps in every case.
    pub(crate) fn retarget_auto_hide_motion(&mut self) {
        let now = Instant::now();
        // The spatial glass host is a separate WinRT visual tree that
        // `IDCompositionAnimation` cannot drive, so while it is visible the
        // slide steps on the CPU to keep the blur capsule in sync (the island
        // cards made the same call for their motion driver).
        let native_available = self.hwnd != 0
            && self
                .spatial_glass
                .as_ref()
                .is_none_or(|glass| !glass.is_enabled());
        let animate = self.animations_effective();
        let plan = plan_hide_slide(
            &mut self.hide_motion,
            self.target_hidden,
            native_available,
            now,
            animate,
        );
        match plan {
            HideSlidePlan::Stepped | HideSlidePlan::Snap(_) => {
                self.hide_native = false;
                self.ensure_animation();
            }
            HideSlidePlan::Native { progress, deadline } => {
                let ((ax, bx), (ay, by), (ao, bo)) = self.hide_slide_mapping();
                if self
                    .dcomp
                    .bind_hide_slide(&progress, (ax, bx), (ay, by), (ao, bo))
                {
                    self.hide_native = true;
                    self.arm_hide_settle_timer(deadline, now);
                    self.dcomp.commit_if_dirty();
                } else {
                    self.hide_native = false;
                    self.ensure_animation();
                }
            }
        }
    }

    /// The affine pixel map of one hide flight, exactly what the static path
    /// writes per frame: `offset = a + b·progress` per axis (signed hide
    /// amplitude on the edge axis, the burn-in nudge on both) and the root
    /// opacity `ambient·(1 − 0.85·progress)`.
    fn hide_slide_mapping(&self) -> ((f32, f32), (f32, f32), (f32, f32)) {
        let edge = effective_edge(&self.settings);
        let vertical = layout::is_vertical(edge);
        let (_, _, pill_w, pill_h) = self.live_pill_geometry();
        let pill_thickness = if vertical { pill_w } else { pill_h };
        let amplitude_px = hide_offset(edge, pill_thickness + VERTICAL_EDGE_GAP + 10.0) * self.dpi;
        let (burn_dx, burn_dy) =
            burn_in_shift_px(&self.settings, self.burn_in_epoch.elapsed().as_secs() / 60);
        let burn_x = (burn_dx as f32 * self.dpi).round();
        let burn_y = (burn_dy as f32 * self.dpi).round();
        let (x, y) = if vertical {
            ((burn_x, amplitude_px), (burn_y, 0.0))
        } else {
            ((burn_x, 0.0), (burn_y, amplitude_px))
        };
        let ambient = self.ambient_opacity;
        (x, y, (ambient, -0.85 * ambient))
    }

    /// Arms (or moves) the one-shot settle timer of a native hide flight. The
    /// deadline is rounded up so the timer never fires a hair before the
    /// compositor curve has reached its end value.
    fn arm_hide_settle_timer(&self, deadline: Instant, now: Instant) {
        let ms = deadline
            .saturating_duration_since(now)
            .as_millis()
            .min(u128::from(u32::MAX)) as u32;
        // SAFETY: `self.hwnd` is this dock's live HWND on the owning UI thread.
        unsafe {
            SetTimer(
                self.hwnd as HWND,
                TIMER_MOTION_SETTLE,
                ms.saturating_add(1),
                None,
            );
        }
    }

    /// Drops any native hide flight and jumps the progress to its target
    /// (animations disabled, suspend, or the HWND was rebuilt underneath).
    pub(crate) fn snap_hide_slide(&mut self) {
        self.hide_native = false;
        self.hide_motion
            .jump(if self.target_hidden { 1.0 } else { 0.0 });
        if self.hwnd != 0 {
            // SAFETY: `self.hwnd` is this dock's live HWND on the owning UI thread.
            unsafe {
                let _ = KillTimer(self.hwnd as HWND, TIMER_MOTION_SETTLE);
            }
        }
    }

    /// One-shot settle of a native auto-hide flight (`TIMER_MOTION_SETTLE`):
    /// finalizes the slide at its target, re-applies the native window state
    /// (the HWND leaves the screen once a tuck completes) and leaves not one
    /// timer or wake-up behind — strict 0 FPS idle.
    pub(crate) fn on_motion_settle(&mut self) {
        let now = Instant::now();
        self.hide_motion.sample(now);
        if self.hide_native && self.hide_motion.active {
            // A mid-flight reversal re-armed a longer flight: move the
            // one-shot to the new deadline and let the compositor keep playing.
            if let Some(deadline) = self.hide_motion.deadline() {
                self.arm_hide_settle_timer(deadline, now);
            }
            return;
        }
        self.hide_native = false;
        if self.hwnd != 0 {
            // SAFETY: `self.hwnd` is this dock's live HWND on the owning UI thread.
            unsafe {
                let _ = KillTimer(self.hwnd as HWND, TIMER_MOTION_SETTLE);
            }
        }
        self.sync_window_input_and_visibility();
        // A theme change while tucked deferred its repaint, and this settle
        // path never requests a producer frame on its own.
        self.sync_deferred_theme_repaint();
        if !self.is_suspended() {
            // One final static frame: pixel-snapped rest offsets, the settled
            // opacity, and a fresh input region. No producer frame follows it.
            self.update_visuals();
        }
    }

    /// Reveal band of a hidden dock: the display edge, and beside a native
    /// taskbar also the band next to that bar where the dock really sits.
    pub(crate) fn cursor_at_dock_edge(&self, edge: DockEdge, x: i32, y: i32) -> bool {
        cursor_at_monitor_edge(edge, &self.monitor, x, y, self.dpi)
            || cursor_at_monitor_edge(
                edge,
                &self.effective.free_area(&self.monitor),
                x,
                y,
                self.dpi,
            )
    }

    pub(crate) fn evaluate_auto_hide_inner(&mut self, allow_cross_process: bool) {
        let now = Instant::now();
        // Keep the CPU-side progress fresh while a native flight plays: the
        // decision below reads it for hit testing and the native HWND state.
        self.hide_motion.sample(now);
        if allow_cross_process {
            self.refresh_fullscreen_state(now);
        }
        // Reconcile missed Win32 `WM_MOUSELEAVE` events (e.g. after a modal
        // flyout or fast cursor exit) so stale `tracking_mouse` never deadlocks
        // auto-hide open until the next foreground window switch.
        if should_reconcile_stale_mouse_tracking(
            self.tracking_mouse,
            self.any_drag_active(),
            self.is_cursor_over_dock_or_preview(),
        ) {
            self.handle_mouse_leave();
        }
        let pointer_busy = self.tracking_mouse
            || self.any_drag_active()
            || self.genie.is_some()
            || self
                .preview
                .as_deref()
                .and_then(|p| p.try_borrow().ok())
                .is_some_and(|p| p.is_visible() || p.is_pointer_inside());

        let win_key_grace_active = win_key_reveal_enabled(
            self.settings.reveal_dock_on_win_key,
            self.settings.auto_hide,
        ) && self.win_key_reveal_until.is_some_and(|until| now < until);
        let edge = effective_edge(&self.settings);
        let suppress_launcher_edge = crate::platform::launcher_compat::should_suppress_edge_reveal(
            self.settings.command_palette_compat_enabled,
            crate::platform::launcher_compat::is_launcher_foreground(),
        );
        let mut pt = POINT { x: 0, y: 0 };
        let at_edge = !suppress_launcher_edge
            && unsafe { GetCursorPos(&mut pt) != 0 }
            && self.cursor_at_dock_edge(edge, pt.x, pt.y);
        let overlap = if self.settings.auto_hide == AutoHideMode::Smart {
            if allow_cross_process {
                // `dirty` comes only from a real shell/foreground change; even then
                // it cannot shorten the 1 s minimum between cross-process scans.
                let periodic_due = self.last_overlap_scan.is_none_or(|t| {
                    now.saturating_duration_since(t) >= layout::OVERLAP_SCAN_MIN_INTERVAL
                });
                if layout::overlap_scan_due(
                    self.last_overlap_scan,
                    self.overlap_dirty,
                    periodic_due,
                    now,
                ) {
                    self.overlap_dirty = false;
                    self.last_overlap_scan = Some(now);
                    self.cached_overlap = self.is_overlapped_by_window();
                }
            }
            // The 200 ms guard tick deliberately reuses the cached result.
            self.cached_overlap
        } else {
            false
        };
        // Cached state only: `is_open_now()` walks windows and is reserved for
        // the WinEvent hook, where it does not block the UI thread.
        let start_menu_open = crate::platform::start_menu_state::is_open();
        // Cheap scoping: validate the cached Start HWND has a live, non-empty
        // rect before `MonitorFromWindow`, and only while Start is open.
        let start_monitor = if start_menu_open {
            live_window_monitor(crate::platform::start_menu_state::start_window())
        } else {
            0
        };
        let start_menu_open_on_own_monitor =
            start_menu_matches_monitor(start_menu_open, start_monitor, self.monitor.handle);
        // Start staying open on this monitor holds the reveal for the whole menu
        // session — covering the unanchorable Windows 11 Start, and the UIPI
        // fallback where an elevated fullscreen app blocks the keyboard hook and
        // `win_key_grace_active` never arms.
        let win_key_hold = effective_win_key_hold(
            self.settings.reveal_dock_on_win_key,
            win_key_grace_active,
            start_menu_open_on_own_monitor,
        );
        let anchor_pending = opentaskbar_shell::flyout_reposition::anchor_pending();
        if allow_cross_process
            && (anchor_pending != self.last_anchor_pending
                || start_menu_open != self.last_start_menu_open)
        {
            // An attempt concluded or Start visibility changed: the cached
            // answer is stale and must be re-read on this (non-guard) scan.
            self.last_anchor_pending = anchor_pending;
            self.last_start_menu_open = start_menu_open;
            self.cached_anchored = None;
        }
        let anchored = self.anchored_for_decision(now, allow_cross_process);
        // If the shell's reposition attempt finished without anchoring Start,
        // hiding the dock is the only way to guarantee no overlap remains.
        // While the attempt is pending the dock must stay put (no ~800 ms flicker).
        let interaction_locked = self.interaction_locked();
        let start_fallback = start_menu_hide_fallback(
            start_menu_open_on_own_monitor,
            anchored,
            anchor_pending,
            self.settings.auto_hide,
        );
        let manual_hide_win_escape = self.manual_hidden_override == Some(true)
            && (self.win_key_reveal_until.is_some_and(|until| now < until)
                || start_menu_open_on_own_monitor);
        let has_recent_attention = self.settings.reveal_dock_on_attention
            && self.slots.iter().any(|slot| {
                slot.attention_lit()
                    && slot.attention_started.is_some_and(|started| {
                        now.saturating_duration_since(started) < ATTENTION_REVEAL_TIMEOUT
                    })
            });
        let attention_hold = attention_reveal_should_hold(
            self.settings.reveal_dock_on_attention,
            self.fullscreen_on_own_monitor,
            start_fallback,
            has_recent_attention,
        );
        let should_hide = if self.manual_hidden_override == Some(true)
            && !win_key_hold
            && !manual_hide_win_escape
        {
            true
        } else if self.manual_hidden_override == Some(false) && !self.fullscreen_on_own_monitor {
            false
        } else {
            if (win_key_hold || manual_hide_win_escape) && self.manual_hidden_override == Some(true)
            {
                self.manual_hidden_override = None;
            }
            if attention_hold {
                false
            } else {
                resolve_auto_hide_should_hide(
                    self.settings.auto_hide,
                    self.fullscreen_on_own_monitor,
                    start_fallback,
                    pointer_busy,
                    at_edge,
                    overlap,
                    start_menu_open_on_own_monitor,
                    interaction_locked,
                    win_key_hold,
                )
            }
        };

        // Keep `HIDDEN_DOCK_COUNT` synchronized even if a caller toggled
        // `target_hidden` directly before re-evaluating auto-hide. The single
        // native visibility sync below covers both this decision and any
        // concurrent fullscreen/drag/capture changes (`set_target_hidden` no
        // longer syncs on its own).
        self.set_target_hidden(should_hide);
        self.sync_window_input_and_visibility();
        // Back on screen (revealed, or the fullscreen app left this monitor): give
        // the first visible frame fresh widget content and resume their animation.
        self.resume_widgets_if_unparked();
        // A theme change while hidden defers its final repaint; the reveal above
        // may have just opened the animation gate without requesting a frame.
        self.sync_deferred_theme_repaint();
        // 200 ms revealed guard: catches missed WM_MOUSELEAVE and foreground shifts.
        // A dock revealed over a fullscreen app with auto-hide `Disabled` also
        // arms, so the guard re-hides it once Start closes and the grace expires.
        unsafe {
            if should_arm_revealed_guard(
                self.settings.auto_hide,
                self.target_hidden,
                self.fullscreen_on_own_monitor,
                win_key_hold,
            ) {
                SetTimer(
                    self.hwnd as HWND,
                    TIMER_REVEALED_GUARD,
                    layout::REVEALED_GUARD_MS as u32,
                    None,
                );
            } else {
                KillTimer(self.hwnd as HWND, TIMER_REVEALED_GUARD);
            }
        }
    }
}

/// Applies or removes `WS_EX_TRANSPARENT` on `hwnd` and flushes frame styles.
/// Returns `true` only when the resulting extended style is verified.
pub(crate) unsafe fn apply_hwnd_passthrough(hwnd: HWND, passthrough: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SetWindowPos, WS_EX_TRANSPARENT,
    };

    // SAFETY: caller guarantees `hwnd` is a live window on the current thread.
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    // `GetWindowLongPtrW` returns 0 on failure. GWL_EXSTYLE can never
    // legitimately be 0 for a dock/popup window (TOOLWINDOW/TOPMOST), so treat
    // 0 as a failed read and leave the cache dirty for retry.
    if ex == 0 {
        return false;
    }
    let next = if passthrough {
        ex | WS_EX_TRANSPARENT
    } else {
        ex & !WS_EX_TRANSPARENT
    };
    if next == ex {
        return true;
    }
    // SAFETY: `hwnd` is live on the UI thread; updating `GWL_EXSTYLE` in place.
    let previous =
        crate::platform::win32_helpers::set_window_long_ptr(hwnd, GWL_EXSTYLE, next as isize);
    if previous as u32 != ex {
        return false;
    }
    // SAFETY: `hwnd` is live; `SWP_FRAMECHANGED` commits extended style changes
    // without moving, resizing, reordering, or activating the window.
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        ) != 0
    }
}

/// Shows (`SW_SHOWNOACTIVATE`) or hides (`SW_HIDE`) `hwnd`, verifying the
/// resulting `IsWindowVisible` state so failed calls do not poison caches.
pub(crate) unsafe fn apply_hwnd_hidden(hwnd: HWND, hide: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow};

    // SAFETY: caller guarantees `hwnd` is a live window on the current thread.
    unsafe {
        ShowWindow(hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
        (IsWindowVisible(hwnd) == 0) == hide
    }
}

impl DockState {
    pub(crate) fn desired_native_visibility(&self) -> NativeDockVisibility {
        // The native taskbar is restored before the dock windows are destroyed.
        // Once shutdown starts, keep the dock hidden so a late work-area or
        // edge-reveal event cannot put it back over Explorer's taskbar during
        // the remaining teardown.
        if crate::dock::run::shutdown_requested() {
            return NativeDockVisibility::Hidden;
        }
        let interaction_locked = self.interaction_locked();
        let base = native_dock_visibility(
            self.target_hidden,
            self.fullscreen_on_own_monitor,
            self.hide_motion.value,
            interaction_locked,
            self.cached_fullscreen_any_monitor && !interaction_locked,
        );
        // While a screen-capture overlay (Win+Shift+S / Snipping Tool) owns
        // the foreground, the visible dock must not swallow the selection
        // drag: stay visible for the capture but pass pointer input through,
        // mirroring the Dynamic Island's capture passthrough. The probe is
        // cached per foreground window, so this stays cheap on the tick.
        if base == NativeDockVisibility::Interactive
            && !interaction_locked
            && crate::platform::win32::capture_overlay_present(&self.monitor)
        {
            return NativeDockVisibility::Passthrough;
        }
        base
    }

    pub(crate) fn desired_show_desktop_visible(&self) -> bool {
        let desired = self.desired_native_visibility();
        // The corner HWND is created lazily after the first frame, so the
        // setting (not its current existence) decides the desired state.
        show_desktop_corner_should_be_visible(
            self.settings.show_desktop_button,
            self.fullscreen_on_own_monitor,
            desired,
        )
    }

    fn clear_transient_input_for_hide(&mut self, hwnd: HWND) {
        cancel_capture_for_dock(hwnd);
        self.cancel_widget_or_stack_drag();
        self.resize_drag = None;
        self.scroll_pan = None;
        self.pressed_idx = None;
        self.pressed_shell = None;
        self.pressed_stack = None;
        self.pressed_scroll = None;
        self.pressed_tray = false;
        self.pressed_tray_pin = None;
        self.pressed_bin = false;
        self.hide_preview_now();
        hide_dock_tooltip(hwnd as usize);
        self.disarm_hover_intent();
        self.hover_flyout_pending = None;
        self.tracking_mouse = false;
        self.last_mouse_move = None;
    }

    /// Reconciles the desired native HWND state with the state actually applied.
    ///
    /// DirectComposition opacity/translation and `WM_NCHITTEST -> HTTRANSPARENT`
    /// do not pass clicks through a topmost HWND to other processes. `SW_HIDE` is
    /// the only documented way to remove the dock from cross-process hit testing;
    /// `WS_EX_TRANSPARENT` is retained from #243 as a best-effort same-thread
    /// measure during the tuck slide. The global `WH_MOUSE_LL` edge-reveal hook
    /// and `WM_APP_*` messages still reach a hidden HWND and restore it with
    /// `SW_SHOWNOACTIVATE` (no focus steal).
    ///
    /// All native calls are transition-driven via `native_window`: on an
    /// unchanged frame this is a single comparison, with no Win32 queries or
    /// writes. The cache is invalidated whenever the HWND can have changed
    /// outside this function (see `invalidate_native_visibility`).
    pub(crate) fn sync_window_input_and_visibility(&mut self) {
        if self.hwnd == 0 {
            return;
        }
        let hwnd = self.hwnd as HWND;
        let desired = self.desired_native_visibility();
        let corner_visible = show_desktop_corner_should_be_visible(
            self.settings.show_desktop_button,
            self.fullscreen_on_own_monitor,
            desired,
        );
        // The corner owns a layered HWND, an accessible child and a first
        // render; create it only after the dock has painted and only when the
        // setting can use it. One attempt per settings generation: a failed
        // CreateWindowEx is not retried every frame.
        if self.startup_frame_painted
            && self.settings.show_desktop_button
            && !self.startup_corner_attempted
        {
            self.startup_corner_attempted = true;
            if self.show_desktop_corner.is_none() {
                self.show_desktop_corner = ShowDesktopCorner::new_for_edge(
                    effective_edge(&self.settings),
                    self.dock_area().into_owned(),
                    self.effective.corner_height_dips(&self.settings),
                    self.is_dark,
                    corner_visible,
                );
            }
        }

        let want_hidden = desired == NativeDockVisibility::Hidden;
        let was_hidden = self.native_window.visibility == NativeDockVisibility::Hidden;
        let was_passthrough = self.native_window.visibility == NativeDockVisibility::Passthrough;
        if want_hidden && !was_hidden {
            self.clear_transient_input_for_hide(hwnd);
        }
        let mut native = self.native_window;
        native.reconcile(
            desired,
            corner_visible,
            // SAFETY: `hwnd` is this dock's live HWND on the owning UI thread.
            |passthrough| unsafe { apply_hwnd_passthrough(hwnd, passthrough) },
            // SAFETY: `hwnd` is this dock's live HWND on the owning UI thread.
            |want_hidden| unsafe { apply_hwnd_hidden(hwnd, want_hidden) },
            |visible| {
                self.show_desktop_corner
                    .as_ref()
                    .is_none_or(|corner| corner.set_visible(visible))
            },
        );
        self.native_window = native;
        let now_hidden = self.native_window.visibility == NativeDockVisibility::Hidden;
        if was_hidden != now_hidden {
            // Re-arm or disarm the seconds clock only on a real hide/show
            // transition; re-arming on every sync would reset the tick phase.
            self.sync_clock_second_timer();
        }
        if was_hidden && self.native_window.visibility == NativeDockVisibility::Interactive {
            // Revealing from `SW_HIDE` over a fullscreen app, a maximized window
            // or the Start menu: re-assert the topmost band right away so the
            // dock lands on top of the Z-order without stealing keyboard focus.
            self.raise_dock_topmost();
        } else if was_passthrough
            && self.native_window.visibility == NativeDockVisibility::Interactive
        {
            // Capture passthrough ended (or a tuck finished): re-promote into
            // the topmost band the demotion in raise_dock_topmost left.
            self.raise_dock_topmost();
        }
        if !now_hidden && crate::platform::win32::capture_overlay_present(&self.monitor) {
            // Yield the top of the topmost band to the capture overlay for
            // as long as it is up; raise_dock_topmost demotes instead.
            self.raise_dock_topmost();
        }
    }

    /// Drops the cached native state so the next sync re-applies it from scratch.
    /// Call after any event that can change the HWND or its styles outside
    /// `sync_window_input_and_visibility` (HWND rebuild, session switch, settings
    /// reload, DPI/monitor changes).
    pub(crate) fn invalidate_native_visibility(&mut self) {
        // Seed from the real HWND once. This is a rare event (session switch,
        // settings reload, sleep/resume), not a per-frame cost.
        // SAFETY: `self.hwnd` is this dock's live HWND on the owning UI thread.
        let currently_hidden = self.hwnd != 0 && unsafe { IsWindowVisible(self.hwnd as HWND) == 0 };
        self.native_window.invalidate(currently_hidden);
        // A native hide flight was bound to the previous root/HWND; the new
        // one plays no curve, so the slide jumps to its target and the regular
        // stepped path takes over from here.
        self.snap_hide_slide();
    }

    /// Re-asserts `HWND_TOPMOST` membership and promotes the dock to the top of
    /// the topmost band (`HWND_TOP`) without activating it or flickering through
    /// `HWND_NOTOPMOST`. Never raises a hiding/hidden dock: a tucked or
    /// fullscreen-suppressed HWND must stay out of Z-order (PR #243).
    pub(crate) fn raise_dock_topmost(&self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos, WS_EX_TOPMOST,
        };
        if self.hwnd == 0 {
            return;
        }
        // A foreground app covering this monitor owns the top of the topmost
        // band. Even a non-activating promotion during its display-mode switch
        // can minimize a launching fullscreen game, so suppress every raise.
        let foreground_fullscreen = self.fullscreen_on_own_monitor
            || win32::is_any_fullscreen_on_monitor_cached(&self.monitor, false);
        if !topmost_promotion_allowed(self.target_hidden, foreground_fullscreen) {
            return;
        }
        // Screen capture (Win+Shift+S): the overlay owns the top of the
        // topmost band. Demote the dock out of the band instead of fighting
        // for HWND_TOP — otherwise the dock stays visibly and hit-testably
        // above the snip surface even with input passthrough applied.
        if crate::platform::win32::capture_overlay_present(&self.monitor) {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            // SAFETY: live dock HWND on this thread; demotion only when still topmost.
            unsafe {
                let ex = GetWindowLongPtrW(self.hwnd as HWND, GWL_EXSTYLE) as u32;
                if ex & WS_EX_TOPMOST != 0 {
                    SetWindowPos(self.hwnd as HWND, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                }
            }
            return;
        }
        if crate::platform::launcher_compat::should_yield_topmost(
            self.settings.command_palette_compat_enabled,
            crate::platform::launcher_compat::is_launcher_foreground(),
        ) {
            crate::platform::launcher_compat::note_launcher_yielded();
            return;
        }
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        // SAFETY: `self.hwnd` is this dock's live HWND on the owning UI thread;
        // `HWND_TOPMOST` ensures topmost band membership and `HWND_TOP` promotes
        // an already-topmost window above peer topmost windows without moving,
        // resizing, activating, or disturbing owned popups.
        unsafe {
            SetWindowPos(self.hwnd as HWND, HWND_TOPMOST, 0, 0, 0, 0, flags);
            SetWindowPos(self.hwnd as HWND, HWND_TOP, 0, 0, 0, 0, flags);
        }
        if let Some(corner) = &self.show_desktop_corner {
            corner.raise_above_dock();
        }
    }

    /// Updates `self.target_hidden` while keeping `HIDDEN_DOCK_COUNT` synchronized.
    /// Returns `true` when the hidden state transitioned.
    pub(crate) fn set_target_hidden(&mut self, hidden: bool) -> bool {
        let changed = self.target_hidden != hidden;
        if self.hwnd != 0 || changed {
            sync_hidden_dock_count(self.hwnd, hidden && !self.fullscreen_on_own_monitor);
        }
        if !changed {
            return false;
        }
        self.target_hidden = hidden;
        if hidden {
            self.clear_keyboard_navigation(false);
        } else {
            // The poll runs at the slow hidden cadence; catch up immediately on
            // reveal so shell and tray state are fresh when the dock shows.
            self.wakes.set_at(
                super::wake_scheduler::WakeSource::Poll,
                std::time::Instant::now(),
            );
            self.arm_wake_timer();
        }
        // Native visibility is reconciled by `evaluate_auto_hide_inner`, which
        // every caller invokes immediately after this setter. Keeping the sync
        // here as well would issue duplicate Win32 calls on the same transition.
        self.retarget_auto_hide_motion();
        true
    }

    /// Checks whether any visible non-minimized, non-cloaked application window overlaps
    /// this monitor's dock shelf (`DockAutoHideController.EvaluateWindowOverlap`).
    /// Uses `DWMWA_EXTENDED_FRAME_BOUNDS` for the true visible frame and filters shell
    /// overlays (Start/Alt+Tab/Task View) via `platform::win32_ex::is_shell_overlay` parity.
    pub(crate) fn is_overlapped_by_window(&self) -> bool {
        let rect = compute_window_rect_with(
            &self.settings,
            self.slots.len(),
            &self.monitor,
            &self.effective,
        );
        let edge = effective_edge(&self.settings);
        let headroom_px = (layout::HEADROOM_DIPS * self.dpi).round() as i32;
        let (dl, dt, dr, db) = match edge {
            opentaskbar_core::settings::DockEdge::Bottom
            | opentaskbar_core::settings::DockEdge::Unknown => (
                rect.0,
                rect.1 + headroom_px,
                rect.0 + rect.2,
                rect.1 + rect.3,
            ),
            opentaskbar_core::settings::DockEdge::Left => (
                rect.0,
                rect.1,
                rect.0 + rect.2 - headroom_px,
                rect.1 + rect.3,
            ),
            opentaskbar_core::settings::DockEdge::Right => (
                rect.0 + headroom_px,
                rect.1,
                rect.0 + rect.2,
                rect.1 + rect.3,
            ),
        };
        // Reuse the snapshot taken by `sync_slots`; a second full EnumWindows + OpenProcess pass
        // per 800 ms poll was the single most expensive part of idle auto-hide evaluation.
        for win in &self.running_windows {
            let hwnd = win.hwnd as HWND;
            unsafe {
                if hwnd as usize == self.hwnd
                    || IsWindowVisible(hwnd) == 0
                    || IsIconic(hwnd) != 0
                    || win.pid == std::process::id()
                {
                    continue;
                }
                let mut cloaked: i32 = 0;
                if DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED as u32,
                    (&mut cloaked as *mut i32).cast(),
                    size_of::<i32>() as u32,
                ) == 0
                    && cloaked != 0
                {
                    continue;
                }
                // Single source of truth: class list plus exe/PID check
                // for CoreWindow hosts, so a random UWP overlay is not ignored.
                // The snapshot already holds the exe path, avoiding a second query.
                if crate::platform::win32_ex::is_shell_overlay_for(win.hwnd, &win.exe_path) {
                    continue;
                }
                let mut rc: RECT = std::mem::zeroed();
                let hr = DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                    (&mut rc as *mut RECT).cast(),
                    size_of::<RECT>() as u32,
                );
                if hr != 0 && GetWindowRect(hwnd, &mut rc) == 0 {
                    continue;
                }
                let window_monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) as usize;
                let on_this_monitor =
                    zoomed_window_matches_monitor(window_monitor, self.monitor.handle);
                if is_full_screen_on_monitor(
                    (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top),
                    &self.monitor,
                    2,
                ) || (on_this_monitor && IsZoomed(hwnd) != 0)
                {
                    return true;
                }
                if rc.right > dl && rc.left < dr && rc.bottom > dt && rc.top < db {
                    return true;
                }
            }
        }
        false
    }
}

/// Process of the foreground window, unless it is this process.
fn foreground_app_pid() -> Option<u32> {
    // SAFETY: read-only queries of the live foreground window.
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(foreground, &mut pid);
        (pid != 0 && pid != std::process::id()).then_some(pid)
    }
}

/// `EVENT_OBJECT_LOCATIONCHANGE` hook scoped to the foreground app. Entering or
/// leaving fullscreen inside the same window (a browser video) changes no
/// foreground window, so this resize is the earliest notice that the dock must
/// hide or return. Unhooked on drop.
pub(crate) struct FullscreenWatch {
    hook: HANDLE,
    pid: u32,
}

impl FullscreenWatch {
    fn start(pid: u32) -> Option<Self> {
        // A new watched app starts with a fresh covering set; stale HWNDs from
        // the previous app must not suppress its first fullscreen report.
        COVERING_WINDOWS.with(|set| set.borrow_mut().clear());
        // SAFETY: out-of-context hook delivered on this UI thread; the callback is a
        // plain function that only posts messages.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                std::ptr::null_mut(),
                Some(fullscreen_window_moved),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        (!hook.is_null()).then_some(Self { hook, pid })
    }
}

impl Drop for FullscreenWatch {
    fn drop(&mut self) {
        // SAFETY: `hook` came from a successful SetWinEventHook and is released once.
        unsafe {
            UnhookWinEvent(self.hook);
        }
    }
}

/// Whether a window rectangle covers a whole monitor rectangle.
fn covers_monitor(window: (i32, i32, i32, i32), monitor: (i32, i32, i32, i32)) -> bool {
    window.0 <= monitor.0 && window.1 <= monitor.1 && window.2 >= monitor.2 && window.3 >= monitor.3
}

/// Topmost promotion is suppressed while a foreground app owns this monitor.
/// A fullscreen game must keep the top of the topmost band; promoting the dock
/// during a display-mode switch can minimize it even without activation.
fn topmost_promotion_allowed(target_hidden: bool, foreground_fullscreen: bool) -> bool {
    !target_hidden && !foreground_fullscreen
}

/// Updates the set of monitor-covering windows and reports whether any window
/// entered or left fullscreen. Tracking the set instead of one slot keeps an
/// exit visible when another window of the same app emitted a non-covering move
/// in between; the dock recomputes the real state on the posted recheck.
fn update_monitor_cover(covering: &mut Vec<usize>, hwnd: usize, covers: bool) -> bool {
    let present = covering.contains(&hwnd);
    if covers && !present {
        covering.push(hwnd);
        // Bound the set; destroyed windows may never report an exit.
        if covering.len() > 32 {
            covering.remove(0);
        }
        true
    } else if !covers && present {
        covering.retain(|&seen| seen != hwnd);
        true
    } else {
        false
    }
}

thread_local! {
    /// Windows currently seen as covering their monitor.
    static COVERING_WINDOWS: std::cell::RefCell<Vec<usize>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// A top-level window of the watched app moved or resized. Moving or resizing an
/// ordinary window is not a fullscreen change, so only a change of whether the
/// window covers its monitor triggers a rescan.
unsafe extern "system" fn fullscreen_window_moved(
    _hook: HANDLE,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _time_ms: u32,
) {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetWindowRect};

    if id_object != OBJID_WINDOW || id_child != 0 || hwnd.is_null() {
        return;
    }
    // SAFETY: read-only query of the window the event reported.
    if unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
        return;
    }
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    // SAFETY: read-only queries of the reported window; both out pointers are valid.
    let measured = unsafe {
        GetWindowRect(hwnd, &mut rect) != 0
            && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) != 0
    };
    if !measured {
        return;
    }
    let monitor = info.rcMonitor;
    let covering = covers_monitor(
        (rect.left, rect.top, rect.right, rect.bottom),
        (monitor.left, monitor.top, monitor.right, monitor.bottom),
    );
    let key = hwnd as usize;
    let changed =
        COVERING_WINDOWS.with(|set| update_monitor_cover(&mut set.borrow_mut(), key, covering));
    if changed {
        crate::dock::run::post_fullscreen_recheck();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_covers_its_monitor_only_when_it_spans_all_of_it() {
        let monitor = (0, 0, 2560, 1440);
        assert!(covers_monitor((0, 0, 2560, 1440), monitor));
        assert!(covers_monitor((-8, -8, 2568, 1448), monitor));
        assert!(!covers_monitor((0, 0, 2560, 1392), monitor));
        assert!(!covers_monitor((200, 200, 1400, 900), monitor));
    }

    #[test]
    fn topmost_promotion_yields_to_a_foreground_fullscreen_app() {
        assert!(topmost_promotion_allowed(false, false));
        assert!(!topmost_promotion_allowed(false, true));
        assert!(!topmost_promotion_allowed(true, false));
        assert!(!topmost_promotion_allowed(true, true));
    }

    #[test]
    fn only_entering_or_leaving_monitor_cover_is_news() {
        let mut set = Vec::new();
        assert!(!update_monitor_cover(&mut set, 1, false));
        assert!(update_monitor_cover(&mut set, 1, true));
        assert!(!update_monitor_cover(&mut set, 1, true));
        // A non-covering move from another window is not news and must not
        // erase the covering window, so its later exit is still reported.
        assert!(!update_monitor_cover(&mut set, 2, false));
        assert!(update_monitor_cover(&mut set, 2, true));
        assert!(!update_monitor_cover(&mut set, 1, true));
        assert!(update_monitor_cover(&mut set, 1, false));
        assert!(update_monitor_cover(&mut set, 2, false));
        assert!(!update_monitor_cover(&mut set, 2, false));
    }

    fn monitor(handle: usize, left: i32, top: i32, right: i32, bottom: i32) -> MonitorInfo {
        MonitorInfo {
            handle,
            device_name: "DISPLAY".to_owned(),
            stable_id: None,
            left,
            top,
            right,
            bottom,
            dpi_scale: 1.0,
            is_primary: left == 0 && top == 0,
        }
    }

    #[test]
    fn win_key_hold_overrides_start_fallback_and_fullscreen() {
        assert!(!resolve_auto_hide_should_hide(
            AutoHideMode::Always,
            false,
            true,
            false,
            false,
            true,
            true,
            false,
            true,
        ));
        assert!(!resolve_auto_hide_should_hide(
            AutoHideMode::Smart,
            true,
            false,
            false,
            false,
            true,
            false,
            false,
            true,
        ));
    }

    #[test]
    fn fullscreen_owns_pointer_input_in_every_auto_hide_mode() {
        for mode in [
            AutoHideMode::Disabled,
            AutoHideMode::Always,
            AutoHideMode::Smart,
        ] {
            for (pointer_busy, at_edge, interaction_locked) in [
                (false, false, false),
                (false, true, false),
                (true, false, false),
                (true, true, true),
            ] {
                assert!(resolve_auto_hide_should_hide(
                    mode,
                    true,
                    false,
                    pointer_busy,
                    at_edge,
                    true,
                    false,
                    interaction_locked,
                    false,
                ));
            }
        }
    }

    #[test]
    fn edge_reveals_again_after_fullscreen_exits() {
        for mode in [AutoHideMode::Always, AutoHideMode::Smart] {
            assert!(!resolve_auto_hide_should_hide(
                mode, false, false, false, true, true, false, false, false,
            ));
        }
    }

    #[test]
    fn zoomed_window_check_is_scoped_to_own_monitor() {
        assert!(zoomed_window_matches_monitor(10, 10));
        assert!(!zoomed_window_matches_monitor(10, 20));
        assert!(zoomed_window_matches_monitor(10, 0));
    }

    #[test]
    fn edge_trigger_handles_primary_and_negative_secondary_monitors() {
        let primary = monitor(1, 0, 0, 1920, 1080);
        let left_secondary = monitor(2, -1920, 0, 0, 1080);
        let top_secondary = monitor(3, 0, -1080, 1920, 0);

        assert!(cursor_at_monitor_edge(
            DockEdge::Bottom,
            &primary,
            960,
            1079,
            1.0
        ));
        assert!(!cursor_at_monitor_edge(
            DockEdge::Bottom,
            &primary,
            960,
            900,
            1.0
        ));
        assert!(cursor_at_monitor_edge(
            DockEdge::Bottom,
            &left_secondary,
            -960,
            1077,
            1.0
        ));
        assert!(cursor_at_monitor_edge(
            DockEdge::Left,
            &left_secondary,
            -1918,
            540,
            1.0
        ));
        assert!(cursor_at_monitor_edge(
            DockEdge::Bottom,
            &top_secondary,
            960,
            -2,
            1.0
        ));
    }

    #[test]
    fn hidden_dock_count_stays_in_sync_without_leaking() {
        reset_hidden_dock_count();
        sync_hidden_dock_count(0x101, true);
        sync_hidden_dock_count(0x101, true);
        assert_eq!(hidden_dock_count(), 1);
        sync_hidden_dock_count(0x202, true);
        assert_eq!(hidden_dock_count(), 2);
        sync_hidden_dock_count(0x101, false);
        sync_hidden_dock_count(0x101, false);
        assert_eq!(hidden_dock_count(), 1);
        sync_hidden_dock_count(0x202, false);
        assert_eq!(hidden_dock_count(), 0);
    }

    #[derive(Default)]
    struct MockNativeOps {
        passthrough_calls: Vec<bool>,
        hidden_calls: Vec<bool>,
        corner_calls: Vec<bool>,
        fail_passthrough: bool,
        fail_hidden: bool,
        fail_corner: bool,
    }

    fn run_reconcile(
        cache: &mut NativeWindowCache,
        ops: &mut MockNativeOps,
        desired: NativeDockVisibility,
        corner_visible: bool,
    ) {
        cache.reconcile(
            desired,
            corner_visible,
            |passthrough| {
                ops.passthrough_calls.push(passthrough);
                !ops.fail_passthrough
            },
            |hide| {
                ops.hidden_calls.push(hide);
                !ops.fail_hidden
            },
            |visible| {
                ops.corner_calls.push(visible);
                !ops.fail_corner
            },
        );
    }

    #[test]
    fn native_window_cache_steady_frames_issue_zero_native_calls() {
        let mut cache = NativeWindowCache::new_visible(true);
        let mut ops = MockNativeOps::default();

        // Steady visible frames: zero Win32 calls.
        for _ in 0..10 {
            let desired = native_dock_visibility(false, false, 0.0, false, false);
            let corner = show_desktop_corner_should_be_visible(true, false, desired);
            run_reconcile(&mut cache, &mut ops, desired, corner);
        }
        assert_eq!(ops.passthrough_calls, [] as [bool; 0]);
        assert_eq!(ops.hidden_calls, [] as [bool; 0]);
        assert_eq!(ops.corner_calls, [] as [bool; 0]);

        // Tuck animation frames (0.0 .. 0.98): only ONE style write at start,
        // then zero native calls for every subsequent animation frame until >= 0.99.
        for step in 0..20 {
            let progress = step as f32 * 0.049; // 0.0 .. 0.931
            let desired = native_dock_visibility(true, false, progress, false, false);
            let corner = show_desktop_corner_should_be_visible(true, false, desired);
            run_reconcile(&mut cache, &mut ops, desired, corner);
        }
        assert_eq!(ops.passthrough_calls, vec![true]);
        assert_eq!(ops.hidden_calls, [] as [bool; 0]);
        assert_eq!(ops.corner_calls, [] as [bool; 0]);

        // Crosses >= 0.99 threshold: hides dock HWND and Show Desktop corner once,
        // with no redundant style write on Passthrough -> Hidden.
        for progress in [0.99, 1.0, 1.0] {
            let desired = native_dock_visibility(true, false, progress, false, false);
            let corner = show_desktop_corner_should_be_visible(true, false, desired);
            run_reconcile(&mut cache, &mut ops, desired, corner);
        }
        assert_eq!(ops.passthrough_calls, vec![true]);
        assert_eq!(ops.hidden_calls, vec![true]);
        assert_eq!(ops.corner_calls, vec![false]);

        // Edge reveal: clears WS_EX_TRANSPARENT, shows dock HWND and corner once.
        for progress in [1.0, 0.5, 0.0] {
            let desired = native_dock_visibility(false, false, progress, false, false);
            let corner = show_desktop_corner_should_be_visible(true, false, desired);
            run_reconcile(&mut cache, &mut ops, desired, corner);
        }
        assert_eq!(ops.passthrough_calls, vec![true, false]);
        assert_eq!(ops.hidden_calls, vec![true, false]);
        assert_eq!(ops.corner_calls, vec![false, true]);
    }

    #[test]
    fn native_window_cache_handles_interrupted_tuck_and_reveal() {
        let mut cache = NativeWindowCache::new_visible(true);
        let mut ops = MockNativeOps::default();

        // Visible -> Hiding (progress 0.4) -> Revealing (progress 0.4): never calls ShowWindow.
        run_reconcile(
            &mut cache,
            &mut ops,
            native_dock_visibility(true, false, 0.4, false, false),
            true,
        );
        run_reconcile(
            &mut cache,
            &mut ops,
            native_dock_visibility(false, false, 0.4, false, false),
            true,
        );
        assert_eq!(ops.passthrough_calls, vec![true, false]);
        assert_eq!(ops.hidden_calls, [] as [bool; 0]);
        assert_eq!(ops.corner_calls, [] as [bool; 0]);

        // Revealing -> Hiding again mid-reveal: flips back to Passthrough without ShowWindow.
        run_reconcile(
            &mut cache,
            &mut ops,
            native_dock_visibility(true, false, 0.2, false, false),
            true,
        );
        assert_eq!(ops.passthrough_calls, vec![true, false, true]);
        assert_eq!(ops.hidden_calls, [] as [bool; 0]);
    }

    #[test]
    fn native_window_cache_fullscreen_and_interaction_lock_transitions() {
        let mut cache = NativeWindowCache::new_visible(true);
        let mut ops = MockNativeOps::default();

        // Normal auto-hide while interaction locked stays Interactive until unlocked.
        let locked_hide = native_dock_visibility(true, false, 1.0, true, false);
        assert_eq!(locked_hide, NativeDockVisibility::Interactive);
        run_reconcile(&mut cache, &mut ops, locked_hide, true);
        assert_eq!(ops.hidden_calls, [] as [bool; 0]);
        assert_eq!(ops.passthrough_calls, [] as [bool; 0]);

        // Fullscreen overrides even an active interaction lock immediately.
        let fs_locked = native_dock_visibility(true, true, 0.0, true, false);
        assert_eq!(fs_locked, NativeDockVisibility::Hidden);
        let fs_corner = show_desktop_corner_should_be_visible(true, true, fs_locked);
        assert!(!fs_corner);
        run_reconcile(&mut cache, &mut ops, fs_locked, fs_corner);
        assert_eq!(ops.hidden_calls, vec![true]);
        assert_eq!(ops.corner_calls, vec![false]);

        // Fullscreen exits while Always auto-hide keeps target_hidden = true at progress 0.5:
        // transitions Hidden -> Passthrough (sets WS_EX_TRANSPARENT before showing).
        let after_fs_tucking = native_dock_visibility(true, false, 0.5, false, false);
        assert_eq!(after_fs_tucking, NativeDockVisibility::Passthrough);
        let corner_after_fs = show_desktop_corner_should_be_visible(true, false, after_fs_tucking);
        run_reconcile(&mut cache, &mut ops, after_fs_tucking, corner_after_fs);
        assert_eq!(ops.passthrough_calls, vec![true]);
        assert_eq!(ops.hidden_calls, vec![true, false]);
        assert_eq!(ops.corner_calls, vec![false, true]);
    }

    #[test]
    fn native_window_cache_failed_ops_do_not_commit_and_invalidation_forces_recheck() {
        let mut cache = NativeWindowCache::new_visible(true);
        let mut ops = MockNativeOps {
            fail_passthrough: true,
            ..Default::default()
        };

        // Failed style write must not commit passthrough; next frame retries.
        run_reconcile(
            &mut cache,
            &mut ops,
            NativeDockVisibility::Passthrough,
            true,
        );
        assert_eq!(cache.passthrough, Some(false));
        assert_eq!(ops.passthrough_calls, vec![true]);

        ops.fail_passthrough = false;
        run_reconcile(
            &mut cache,
            &mut ops,
            NativeDockVisibility::Passthrough,
            true,
        );
        assert_eq!(cache.passthrough, Some(true));
        assert_eq!(ops.passthrough_calls, vec![true, true]);

        // Failed hide must not commit Hidden; next frame retries.
        ops.fail_hidden = true;
        ops.fail_corner = true;
        run_reconcile(&mut cache, &mut ops, NativeDockVisibility::Hidden, false);
        assert_eq!(cache.visibility, NativeDockVisibility::Passthrough);
        assert_eq!(cache.corner_visible, Some(true));

        ops.fail_hidden = false;
        ops.fail_corner = false;
        run_reconcile(&mut cache, &mut ops, NativeDockVisibility::Hidden, false);
        assert_eq!(cache.visibility, NativeDockVisibility::Hidden);
        assert_eq!(cache.corner_visible, Some(false));
        assert_eq!(ops.hidden_calls, vec![true, true]);
        assert_eq!(ops.corner_calls, vec![false, false]);

        // Invalidation clears style/corner certainty and seeds visibility from OS.
        cache.invalidate(false);
        run_reconcile(
            &mut cache,
            &mut ops,
            NativeDockVisibility::Interactive,
            true,
        );
        assert_eq!(cache.visibility, NativeDockVisibility::Interactive);
        assert_eq!(cache.passthrough, Some(false));
        assert_eq!(cache.corner_visible, Some(true));
    }

    #[test]
    fn show_desktop_corner_policy_tracks_dock_visibility_and_fullscreen() {
        for enabled in [false, true] {
            for fullscreen in [false, true] {
                for vis in [
                    NativeDockVisibility::Interactive,
                    NativeDockVisibility::Passthrough,
                    NativeDockVisibility::Hidden,
                ] {
                    let expected = enabled && !fullscreen && vis != NativeDockVisibility::Hidden;
                    assert_eq!(
                        show_desktop_corner_should_be_visible(enabled, fullscreen, vis),
                        expected
                    );
                }
            }
        }
    }

    #[test]
    fn win_key_reveal_enabled_truth_table() {
        // Fullscreen suppression applies in every mode (including the default
        // Disabled), so the reveal must be gated by the setting alone.
        for mode in [
            AutoHideMode::Disabled,
            AutoHideMode::Smart,
            AutoHideMode::Always,
        ] {
            assert!(win_key_reveal_enabled(true, mode));
            assert!(!win_key_reveal_enabled(false, mode));
        }
    }

    #[test]
    fn multi_monitor_caches_and_edges_stay_independent() {
        let left_vertical = monitor(10, -1080, -300, 0, 1620);
        let mut primary = monitor(20, 0, 0, 2560, 1440);
        primary.dpi_scale = 1.5;

        // Edge hit on left vertical monitor does not trigger primary, and vice versa.
        assert!(cursor_at_monitor_edge(
            DockEdge::Left,
            &left_vertical,
            -1079,
            500,
            1.0
        ));
        assert!(!cursor_at_monitor_edge(
            DockEdge::Bottom,
            &primary,
            -1079,
            500,
            1.5
        ));
        assert!(cursor_at_monitor_edge(
            DockEdge::Bottom,
            &primary,
            1280,
            1439,
            1.5
        ));

        // Fullscreen hiding monitor 1 leaves monitor 2 interactive and untouched.
        let mut cache_m1 = NativeWindowCache::new_visible(true);
        let mut cache_m2 = NativeWindowCache::new_visible(true);
        let mut ops1 = MockNativeOps::default();
        let mut ops2 = MockNativeOps::default();

        run_reconcile(
            &mut cache_m1,
            &mut ops1,
            NativeDockVisibility::Hidden,
            false,
        );
        run_reconcile(
            &mut cache_m2,
            &mut ops2,
            NativeDockVisibility::Interactive,
            true,
        );
        assert_eq!(cache_m1.visibility, NativeDockVisibility::Hidden);
        assert_eq!(cache_m2.visibility, NativeDockVisibility::Interactive);
        assert_eq!(ops1.hidden_calls, vec![true]);
        assert_eq!(ops2.hidden_calls, [] as [bool; 0]);
    }

    #[test]
    fn native_visibility_without_fullscreen_keeps_per_monitor_states() {
        // Regression guard for #246 multi-monitor leak: the native decision must
        // not depend on another monitor unless the dock is already visually
        // hidden. Visible/interactive docks stay interactive.
        assert_eq!(
            native_dock_visibility(false, false, 0.0, false, false),
            NativeDockVisibility::Interactive
        );
        // Visually hidden dock, no fullscreen anywhere: WS_EX_TRANSPARENT slide.
        assert_eq!(
            native_dock_visibility(true, false, 0.3, false, false),
            NativeDockVisibility::Passthrough
        );
        // Visually hidden and tucked, another monitor has fullscreen: HWND must
        // leave cross-process hit testing.
        assert_eq!(
            native_dock_visibility(true, false, 1.0, false, true),
            NativeDockVisibility::Hidden
        );
        // Another monitor's fullscreen must never touch an interacted dock.
        assert_eq!(
            native_dock_visibility(true, false, 1.0, true, true),
            NativeDockVisibility::Interactive
        );
    }

    #[test]
    fn visual_hidden_state_is_per_monitor() {
        // Regression guard (#246): the old `fullscreen_coverage_monitor` folded
        // *any* monitor's fullscreen into this dock's own-monitor flag, tucking
        // the visible dock next to a game on another display. A dock must see
        // only its own coverage here.
        //
        // Visual auto-hide relies on `fullscreen_on_own_monitor` only. Another
        // monitor's coverage (the native-only input) must not set it.
        let mut docks = [false; 2];
        // Fullscreen only on A: A hides, B stays visible.
        docks[0] = resolve_auto_hide_should_hide(
            AutoHideMode::Smart,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
        );
        docks[1] = resolve_auto_hide_should_hide(
            AutoHideMode::Smart,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
        );
        assert!(docks[0]);
        assert!(!docks[1]);

        // Fullscreen moves A -> B.
        let a_after_move = resolve_auto_hide_should_hide(
            AutoHideMode::Smart,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
        );
        let b_after_move = resolve_auto_hide_should_hide(
            AutoHideMode::Smart,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
        );
        assert!(!a_after_move);
        assert!(b_after_move);

        // Different auto-hide policies: Smart dock overlapped by a window on A,
        // Disabled dock on B stays shown even when A has fullscreen.
        let smart_overlap = resolve_auto_hide_should_hide(
            AutoHideMode::Smart,
            false,
            false,
            false,
            false,
            true,
            false,
            false,
            false,
        );
        let disabled_fullscreen_elsewhere = native_dock_visibility(false, false, 0.0, false, true);
        assert!(smart_overlap);
        assert_eq!(
            disabled_fullscreen_elsewhere,
            NativeDockVisibility::Interactive
        );

        // Corner and Win-key gating are per monitor as well.
        assert!(!show_desktop_corner_should_be_visible(
            true,
            true,
            NativeDockVisibility::Hidden
        ));
        assert!(show_desktop_corner_should_be_visible(
            true,
            false,
            NativeDockVisibility::Interactive
        ));
        // Edge reveal is gated by the dock's own fullscreen only.
        assert!(!edge_reveal_requested(true, true, true));
        assert!(edge_reveal_requested(true, true, false));
        // Win-key overrides fullscreen for the dock whose monitor hosts the game.
        assert!(!resolve_auto_hide_should_hide(
            AutoHideMode::Smart,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
        ));
    }

    #[test]
    fn effective_win_key_hold_truth_table() {
        // The setting is the master gate in every combination.
        assert!(!effective_win_key_hold(false, true, true));
        assert!(!effective_win_key_hold(false, false, false));
        // Grace window alone keeps the reveal alive.
        assert!(effective_win_key_hold(true, true, false));
        // Start open on the dock's monitor holds the reveal even after the
        // 600 ms grace expired (or never armed under a UIPI block).
        assert!(effective_win_key_hold(true, false, true));
        // Neither grace nor an open Start menu: no hold.
        assert!(!effective_win_key_hold(true, false, false));
    }

    #[test]
    fn start_menu_matches_monitor_scopes_the_hold() {
        // Closed menu never matches, regardless of handles.
        assert!(!start_menu_matches_monitor(false, 10, 10));
        assert!(!start_menu_matches_monitor(false, 0, 0));
        // Same monitor matches.
        assert!(start_menu_matches_monitor(true, 10, 10));
        // Different monitor does not.
        assert!(!start_menu_matches_monitor(true, 20, 10));
        // Single-monitor synthetic fallback and unknown Start HWND match.
        assert!(start_menu_matches_monitor(true, 10, 0));
        assert!(start_menu_matches_monitor(true, 0, 10));
    }

    #[test]
    fn win_key_reveal_arms_only_on_the_target_monitor_in_fullscreen() {
        // Non-fullscreen docks arm exactly as before.
        assert!(should_arm_win_key_reveal_on_monitor(false, 20, 10));
        assert!(should_arm_win_key_reveal_on_monitor(false, 10, 10));
        // Fullscreen on Monitor 1: the dock there arms, Monitor 2's does not.
        assert!(should_arm_win_key_reveal_on_monitor(true, 10, 10));
        assert!(!should_arm_win_key_reveal_on_monitor(true, 20, 10));
        // Synthetic single-monitor fallback and unknown target arm.
        assert!(should_arm_win_key_reveal_on_monitor(true, 10, 0));
        assert!(should_arm_win_key_reveal_on_monitor(true, 0, 10));
    }

    #[test]
    fn revealed_guard_arms_for_fullscreen_and_win_key_reveals() {
        // Disabled on the desktop: nothing to guard.
        assert!(!should_arm_revealed_guard(
            AutoHideMode::Disabled,
            false,
            false,
            false
        ));
        // Disabled but revealed over a fullscreen app: guard must tick so the
        // dock re-hides once Start closes and the grace expires.
        assert!(should_arm_revealed_guard(
            AutoHideMode::Disabled,
            false,
            true,
            false
        ));
        // Disabled on the desktop but held by the Win-key grace/Start session.
        assert!(should_arm_revealed_guard(
            AutoHideMode::Disabled,
            false,
            false,
            true
        ));
        // Smart/Always revealed docks keep the existing guard behaviour.
        assert!(should_arm_revealed_guard(
            AutoHideMode::Smart,
            false,
            false,
            false
        ));
        assert!(should_arm_revealed_guard(
            AutoHideMode::Always,
            false,
            false,
            false
        ));
        // A hiding/hidden dock never needs the guard.
        assert!(!should_arm_revealed_guard(
            AutoHideMode::Always,
            true,
            true,
            true
        ));
    }

    #[test]
    fn fullscreen_disabled_mode_reveals_on_win_key_then_rehides() {
        let hold = effective_win_key_hold(true, true, true);
        assert!(!resolve_auto_hide_should_hide(
            AutoHideMode::Disabled,
            true,
            false,
            false,
            false,
            true,
            true,
            false,
            hold,
        ));
        // Start closed and grace expired: fullscreen suppression wins again.
        assert!(resolve_auto_hide_should_hide(
            AutoHideMode::Disabled,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
        ));
    }

    #[test]
    fn fullscreen_smart_always_stay_revealed_while_start_is_open() {
        for mode in [AutoHideMode::Smart, AutoHideMode::Always] {
            // Grace expired (600 ms) but Start is still open on this monitor.
            let hold = effective_win_key_hold(true, false, true);
            assert!(!resolve_auto_hide_should_hide(
                mode, true, false, false, false, true, true, false, hold,
            ));
            // Start closes: the fullscreen app hides the dock again.
            assert!(resolve_auto_hide_should_hide(
                mode, true, false, false, false, false, false, false, false,
            ));
        }
    }

    #[test]
    fn maximized_unanchored_start_keeps_dock_revealed_until_close() {
        for mode in [AutoHideMode::Smart, AutoHideMode::Always] {
            // Maximized window overlaps the dock (overlap=true), Start could not
            // be anchored (fallback=true) but the Win-key hold is active.
            let hold = effective_win_key_hold(true, false, true);
            assert!(!resolve_auto_hide_should_hide(
                mode, false, true, false, false, true, true, false, hold,
            ));
            // Start closes while the maximized window remains: overlap/Always
            // hides the dock again (start_fallback=false, start_menu_open=false).
            assert!(resolve_auto_hide_should_hide(
                mode, false, false, false, false, true, false, false, false,
            ));
        }
    }

    #[test]
    fn composed_start_menu_policy_matrix_scopes_monitors_and_settings() {
        // Composes `start_menu_matches_monitor` + `effective_win_key_hold` +
        // `start_menu_hide_fallback` + `resolve_auto_hide_should_hide` end-to-end.
        const OWN_MON: usize = 10;
        const OTHER_MON: usize = 20;

        for mode in [
            AutoHideMode::Disabled,
            AutoHideMode::Smart,
            AutoHideMode::Always,
        ] {
            for (fullscreen, overlap) in [(true, true), (false, true), (false, false)] {
                for (start_open, start_mon) in [(true, OWN_MON), (true, OTHER_MON), (false, 0)] {
                    for reveal_on in [true, false] {
                        let start_on_own =
                            start_menu_matches_monitor(start_open, start_mon, OWN_MON);
                        let hold = effective_win_key_hold(reveal_on, false, start_on_own);
                        // Unanchored Start (`anchored=false, pending=false`) on own monitor.
                        let fallback = start_menu_hide_fallback(start_on_own, false, false, mode);
                        let should_hide = resolve_auto_hide_should_hide(
                            mode,
                            fullscreen,
                            fallback,
                            false,
                            false,
                            overlap,
                            start_on_own,
                            false,
                            hold,
                        );
                        let expected_hide = if hold {
                            false
                        } else if fullscreen || fallback {
                            true
                        } else {
                            match mode {
                                AutoHideMode::Disabled | AutoHideMode::Unknown => false,
                                AutoHideMode::Smart => overlap && !start_on_own,
                                AutoHideMode::Always => !start_on_own,
                            }
                        };
                        assert_eq!(
                            should_hide, expected_hide,
                            "mode={mode:?} fs={fullscreen} ov={overlap} open={start_open} mon={start_mon} reveal={reveal_on}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn start_menu_on_other_monitor_does_not_hold_this_dock() {
        let on_own = start_menu_matches_monitor(true, 20, 10);
        assert!(!on_own);
        let hold = effective_win_key_hold(true, false, on_own);
        assert!(!hold);
        // Fullscreen dock on Monitor 1 stays hidden when Start opens on Monitor 2.
        assert!(resolve_auto_hide_should_hide(
            AutoHideMode::Disabled,
            true,
            false,
            false,
            false,
            true,
            on_own,
            false,
            hold,
        ));
        // Maximized Smart/Always dock on Monitor 1 also stays hidden when Start is on Monitor 2.
        for mode in [AutoHideMode::Smart, AutoHideMode::Always] {
            assert!(resolve_auto_hide_should_hide(
                mode, false, false, false, false, true, on_own, false, hold,
            ));
        }
    }

    #[test]
    fn disabled_mode_does_not_arm_guard_when_win_key_reveal_is_off() {
        let hold = effective_win_key_hold(false, false, true);
        assert!(!hold);
        assert!(!should_arm_revealed_guard(
            AutoHideMode::Disabled,
            false,
            false,
            hold,
        ));
    }

    #[test]
    fn empty_window_rect_is_rejected_for_monitor_scoping() {
        assert!(!window_rect_is_non_empty(0, 0, 0, 0));
        assert!(!window_rect_is_non_empty(100, 100, 100, 200));
        assert!(!window_rect_is_non_empty(100, 200, 50, 300));
        assert!(window_rect_is_non_empty(0, 0, 640, 720));
        assert!(window_rect_is_non_empty(-1920, 0, -1280, 720));
    }

    #[test]
    fn collect_live_dock_hwnds_filters_zero_entries() {
        assert_eq!(
            collect_live_dock_hwnds(&[0, 0x101, 0, 0x202]),
            vec![0x101, 0x202]
        );
        assert_eq!(collect_live_dock_hwnds(&[0, 0]), Vec::<usize>::new());
    }

    #[test]
    fn fullscreen_stays_hidden_when_win_key_reveal_is_off() {
        let hold = effective_win_key_hold(false, false, true);
        assert!(resolve_auto_hide_should_hide(
            AutoHideMode::Smart,
            true,
            false,
            false,
            false,
            true,
            true,
            false,
            hold,
        ));
    }

    #[test]
    fn coverage_input_is_scoped_to_hidden_docks_and_resets_when_visible() {
        // The native coverage input must be an input of the hidden dock only.
        // A visible dock ignores another monitor's fullscreen app entirely, so
        // ongoing evaluation cannot flip the visual state through it.
        let visible_elsewhere = native_dock_visibility(false, false, 0.0, false, true);
        assert_eq!(visible_elsewhere, NativeDockVisibility::Interactive);
        let visible_own = native_dock_visibility(false, true, 0.0, false, true);
        assert_eq!(
            visible_own,
            NativeDockVisibility::Interactive,
            "Win-key reveal keeps it interactive"
        );
        // Once hidden & tucked, a covered monitor removes the HWND.
        assert_eq!(
            native_dock_visibility(true, false, 1.0, false, true),
            NativeDockVisibility::Hidden
        );
        // Fullscreen exit (coverage input back to false) reveals normally again.
        assert_eq!(
            native_dock_visibility(true, false, 1.0, false, false),
            NativeDockVisibility::Hidden,
            "auto-hide tuck still hides without fullscreen"
        );
        assert_eq!(
            native_dock_visibility(true, false, 0.9, false, false),
            NativeDockVisibility::Passthrough
        );
    }

    #[test]
    fn native_and_visual_state_are_separate_for_a_delayed_dock() {
        // A dock that visualizes "hidden" but still slides (Passthrough) must
        // drop its HWND when another monitor is covered by fullscreen, without
        // changing its visual target.
        let center = NativeDockVisibility::Passthrough;
        assert_ne!(
            native_dock_visibility(true, false, 0.5, false, true),
            center,
            "native and visual visibility must diverge for a hidden dock during fullscreen elsewhere"
        );
    }

    const CROSS_PROC_HELPER_ENV: &str = "OPENTASKBAR_CROSS_PROC_TARGET_RECT";

    #[test]
    fn cross_process_target_window_helper() {
        use std::io::{BufRead, Write};
        use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
            HWND_TOPMOST, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
            RegisterClassExW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetWindowPos, ShowWindow,
            TranslateMessage, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
            WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        };

        let Ok(spec) = std::env::var(CROSS_PROC_HELPER_ENV) else {
            return;
        };
        let parts: Vec<i32> = spec.split(',').filter_map(|s| s.parse().ok()).collect();
        if parts.len() != 4 {
            return;
        }
        let (x, y, w, h) = (parts[0], parts[1], parts[2], parts[3]);

        static LDOWN_COUNT: AtomicU32 = AtomicU32::new(0);
        static RDOWN_COUNT: AtomicU32 = AtomicU32::new(0);
        static DBL_COUNT: AtomicU32 = AtomicU32::new(0);
        static WHEEL_COUNT: AtomicU32 = AtomicU32::new(0);

        unsafe extern "system" fn target_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            match msg {
                WM_LBUTTONDOWN => {
                    LDOWN_COUNT.fetch_add(1, AtomicOrdering::SeqCst);
                    0
                }
                WM_RBUTTONDOWN => {
                    RDOWN_COUNT.fetch_add(1, AtomicOrdering::SeqCst);
                    0
                }
                WM_LBUTTONDBLCLK => {
                    DBL_COUNT.fetch_add(1, AtomicOrdering::SeqCst);
                    0
                }
                WM_MOUSEWHEEL => {
                    WHEEL_COUNT.fetch_add(1, AtomicOrdering::SeqCst);
                    0
                }
                // SAFETY: delegates all standard window messages to DefWindowProcW.
                _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
        }

        let class_name = opentaskbar_core::wide("OpenTaskBarCrossProcTarget");
        // SAFETY: registering a local test window class and creating a non-activating
        // popup target window in this child process.
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(target_proc),
                hInstance: hinst,
                lpszClassName: class_name.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                opentaskbar_core::wide("target").as_ptr(),
                WS_POPUP,
                x,
                y,
                w,
                h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let mut stdout = std::io::stdout().lock();
            let _ = writeln!(stdout, "READY {}", hwnd as usize);
            let _ = stdout.flush();

            let (tx, rx) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || {
                let mut line = String::new();
                let _ = std::io::stdin().lock().read_line(&mut line);
                let _ = tx.send(());
            });

            loop {
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if rx.try_recv().is_ok() {
                    break;
                }
                MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 15, QS_ALLINPUT);
            }
            let _ = writeln!(
                stdout,
                "COUNTS {} {} {} {}",
                LDOWN_COUNT.load(AtomicOrdering::SeqCst),
                RDOWN_COUNT.load(AtomicOrdering::SeqCst),
                DBL_COUNT.load(AtomicOrdering::SeqCst),
                WHEEL_COUNT.load(AtomicOrdering::SeqCst),
            );
            let _ = stdout.flush();
            DestroyWindow(hwnd);
        }
    }

    #[test]
    fn real_win32_hidden_dock_and_corner_pass_cross_process_hit_testing() {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
        use windows_sys::Win32::Foundation::SIZE;
        use windows_sys::Win32::Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
            CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
            SelectObject,
        };
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWL_EXSTYLE,
            GetForegroundWindow, GetWindowLongPtrW, HWND_TOPMOST, IsWindowVisible, PM_REMOVE,
            PeekMessageW, PostMessageW, RegisterClassExW, SMTO_ABORTIFHUNG, SW_HIDE,
            SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SendMessageTimeoutW,
            SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
            WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_NCHITTEST, WM_RBUTTONDOWN, WM_USER,
            WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WindowFromPoint,
        };

        const WM_APP_TEST_PING: u32 = WM_USER + 77;
        static PINGS_RECEIVED: AtomicUsize = AtomicUsize::new(0);

        unsafe extern "system" fn dock_test_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            if msg == WM_APP_TEST_PING {
                PINGS_RECEIVED.fetch_add(1, AtomicOrdering::SeqCst);
                return 1;
            }
            // SAFETY: delegates all other messages to DefWindowProcW.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let mut child = match Command::new(exe)
            .arg("--exact")
            .arg("dock::autohide::tests::cross_process_target_window_helper")
            .arg("--nocapture")
            .env(CROSS_PROC_HELPER_ENV, "180,180,360,120")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => return,
        };

        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            return;
        };
        let mut reader = BufReader::new(stdout);
        let mut target_hwnd_val = 0usize;
        for _ in 0..32 {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if let Some(val) = line
                        .trim()
                        .strip_prefix("READY ")
                        .and_then(|s| s.parse::<usize>().ok())
                    {
                        target_hwnd_val = val;
                        break;
                    }
                }
            }
        }
        assert_ne!(
            target_hwnd_val, 0,
            "child test process must report its target HWND"
        );
        let target_hwnd = target_hwnd_val as HWND;

        let dock_pt = POINT { x: 260, y: 230 };
        let corner_pt = POINT { x: 515, y: 230 };
        let mut verified_desktop_hit_testing = false;

        // SAFETY: creates temporary dock and corner test windows on the UI thread,
        // verifies WindowFromPoint across processes, and destroys all test windows.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            let pump = |msg: &mut MSG| {
                while PeekMessageW(msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(msg);
                    DispatchMessageW(msg);
                }
            };
            pump(&mut msg);

            // If the test desktop has no interactive window station (e.g. locked session)
            // or a system modal covers the test rect, WindowFromPoint won't see the
            // child window at all — skip assertions rather than false-failing.
            let baseline_dock_pt = WindowFromPoint(dock_pt);
            let baseline_corner_pt = WindowFromPoint(corner_pt);
            if baseline_dock_pt == target_hwnd && baseline_corner_pt == target_hwnd {
                verified_desktop_hit_testing = true;
                let hinst = GetModuleHandleW(std::ptr::null());
                let dock_class = opentaskbar_core::wide("OpenTaskBarAutoHideTestDock");
                let corner_class = opentaskbar_core::wide("OpenTaskBarAutoHideTestCorner");
                let wc_dock = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(dock_test_proc),
                    hInstance: hinst,
                    lpszClassName: dock_class.as_ptr(),
                    ..std::mem::zeroed()
                };
                let wc_corner = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(DefWindowProcW),
                    hInstance: hinst,
                    lpszClassName: corner_class.as_ptr(),
                    ..std::mem::zeroed()
                };
                RegisterClassExW(&wc_dock);
                RegisterClassExW(&wc_corner);

                // Omit WS_EX_NOACTIVATE on dock_hwnd just like production `run.rs`
                // so SW_SHOWNOACTIVATE is genuinely verified not to steal focus.
                let dock_hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
                    dock_class.as_ptr(),
                    opentaskbar_core::wide("dock").as_ptr(),
                    WS_POPUP,
                    180,
                    180,
                    320,
                    90,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                let corner_hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                    corner_class.as_ptr(),
                    opentaskbar_core::wide("").as_ptr(),
                    WS_POPUP,
                    505,
                    180,
                    20,
                    90,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                assert!(!dock_hwnd.is_null() && !corner_hwnd.is_null());

                // Paint alpha=1 invisible hit-testable pixels matching ShowDesktopCorner.
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: 20,
                        biHeight: -90,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        ..std::mem::zeroed()
                    },
                    ..std::mem::zeroed()
                };
                let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
                let bmp =
                    CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                if !dc.is_null() && !bmp.is_null() && !bits.is_null() {
                    let old = SelectObject(dc, bmp as _);
                    let px_slice = std::slice::from_raw_parts_mut(bits.cast::<u8>(), 20 * 90 * 4);
                    for px in px_slice.as_chunks_mut::<4>().0 {
                        px[0] = 0;
                        px[1] = 0;
                        px[2] = 0;
                        px[3] = 1;
                    }
                    let sz = SIZE { cx: 20, cy: 90 };
                    let src = POINT { x: 0, y: 0 };
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    let _ = UpdateLayeredWindow(
                        corner_hwnd,
                        std::ptr::null_mut(),
                        std::ptr::null(),
                        &sz,
                        dc,
                        &src,
                        0,
                        &blend,
                        ULW_ALPHA,
                    );
                    SelectObject(dc, old);
                }
                if !bmp.is_null() {
                    DeleteObject(bmp as _);
                }
                if !dc.is_null() {
                    DeleteDC(dc);
                }

                SetWindowPos(
                    dock_hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
                SetWindowPos(
                    corner_hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
                ShowWindow(dock_hwnd, SW_SHOWNOACTIVATE);
                ShowWindow(corner_hwnd, SW_SHOWNOACTIVATE);
                pump(&mut msg);

                // 1) Visible: dock and alpha=1 corner intercept WindowFromPoint.
                assert_eq!(WindowFromPoint(dock_pt), dock_hwnd);
                assert_eq!(WindowFromPoint(corner_pt), corner_hwnd);

                // 2) Passthrough during tuck: WS_EX_TRANSPARENT style is genuinely applied.
                assert!(apply_hwnd_passthrough(dock_hwnd, true));
                let ex_passthrough = GetWindowLongPtrW(dock_hwnd, GWL_EXSTYLE) as u32;
                assert_ne!(ex_passthrough & WS_EX_TRANSPARENT, 0);
                pump(&mut msg);

                // 3) Hidden (tuck complete / fullscreen): SW_HIDE removes dock AND corner
                // from cross-process hit testing; target process owns both points.
                assert!(apply_hwnd_hidden(dock_hwnd, true));
                ShowWindow(corner_hwnd, SW_HIDE);
                pump(&mut msg);
                assert_eq!(IsWindowVisible(dock_hwnd), 0);
                assert_eq!(IsWindowVisible(corner_hwnd), 0);
                let hit_dock = WindowFromPoint(dock_pt);
                let hit_corner = WindowFromPoint(corner_pt);
                assert_eq!(hit_dock, target_hwnd);
                assert_eq!(hit_corner, target_hwnd);

                // Cross-process WM_NCHITTEST and pointer events dispatched to the
                // hit-test winners reach the other process's HWND.
                let lparam_pt = ((dock_pt.y as u16 as isize) << 16) | (dock_pt.x as u16 as isize);
                let mut hit_res: usize = 0;
                let sent = SendMessageTimeoutW(
                    hit_dock,
                    WM_NCHITTEST,
                    0,
                    lparam_pt,
                    SMTO_ABORTIFHUNG,
                    500,
                    &mut hit_res,
                );
                assert_ne!(sent, 0);
                assert_eq!(hit_res, 1);

                for (hwnd_target, msg_id, wparam_val) in [
                    (hit_dock, WM_LBUTTONDOWN, 0x0001usize),
                    (hit_corner, WM_LBUTTONDOWN, 0x0001usize),
                    (hit_dock, WM_RBUTTONDOWN, 0x0002usize),
                    (hit_dock, WM_LBUTTONDBLCLK, 0x0001usize),
                    (hit_dock, WM_MOUSEWHEEL, (120i16 as u16 as usize) << 16),
                ] {
                    let mut reply: usize = 0;
                    let ok = SendMessageTimeoutW(
                        hwnd_target,
                        msg_id,
                        wparam_val,
                        0,
                        SMTO_ABORTIFHUNG,
                        500,
                        &mut reply,
                    );
                    assert_ne!(ok, 0);
                }

                // Hidden dock HWND still receives private WM_APP_* messages (edge reveal).
                let pings_before = PINGS_RECEIVED.load(AtomicOrdering::SeqCst);
                let _ = PostMessageW(dock_hwnd, WM_APP_TEST_PING, 0, 0);
                pump(&mut msg);
                assert_eq!(
                    PINGS_RECEIVED.load(AtomicOrdering::SeqCst),
                    pings_before + 1
                );

                // 4) Reveal: clears WS_EX_TRANSPARENT, restores with SW_SHOWNOACTIVATE
                // without stealing foreground focus, and becomes hit-testable again.
                let fg_before = GetForegroundWindow();
                assert!(apply_hwnd_passthrough(dock_hwnd, false));
                assert!(apply_hwnd_hidden(dock_hwnd, false));
                ShowWindow(corner_hwnd, SW_SHOWNOACTIVATE);
                pump(&mut msg);
                assert_ne!(IsWindowVisible(dock_hwnd), 0);
                assert_eq!(
                    GetWindowLongPtrW(dock_hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT,
                    0
                );
                assert_eq!(WindowFromPoint(dock_pt), dock_hwnd);
                assert_eq!(WindowFromPoint(corner_pt), corner_hwnd);
                if fg_before != dock_hwnd {
                    assert_ne!(GetForegroundWindow(), dock_hwnd);
                }

                DestroyWindow(corner_hwnd);
                DestroyWindow(dock_hwnd);
            }
        }

        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "exit");
        }
        if verified_desktop_hit_testing {
            let mut saw_counts = false;
            for _ in 0..32 {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if let Some(counts) = line.trim().strip_prefix("COUNTS ") {
                            assert_eq!(counts, "2 1 1 1");
                            saw_counts = true;
                            break;
                        }
                    }
                }
            }
            assert!(
                saw_counts,
                "child process must report cross-process pointer event counts"
            );
        }
        let _ = child.wait();
    }

    #[test]
    fn passive_edge_hover_stays_suppressed_in_fullscreen() {
        assert!(!edge_reveal_requested(true, true, true));
        assert!(resolve_auto_hide_should_hide(
            AutoHideMode::Smart,
            true,
            false,
            false,
            true,
            true,
            false,
            false,
            false,
        ));
        // Outside fullscreen the edge band still reveals normally.
        assert!(edge_reveal_requested(true, true, false));
    }

    #[test]
    fn hide_slide_reveal_is_fluid_and_tuck_is_gentle() {
        use opentaskbar_ui::motion::MotionPreset;
        assert_eq!(
            (SPRING_HIDE_REVEAL.omega, SPRING_HIDE_REVEAL.zeta),
            MotionPreset::Fluid.omega_zeta()
        );
        assert_eq!(
            (SPRING_HIDE_TUCK.omega, SPRING_HIDE_TUCK.zeta),
            MotionPreset::Gentle.omega_zeta()
        );
        // Both presets keep the progress bounds of the slide unit.
        for params in [SPRING_HIDE_REVEAL, SPRING_HIDE_TUCK] {
            assert_eq!((params.min_bound, params.max_bound), (0.0, 1.0));
        }

        let t0 = Instant::now();
        let mut reveal = MotionChannel::new(1.0, SPRING_HIDE_REVEAL);
        let HideSlidePlan::Native {
            progress: reveal_curve,
            deadline: reveal_deadline,
        } = plan_hide_slide(&mut reveal, false, true, t0, true)
        else {
            panic!("a reveal must fly natively");
        };
        assert_eq!(reveal_curve.value, 0.0);

        let mut tuck = MotionChannel::new(0.0, SPRING_HIDE_TUCK);
        let HideSlidePlan::Native {
            deadline: tuck_deadline,
            ..
        } = plan_hide_slide(&mut tuck, true, true, t0, true)
        else {
            panic!("a tuck must fly natively");
        };
        assert!(
            tuck_deadline > reveal_deadline,
            "the Gentle tuck settles later than the Fluid reveal"
        );
    }

    #[test]
    fn hide_slide_mid_flight_reversal_never_jumps() {
        let t0 = Instant::now();
        let mut motion = MotionChannel::new(1.0, SPRING_HIDE_REVEAL);
        assert!(matches!(
            plan_hide_slide(&mut motion, false, true, t0, true),
            HideSlidePlan::Native { .. }
        ));
        // Mid-reveal: the dock is partway out and still moving.
        let mid = t0 + std::time::Duration::from_millis(70);
        motion.sample(mid);
        let (value, vel) = (motion.value, motion.vel);
        assert!(
            value > 0.05 && value < 0.95,
            "the sample must be mid-flight, got {value}"
        );
        assert!(vel < 0.0, "the reveal is still sliding out");

        // An edge hit reverses the slide mid-show: the tuck must continue
        // from the exact sampled state — no jump in position or velocity.
        let HideSlidePlan::Native { progress, .. } =
            plan_hide_slide(&mut motion, true, true, mid, true)
        else {
            panic!("the reversal must keep flying");
        };
        assert!(
            (progress.sample(0.0) - value).abs() < 1e-4,
            "position jumped on reversal: {} -> {}",
            value,
            progress.sample(0.0)
        );
        assert!(
            (progress.segments()[0].c1 - vel).abs() < 1e-3,
            "velocity jumped"
        );
        assert_eq!(progress.value, 1.0);
    }

    #[test]
    fn hide_slide_settles_to_idle_zero_fps() {
        // Stepped fallback (glass host active): a tuck from shown settles,
        // then requests no frames.
        let mut motion = MotionChannel::new(0.0, SPRING_HIDE_TUCK);
        assert_eq!(
            plan_hide_slide(&mut motion, true, false, Instant::now(), true),
            HideSlidePlan::Stepped
        );
        assert!(hide_slide_needs_frames(false, motion.active));
        let mut frames = 0;
        while motion.step(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 240, "the tuck spring never settled");
        }
        assert_eq!(motion.value, 1.0);
        assert_eq!(motion.vel, 0.0);
        assert!(
            !hide_slide_needs_frames(false, motion.active),
            "a settled stepped slide must not request frames"
        );

        // Native flight: the compositor plays it, so the producer stays parked
        // for the whole flight and the settle timer is the only wake-up.
        let mut native = MotionChannel::new(1.0, SPRING_HIDE_REVEAL);
        let HideSlidePlan::Native { deadline, .. } =
            plan_hide_slide(&mut native, false, true, Instant::now(), true)
        else {
            panic!("must fly natively");
        };
        assert!(native.active);
        assert!(!hide_slide_needs_frames(true, native.active));
        assert!(deadline > Instant::now());
        // Past the deadline the closed form snaps to rest: idle again.
        native.sample(deadline + std::time::Duration::from_millis(1));
        assert!(!native.active);
        assert_eq!(native.value, 0.0);
        assert!(!hide_slide_needs_frames(true, native.active));
    }

    #[test]
    fn hide_slide_reduced_motion_jumps_with_zero_curves() {
        let t0 = Instant::now();
        let mut motion = MotionChannel::new(0.3, SPRING_HIDE_TUCK);
        assert_eq!(
            plan_hide_slide(&mut motion, true, true, t0, false),
            HideSlidePlan::Snap(1.0)
        );
        assert_eq!((motion.value, motion.vel, motion.active), (1.0, 0.0, false));
        assert_eq!(motion.deadline(), None, "reduced motion must arm nothing");
        assert_eq!(motion.curve(), Curve::hold(1.0));

        // Already at rest: no flight is armed even with motion on.
        assert_eq!(
            plan_hide_slide(&mut motion, true, true, t0, true),
            HideSlidePlan::Snap(1.0)
        );
    }

    #[test]
    fn stale_mouse_tracking_reconciles_only_when_pointer_left_and_no_drag() {
        assert!(should_reconcile_stale_mouse_tracking(true, false, false));
        assert!(!should_reconcile_stale_mouse_tracking(false, false, false));
        assert!(!should_reconcile_stale_mouse_tracking(true, true, false));
        assert!(!should_reconcile_stale_mouse_tracking(true, false, true));
    }

    #[test]
    fn attention_reveal_respects_setting_fullscreen_and_start_fallback() {
        assert!(attention_reveal_should_hold(true, false, false, true));
        assert!(!attention_reveal_should_hold(false, false, false, true));
        assert!(!attention_reveal_should_hold(true, true, false, true));
        assert!(!attention_reveal_should_hold(true, false, true, true));
        assert!(!attention_reveal_should_hold(true, false, false, false));
    }
}
