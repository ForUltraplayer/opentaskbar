#![allow(clippy::borrow_as_ptr)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(
    clippy::cast_lossless,
    clippy::duration_suboptimal_units,
    clippy::fn_params_excessive_bools
)]
use crate::dock::dynamic_island::card_kit::{
    ACTION_H, ACTION_MAX_SINGLE_W, CHIP_H, CardStack, chip_bar, metric_row,
};
use crate::dock::dynamic_island::*;
use crate::widgets::island_productivity::{ProductivityChip, ProductivityDetail};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};

/// Change the Island destination without discarding an existing shared Dock
/// destination. Moving back to the taskbar keeps its selected display.
pub(crate) fn set_widget_context_placement(
    settings: &mut DockSettings,
    widget_id: &str,
    island: policy::WidgetPlacementTarget,
) {
    use policy::WidgetPlacementTarget;

    let current = settings
        .dynamic_island_placements
        .iter()
        .find(|(id, _)| policy::same_widget_id(id, widget_id))
        .map(|(_, target)| policy::widget_placement_targets(Some(target)));
    let mut targets = current.unwrap_or_else(|| policy::widget_placement_targets(None));
    if island == WidgetPlacementTarget::Disabled {
        if targets.dock == WidgetPlacementTarget::Disabled {
            targets.dock = WidgetPlacementTarget::All;
        }
    } else if targets.island == WidgetPlacementTarget::Disabled {
        // The existing taskbar-only action moves the widget to the Island.
        targets.dock = WidgetPlacementTarget::Disabled;
    }
    targets.island = island;
    settings
        .dynamic_island_placements
        .retain(|id, _| !policy::same_widget_id(id, widget_id));
    if let Some(target) = policy::encode_widget_placement_targets(&targets) {
        settings.dynamic_island_placements.insert(
            opentaskbar_core::settings::canonical_widget_setting_id(widget_id),
            target,
        );
    }
}

pub const COMPACT_HEIGHT_DIPS: f32 = island_geo::COMPACT_HEIGHT_DIPS;
#[allow(dead_code)]
pub const EXPANDED_HEIGHT_DIPS: f32 = island_geo::EXPANDED_HEIGHT_DIPS;
/// Chip height when the header has no page dots (single page).
pub const CHIP_H_DIPS: f32 = 38.0;
/// Chip height when the bottom of the header carries the page dots.
pub const PAGED_CHIP_H_DIPS: f32 = 34.0;
/// Minimum width used for monitor width limits and the edge-reveal target.
pub const MIN_COMPACT_WIDTH_DIPS: f32 = 150.0;
/// Full-size details width and upper bound for the compact header.
pub const FIXED_WIDTH_DIPS: f32 = 440.0;
/// Tighter expanded height for the unified Media card (header chip is hidden).
pub const MEDIA_EXPANDED_HEIGHT_DIPS: f32 = 208.0;
/// Expanded height for the Clock + monthly mini-calendar card (header chip is hidden).
pub const CLOCK_EXPANDED_HEIGHT_DIPS: f32 = 220.0;
/// Extra height added below the Clock + mini-calendar columns when a day's note drawer is open.
pub const CLOCK_NOTES_DRAWER_HEIGHT_DIPS: f32 = 96.0;
/// Expanded height for the Weather + 3-day thermal forecast card (header chip is hidden).
pub const WEATHER_EXPANDED_HEIGHT_DIPS: f32 = 222.0;
/// Expanded height for the Developer & Analytics unified card (header chip is hidden).
pub const DEV_EXPANDED_HEIGHT_DIPS: f32 = 224.0;

/// Returns `true` for Pack 5–6 Developer & Analytics widgets (strictly excluding `AiUsage*`).
pub fn is_dev_analytics_widget(widget_id: &str) -> bool {
    matches!(
        registry::canonical_widget_id(widget_id),
        "dev_github_notifications"
            | "dev_github_activity"
            | "dev_github_overview"
            | "dev_linear"
            | "dev_supabase"
            | "dev_resend"
            | "dev_leetcode"
            | "dev_plausible"
            | "dev_datafast"
            | "dev_dub"
            | "gitstatus"
            | "githubactivity"
    )
}
/// Pinned header and content viewport from the constrained Notch reference.
pub const NOTCH_STATS_HEADER_DIPS: f32 = 44.0;
pub const NOTCH_STATS_EXPANDED_HEIGHT_DIPS: f32 = 226.0;
/// Compact top control bar height (pin + collapse chevron) while a unified card is expanded.
pub const MEDIA_EXPANDED_HEADER_DIPS: f32 = 34.0;
/// Bottom inset for the expanded detail card when page dots sit at the capsule bottom.
pub const DETAILS_BOTTOM_WITH_DOTS_DIPS: f32 = 20.0;
/// Horizontal space between two packed Strip widgets (the hairline sits in its middle).
pub const STRIP_GAP_DIPS: f32 = 13.0;
/// Absolute Strip pill cap and its share of the monitor width.
pub const STRIP_MAX_WIDTH_DIPS: f32 = 760.0;
pub const STRIP_MONITOR_FRACTION: f32 = 0.72;
/// `Floating` style: gap between the monitor top and the capsule, plus the transparent
/// margin that gives the glass drop shadow room instead of a DWM-clipped box.
pub const FLOATING_GAP_DIPS: f32 = 8.0;
pub const FLOATING_MARGIN_DIPS: f32 = 12.0;
pub const FLOATING_EXPANDED_RADIUS_DIPS: f32 = 24.0;
/// Symmetric header geometry.
pub const HEADER_PAD_X_DIPS: f32 = 10.0;
pub const EXPAND_BUTTON_DIPS: f32 = 24.0;
pub const CONTROL_GAP_DIPS: f32 = 4.0;
pub const DOT_DIPS: f32 = 6.0;
pub const ACTIVE_DOT_W_DIPS: f32 = 14.0;
pub const DOT_GAP_DIPS: f32 = 5.0;
pub const MAX_VISIBLE_DOTS: usize = 9;
pub const SLIDE_DURATION_SECS: f32 = 0.190;
/// Gap between the island's bottom edge and a flyout opened below it
/// (`FlyoutEdge::Top` opens downward directly from the anchor).
pub const FLYOUT_GAP_DIPS: f32 = 8.0;
/// `EnumWindows`-based fullscreen detection runs at most once per this interval.
pub const FULLSCREEN_SCAN_INTERVAL: Duration = Duration::from_millis(1000);
/// Trackpads emit bursts of horizontal wheel notches; one page per burst.
pub const WHEEL_PAGE_DEBOUNCE: Duration = Duration::from_millis(220);
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
pub const MK_SHIFT: usize = 0x0004;
/// `WH_MOUSE_LL` wheel route for island windows (posted by `dock::mouse_wheel_hook`
/// with the same payload as the dock's own route), so wheel input reaches the
/// `WS_EX_NOACTIVATE` island even when "scroll inactive windows" is off.
pub const WM_APP_ISLAND_WHEEL_ROUTE: u32 =
    windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 0x20;

pub const TIMER_VISIBILITY: usize = 1;
/// `TIMER_VISIBILITY` cadence while the island is on screen and resting: the
/// foreground / fullscreen / services fallbacks have to be noticed promptly,
/// because the HUD, notification toasts and privacy dots are only observed from
/// this tick. A slower idle tier delayed those detections by up to a second.
pub const VISIBILITY_INTERVAL_MS: u32 = 400;
/// `TIMER_VISIBILITY` cadence while the island has to notice the pointer (auto-hide,
/// follow-mouse, resting hidden, hover, drag), is animating or shows an overlay.
pub const VISIBILITY_FAST_INTERVAL_MS: u32 = 120;

/// Chooses the `TIMER_VISIBILITY` cadence from what the tick must still notice.
///
/// - `pointer_tracking`: auto-hide, follow-mouse or a resting hidden island, so the
///   pointer can enter or leave without a message to the island (edge reveal).
/// - `engaged`: pointer on the island, press/drag in flight, detail card expanded,
///   overlay showing, or a flyout/modal owning the thread.
/// - `animating`: the hide slide or a capsule animation is still running.
#[must_use]
pub fn visibility_tick_interval_ms(pointer_tracking: bool, engaged: bool, animating: bool) -> u32 {
    if pointer_tracking || engaged || animating {
        VISIBILITY_FAST_INTERVAL_MS
    } else {
        VISIBILITY_INTERVAL_MS
    }
}
/// 1 s tick, armed only while the visible page is time-sensitive (seconds clock,
/// running stopwatch/countdown/focus) or the detail card is expanded. Everything
/// else follows the dock's own 2 s widget tick through `DynamicIslandManager::tick`.
pub const TIMER_WIDGETS: usize = 2;
pub const TIMER_ANIM: usize = 3;
pub const TIMER_HIDE_ANIM: usize = 4;
/// One-shot: expires the active HUD / notification overlay.
pub const TIMER_OVERLAY: usize = 5;
/// One-shot: hover-to-expand delay (`DynamicIslandHoverDelayMs`).
pub const TIMER_HOVER_EXPAND: usize = 6;
/// One-shot: auto-collapse after the pointer left (`DynamicIslandAutoCloseSecs`).
pub const TIMER_AUTO_CLOSE: usize = 7;
/// 10 Hz waveform, armed only while a visible waveform slot has a playing session.
pub const TIMER_WAVEFORM: usize = 8;
/// Advances both the entrance fade and the expand/collapse morph.
pub const TIMER_TRANSITION: usize = 10;
/// ~15 Hz atmospheric particle/sky layer for Weather & Clock when visible and animated.
pub const TIMER_ATMOSPHERE: usize = 11;
/// Height multiplier for the functional Maximized host state relative to Expanded.
pub const MAXIMIZED_HEIGHT_FACTOR: f32 = 1.45;
/// Minimum DIP height of the functional Maximized host state when monitor space allows.
pub const MAXIMIZED_HEIGHT_MIN_DIPS: f32 = 340.0;
/// Bottom/top safety inset reserved when clamping Maximized height to a monitor.
pub const MAXIMIZED_MARGIN_DIPS: f32 = 24.0;

/// Returns the spring tuning for `Expanded <-> Maximized` transitions using the
/// shared core `opentaskbar_ui::motion` engine.
#[must_use]
pub const fn maximize_spring_params() -> opentaskbar_ui::motion::ScalarSpringParams {
    opentaskbar_ui::motion::MotionPreset::Fluid.spring(0.0, 1.05, 0.002, 0.01)
}

/// Computes the functional Maximized host height in DIPs, safely clamped to the
/// monitor's logical height minus `MAXIMIZED_MARGIN_DIPS` across mixed DPIs.
#[must_use]
pub fn maximized_height_dips(base_expanded_h: f32, monitor_h_px: i32, dpi: f32) -> f32 {
    let base = if base_expanded_h.is_finite() {
        base_expanded_h.max(COMPACT_HEIGHT_DIPS)
    } else {
        island_geo::EXPANDED_HEIGHT_DIPS
    };
    let scale = if dpi.is_finite() && dpi > 0.0 {
        dpi
    } else {
        1.0
    };
    let desired = (base * MAXIMIZED_HEIGHT_FACTOR).max(MAXIMIZED_HEIGHT_MIN_DIPS);
    if monitor_h_px <= 0 {
        return desired;
    }
    let available = ((monitor_h_px as f32) / scale - MAXIMIZED_MARGIN_DIPS * 2.0).max(base);
    desired.min(available)
}
/// Timers paused on modal flyout entry / session suspend and killed on destroy.
/// `TIMER_VISIBILITY` is managed separately because it stays armed while a modal
/// flyout runs only to be killed explicitly on `suspend` and `destroy`.
pub(crate) const PAUSABLE_TIMERS: [usize; 9] = [
    TIMER_WIDGETS,
    TIMER_ANIM,
    TIMER_HIDE_ANIM,
    TIMER_TRANSITION,
    TIMER_WAVEFORM,
    TIMER_ATMOSPHERE,
    TIMER_HOVER_EXPAND,
    TIMER_AUTO_CLOSE,
    TIMER_OVERLAY,
];

/// 10 Hz waveform; the bars are smoothed toward their target, so a slower
/// cadence changes smoothness, not the motion itself.
pub const WAVEFORM_INTERVAL_MS: u32 = 100;
/// ~15 Hz atmospheric particle/sky layer; it is a slow ambient drift, so half
/// the frames are visually indistinguishable while halving the wakes.
pub const ATMOSPHERE_INTERVAL_MS: u32 = 66;
/// Minimal (slim resting) capsule geometry.
pub const MINIMAL_HEIGHT_DIPS: f32 = 30.0;
pub const MINIMAL_MIN_WIDTH_DIPS: f32 = 120.0;
pub const MINIMAL_MAX_WIDTH_DIPS: f32 = 340.0;
/// Overlay capsule sizes `(width, height)` in DIPs.
pub const HUD_OVERLAY_SIZE: (f32, f32) = (320.0, 50.0);
pub const NOTIFICATION_OVERLAY_SIZE: (f32, f32) = (380.0, 66.0);
/// `Closed` idle mode: a pointer this close to the monitor top reveals the island.
pub const EDGE_REVEAL_DIPS: f32 = 6.0;
/// The owner island polls HUD / notifications / privacy at most this often.
pub const SERVICES_POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Privacy indicator dots are currently not drawn on the capsule, so the consent-store
/// scan behind them stays off as well.
pub(crate) const PRIVACY_DOTS_ON_CAPSULE: bool = false;
/// How long a Clipboard History row reads as copied after a click.
pub const COPIED_FLASH: Duration = Duration::from_millis(1500);
/// Auto-hide close delay once the pointer leaves the island (matches dock `AUTOHIDE_DELAY_MS`).
pub const AUTO_HIDE_CLOSE_MS: u32 = 400;
/// Collapse delay for an unexpanded hover-reveal in Minimal/Closed idle mode.
pub const REVEAL_CLOSE_MS: u32 = 600;

/// Computes how long to wait after pointer exit before collapsing `expanded` / `revealed`.
pub fn compute_auto_close_delay_ms(
    pinned: bool,
    flyout_open: bool,
    auto_hide: bool,
    revealed: bool,
    expanded: bool,
    auto_close_secs: u32,
) -> Option<u32> {
    if pinned || flyout_open || (!revealed && !expanded) {
        return None;
    }
    if auto_hide {
        return Some(AUTO_HIDE_CLOSE_MS);
    }
    if !expanded {
        return Some(REVEAL_CLOSE_MS);
    }
    if auto_close_secs == 0 {
        revealed.then_some(REVEAL_CLOSE_MS)
    } else {
        Some(auto_close_secs.saturating_mul(1000))
    }
}
/// An expiring overlay under the pointer is checked again after this delay.
pub const OVERLAY_HOVER_RECHECK_MS: u32 = 800;
pub const MORPH_DURATION_SECS: f32 = 0.20;
pub const CLOSE_AFTER_MORPH_MS: u32 = (MORPH_DURATION_SECS * 1000.0) as u32 + 24;
/// Lower-priority overlays waiting behind the active one.
pub const MAX_QUEUED_OVERLAYS: usize = 4;
pub const WM_DROPFILES: u32 = 0x0233;
/// Manager key of the single follow-mouse island (never a device name).
pub const FOLLOW_MOUSE_KEY: &str = "*follow-mouse";

/// The island's default order is the registry's catalog order, not a second
/// hand-maintained list: adding a catalog widget makes it appear automatically.
pub const fn catalog_widget_count() -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < registry::BUILTINS.len() {
        if registry::BUILTINS[i].catalog {
            count += 1;
        }
        i += 1;
    }
    count
}

pub const fn build_default_widget_order() -> [&'static str; catalog_widget_count()] {
    let mut order = [""; catalog_widget_count()];
    let mut i = 0;
    let mut j = 0;
    while i < registry::BUILTINS.len() {
        if registry::BUILTINS[i].catalog {
            assert!(matches!(
                &registry::BUILTINS[i].id,
                std::borrow::Cow::Borrowed(_)
            ));
            if let std::borrow::Cow::Borrowed(id) = &registry::BUILTINS[i].id {
                order[j] = id;
            }
            j += 1;
        }
        i += 1;
    }
    order
}

pub const DEFAULT_WIDGET_ORDER_ARRAY: [&str; catalog_widget_count()] = build_default_widget_order();
pub const DEFAULT_WIDGET_ORDER: &[&str] = &DEFAULT_WIDGET_ORDER_ARRAY;

use opentaskbar_core::wide;

/// Island-local rectangle in DIPs: `(left, top, right, bottom)`.
pub type DipRect = (f32, f32, f32, f32);

pub fn rect_contains(rect: DipRect, x: f32, y: f32) -> bool {
    (rect.0..=rect.2).contains(&x) && (rect.1..=rect.3).contains(&y)
}

/// Returns `true` while any dock or Dynamic Island modal flyout is pumping a
/// nested Win32 message loop on this UI thread.
pub fn is_modal_flyout_active() -> bool {
    MODAL_FLYOUT_DEPTH.with(std::cell::Cell::get) > 0
}

/// RAII guard that tracks active modal flyouts on the UI thread so timers and
/// cross-window callbacks never alias `&mut WidgetRuntime` or `&mut DynamicIslandWindow`.
pub struct ModalFlyoutGuard {
    pub(crate) _private: (),
}

impl ModalFlyoutGuard {
    pub(crate) fn enter() -> Self {
        MODAL_FLYOUT_DEPTH.with(|depth| depth.set(depth.get().saturating_add(1)));
        Self { _private: () }
    }
}

impl Drop for ModalFlyoutGuard {
    fn drop(&mut self) {
        MODAL_FLYOUT_DEPTH.with(|depth| {
            let next = depth.get().saturating_sub(1);
            depth.set(next);
            // The outermost guard released: every modal flyout on this UI thread
            // just closed. Drop the flyout's transient cover bitmaps and give back
            // its D2D/DComp/GDI working-set pages (throttled, so nested or bursty
            // closes cannot trim-thrash).
            if next == 0 {
                crate::design::d2d::release_transient_covers();
                crate::dock::maybe_trim_working_set();
            }
        });
    }
}

/// RAII re-entrancy guard for `island_wnd_proc` (mirrors `DockWndProcGuard`).
pub struct IslandWndProcGuard {
    pub(crate) _private: (),
}

impl IslandWndProcGuard {
    pub(crate) fn try_enter() -> Option<Self> {
        IN_ISLAND_WNDPROC.with(|active| {
            if active.replace(true) {
                None
            } else {
                Some(Self { _private: () })
            }
        })
    }
}

impl Drop for IslandWndProcGuard {
    fn drop(&mut self) {
        IN_ISLAND_WNDPROC.with(|active| active.set(false));
    }
}

/// Re-bases a slide offset across a viewport width change so `prev_page` starts
/// at the same visual drag delta (`0.0` when resting) in the new viewport metric.
pub fn rebase_slide_offset(
    slide_offset_px: f32,
    prev_page: usize,
    prev_vp_px: f32,
    new_vp_px: f32,
) -> f32 {
    let drag_delta = slide_offset_px + (prev_page as f32) * prev_vp_px;
    -(prev_page as f32) * new_vp_px + drag_delta
}

/// Non-owning handle to the dock's single `WidgetRuntime`.
///
/// The dock keeps its runtime in a `Box` (stable heap address) for as long as its
/// `DynamicIslandManager` lives and drops the manager first; dock and islands run on the
/// same UI thread. Re-entrant modal flyout loops are guarded by `ModalFlyoutGuard` and
/// `IslandWndProcGuard` so no timer or callback aliases `&mut WidgetRuntime` while a
/// flyout holds it.
#[derive(Clone, Copy)]
pub struct SharedRuntime(pub std::ptr::NonNull<WidgetRuntime>);

impl SharedRuntime {
    /// # Safety
    /// `runtime` must stay at the same address and outlive every island that receives
    /// this handle, and must only be used from the thread that owns those windows.
    pub unsafe fn new(runtime: &mut WidgetRuntime) -> Self {
        Self(std::ptr::NonNull::from(runtime))
    }

    pub(crate) fn get(&mut self) -> &mut WidgetRuntime {
        // SAFETY: guaranteed by the `SharedRuntime::new` contract (single UI thread,
        // runtime outlives the islands).
        unsafe { self.0.as_mut() }
    }
}

/// Saved island position: offset of the capsule's top-left from its monitor's
/// top-left, in DIPs. DIPs keep the drop position stable when the monitor DPI
/// changes; the monitor itself is stored alongside this in settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IslandPositionOffset {
    pub dx_dips: f32,
    pub dy_dips: f32,
}

impl IslandPositionOffset {
    pub fn new(dx_dips: f32, dy_dips: f32) -> Self {
        Self { dx_dips, dy_dips }
    }

    pub fn is_finite(self) -> bool {
        self.dx_dips.is_finite() && self.dy_dips.is_finite()
    }
}

/// Single source of truth for the island's window origin. `win_w`/`win_h` are
/// physical pixels; the saved offset (when present) is relative to the monitor
/// in DIPs. Without a saved position the island stays top-centered, as before.
/// Negative virtual-desktop monitor origins are handled by clamping against
/// the monitor's signed edges rather than against zero.
pub fn island_window_origin(
    monitor: &MonitorInfo,
    win_w: i32,
    win_h: i32,
    saved_offset: Option<IslandPositionOffset>,
) -> (i32, i32) {
    let dpi = monitor.dpi_scale.max(0.5);
    let (x, y) = match saved_offset.filter(|o| o.is_finite()) {
        Some(offset) => (
            monitor.left + (offset.dx_dips * dpi).round() as i32,
            monitor.top + (offset.dy_dips * dpi).round() as i32,
        ),
        None => (monitor.left + (monitor.width() - win_w) / 2, monitor.top),
    };
    // Keep the whole window inside the monitor (its work area is a subset of
    // this rect). `max` guards tiny monitors where the window is larger than
    // the display: the origin still lands on the monitor's top-left.
    (
        x.clamp(monitor.left, (monitor.right - win_w).max(monitor.left)),
        y.clamp(monitor.top, (monitor.bottom - win_h).max(monitor.top)),
    )
}

/// Resolve the settings editor's normalized horizontal position, falling back
/// to the legacy freely dragged DIP offset when no ratio is saved.
pub(crate) fn island_settings_origin(
    monitor: &MonitorInfo,
    win_w: i32,
    win_h: i32,
    settings: &DockSettings,
    key: &str,
) -> (i32, i32) {
    let saved = settings
        .dynamic_island_custom_position(key)
        .map(|(_, dx, dy)| IslandPositionOffset::new(dx, dy));
    let (x, y) = island_window_origin(monitor, win_w, win_h, saved);
    let x = settings
        .dynamic_island_horizontal_ratio(key)
        .map_or(x, |ratio| {
            monitor.left + ((monitor.width() - win_w).max(0) as f32 * ratio).round() as i32
        });
    (x, y)
}

/// Screen anchor for an island flyout. Flyouts open with `FlyoutEdge::Top`
/// (downward from the anchor), so the anchor sits a small gap below the
/// island's *visible* bottom edge, horizontally centered on the island.
/// The rect comes from `visible_island_rect()`, so a dragged island keeps its
/// flyout attached instead of falling back to the monitor's top-center.
pub fn island_flyout_anchor(
    island_left: i32,
    island_width: i32,
    island_bottom_y: i32,
    dpi: f32,
) -> (i32, i32) {
    let x = island_left + island_width / 2;
    let y = island_bottom_y + (FLYOUT_GAP_DIPS * dpi.max(0.5)).round() as i32;
    (x, y)
}

/// Returns whether `widget_id` is enabled and placed on at least one connected display.
pub fn is_widget_placed_on_connected_display(
    settings: &DockSettings,
    widget_id: &str,
    monitors: &[MonitorInfo],
) -> bool {
    // A disabled island must not suppress widgets in the dock.
    if !settings.dynamic_island_enable {
        return false;
    }
    // Focus Mode keeps only Clock/Focus in the island, and only when the user opted in;
    // anything else returns to the dock instead of vanishing with the island.
    if settings.focus_mode
        && (!is_focus_mode_widget(widget_id) || !settings.dynamic_island_show_focus_widgets())
    {
        return false;
    }
    if !settings.is_widget_enabled(widget_id) {
        return false;
    }
    let follow_mouse = settings.dynamic_island_follow_mouse();
    let names: Vec<&str> = monitors
        .iter()
        .filter(|m| {
            follow_mouse || settings.dynamic_island_display_override(m.settings_id()) != Some(false)
        })
        .map(MonitorInfo::settings_id)
        .collect();
    policy::is_assigned_to_any_display(&settings.dynamic_island_placements, widget_id, &names)
}

/// Returns whether the saved placement allows the widget to remain visible on
/// the dock of `dock_device`. A `dock:<device>` or independent Dock target
/// limits it to that display's taskbar; an island-only target falls back to
/// the dock only while no selected island is connected.
pub fn is_widget_visible_on_dock(
    settings: &DockSettings,
    widget_id: &str,
    monitors: &[MonitorInfo],
    dock_device: &str,
) -> bool {
    let dock_device = monitors
        .iter()
        .find(|monitor| super::super::monitors::monitor_matches_target(monitor, dock_device))
        .map_or(dock_device, MonitorInfo::settings_id);
    match policy::dock_placement_target(&settings.dynamic_island_placements, widget_id) {
        policy::WidgetPlacementTarget::Disabled => {
            settings
                .dynamic_island_placements
                .iter()
                .find(|(id, _)| policy::same_widget_id(id, widget_id))
                .is_some_and(|(_, target)| policy::placement_includes_island(target))
                && !is_widget_placed_on_connected_display(settings, widget_id, monitors)
        }
        policy::WidgetPlacementTarget::All => true,
        target @ (policy::WidgetPlacementTarget::Display(_)
        | policy::WidgetPlacementTarget::Displays(_)
        | policy::WidgetPlacementTarget::AllExcept(_)) => {
            let target_is_connected = match &target {
                policy::WidgetPlacementTarget::Display(target) => monitors
                    .iter()
                    .any(|monitor| monitor.settings_id().eq_ignore_ascii_case(target)),
                policy::WidgetPlacementTarget::Displays(targets) => {
                    monitors.iter().any(|monitor| {
                        targets
                            .iter()
                            .any(|target| monitor.settings_id().eq_ignore_ascii_case(target))
                    })
                }
                policy::WidgetPlacementTarget::AllExcept(_) => !monitors.is_empty(),
                policy::WidgetPlacementTarget::Disabled | policy::WidgetPlacementTarget::All => {
                    false
                }
            };
            if target_is_connected {
                policy::dock_display_allows_widget(
                    &settings.dynamic_island_placements,
                    widget_id,
                    dock_device,
                )
            } else {
                // Follow the user's main dock display, matching the island
                // owner selection, rather than the Windows-primary flag.
                let fallback_device =
                    crate::dock::monitors::main_dock_monitor_index(monitors, settings)
                        .and_then(|index| monitors.get(index))
                        .or_else(|| monitors.first())
                        .map(MonitorInfo::settings_id);
                fallback_device.is_none_or(|device| device.eq_ignore_ascii_case(dock_device))
            }
        }
    }
}

/// Whether the saved placement explicitly asks this dock to host the widget.
/// This is separate from the general secondary-widget toggle: selecting a
/// concrete taskbar in Settings is an explicit opt-in for that dock.
pub fn is_widget_explicitly_placed_on_dock(
    settings: &DockSettings,
    widget_id: &str,
    monitors: &[MonitorInfo],
    dock_device: &str,
) -> bool {
    settings
        .dynamic_island_placements
        .iter()
        .any(|(id, target)| {
            policy::same_widget_id(id, widget_id)
                && policy::placement_includes_dock(target)
                && is_widget_visible_on_dock(settings, widget_id, monitors, dock_device)
        })
}

/// Which transient overlay the island shows. HUDs preempt mirrored notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandOverlayKind {
    Hud,
    Notification,
}

impl IslandOverlayKind {
    pub fn priority(self) -> u8 {
        match self {
            Self::Hud => 2,
            Self::Notification => 1,
        }
    }
}

/// `true` when an incoming overlay replaces the active one right away (equal or higher
/// priority); otherwise it waits in the overlay queue.
pub fn overlay_preempts(active: Option<IslandOverlayKind>, incoming: IslandOverlayKind) -> bool {
    active.is_none_or(|kind| incoming.priority() >= kind.priority())
}

/// One transient island overlay.
#[derive(Clone, Debug, PartialEq)]
pub enum IslandOverlay {
    Hud(HudEvent),
    Notification(IslandNotification),
}

impl IslandOverlay {
    pub fn kind(&self) -> IslandOverlayKind {
        match self {
            Self::Hud(_) => IslandOverlayKind::Hud,
            Self::Notification(_) => IslandOverlayKind::Notification,
        }
    }

    /// On-screen time.
    pub fn duration_ms(&self, settings: &DockSettings) -> Option<u32> {
        match self {
            Self::Hud(event) => Some(event.duration_ms.max(500)),
            Self::Notification(_) => Some(settings.island_notifications_duration_ms()),
        }
    }

    pub(crate) fn has_progress(&self) -> bool {
        matches!(self, Self::Hud(event) if event.progress.is_some())
    }

    /// A prayer reminder is worth showing for the minute that starts at its time.
    pub(crate) fn is_current_prayer_reminder(&self, now_unix: u64) -> bool {
        matches!(self, Self::Notification(n) if n.prayer_reminder
            && (n.timestamp_unix..n.timestamp_unix + 60).contains(&now_unix))
    }
}

/// Overlay geometry shared by the renderer and the hit tester (capsule-local DIPs).
#[derive(Clone, Debug, PartialEq)]
pub struct IslandOverlayLayout {
    pub width: f32,
    pub height: f32,
    pub icon: DipRect,
    /// Small secondary line (app name) or the HUD value / badge.
    pub subtitle: DipRect,
    pub title: DipRect,
    pub body: DipRect,
    /// HUD level bar.
    pub progress: Option<DipRect>,
    pub buttons: Vec<(IslandOverlayButton, DipRect)>,
}

/// Overlay capsule layout, narrowed to `max_width` on small monitors.
pub fn island_overlay_layout(
    kind: IslandOverlayKind,
    has_progress: bool,
    max_width: f32,
) -> IslandOverlayLayout {
    let fit = |preferred: f32| {
        if max_width.is_finite() && max_width > 200.0 {
            preferred.min(max_width)
        } else {
            preferred
        }
    };
    match kind {
        IslandOverlayKind::Hud => {
            let (width, height) = (fit(HUD_OVERLAY_SIZE.0), HUD_OVERLAY_SIZE.1);
            let text_l = 56.0;
            let text_r = (width - 18.0).max(text_l + 40.0);
            let (title, subtitle, progress) = if has_progress {
                let value_l = (text_r - 52.0).max(text_l + 20.0);
                (
                    (text_l, 6.0, value_l, 26.0),
                    (value_l, 6.0, text_r, 26.0),
                    Some((text_l, 31.0, text_r, 37.0)),
                )
            } else {
                (
                    (text_l, 6.0, text_r, 25.0),
                    (text_l, 26.0, text_r, 43.0),
                    None,
                )
            };
            let layout = IslandOverlayLayout {
                width,
                height,
                icon: (14.0, 9.0, 46.0, 41.0),
                subtitle,
                title,
                body: subtitle,
                progress,
                buttons: Vec::new(),
            };
            mirror_overlay_layout(layout)
        }
        IslandOverlayKind::Notification => {
            let (width, height) = (
                fit(NOTIFICATION_OVERLAY_SIZE.0),
                NOTIFICATION_OVERLAY_SIZE.1,
            );
            let text_l = 60.0;
            let text_r = (width - 44.0).max(text_l + 40.0);
            let dismiss = (width - 38.0, 10.0, width - 14.0, 34.0);
            let layout = IslandOverlayLayout {
                width,
                height,
                icon: (14.0, 15.0, 50.0, 51.0),
                subtitle: (text_l, 7.0, text_r, 21.0),
                title: (text_l, 21.0, text_r, 40.0),
                body: (text_l, 40.0, (width - 18.0).max(text_l + 40.0), 58.0),
                progress: None,
                buttons: vec![(IslandOverlayButton::Dismiss, dismiss)],
            };
            mirror_overlay_layout(layout)
        }
    }
}

/// Reflects an overlay layout horizontally in RTL so paint and hit-testing
/// share one mirrored geometry snapshot.
fn mirror_overlay_layout(mut layout: IslandOverlayLayout) -> IslandOverlayLayout {
    let dir = opentaskbar_ui::direction::direction();
    if dir.is_ltr() {
        return layout;
    }
    let w = layout.width;
    let flip = |r: (f32, f32, f32, f32)| -> (f32, f32, f32, f32) {
        let (l, right) = opentaskbar_ui::direction::mirror_span(dir, 0.0, w, r.0, r.2);
        (l, r.1, right, r.3)
    };
    layout.icon = flip(layout.icon);
    layout.subtitle = flip(layout.subtitle);
    layout.title = flip(layout.title);
    layout.body = flip(layout.body);
    layout.progress = layout.progress.map(flip);
    for (_, rect) in &mut layout.buttons {
        *rect = flip(*rect);
    }
    layout
}

/// N6: the album-art square at the leading edge of a Media chip. A click
/// there cycles the SMTC session. Uses the same art span as the chip painter,
/// with a small ergonomic margin.
pub fn media_album_art_hit(widget_id: &str, rel_x: f32, chip_h: f32) -> bool {
    if registry::canonical_widget_id(widget_id) != "media" {
        return false;
    }
    let art = crate::widgets::media_chip_art_span(chip_h, true);
    (art.0 - 4.0..=art.1 + 5.0).contains(&rel_x)
}

/// Cycles the active SMTC media session off the UI thread (`cycle_media_session` joins a
/// cross-process WinRT call).
pub fn cycle_media_session_async() {
    let spawned = std::thread::Builder::new()
        .name("opentaskbar-media-cycle".to_owned())
        .spawn(|| {
            let _ = widgets::media_ext::cycle_media_session();
        });
    if let Err(err) = spawned {
        opentaskbar_core::log::warn(format!("Media session cycle spawn failed: {err}"));
    }
}

/// Minimal capsule width for its line of text (`None` = bare slim line).
pub fn minimal_width_for(text: Option<&str>, side_reserve_dips: f32) -> f32 {
    let text_w = text.map_or(0.0, |t| t.chars().count().min(64) as f32 * 6.6);
    let side = if side_reserve_dips.is_finite() {
        side_reserve_dips.max(0.0)
    } else {
        0.0
    };
    (text_w + 2.0 * (side + 18.0)).clamp(MINIMAL_MIN_WIDTH_DIPS, MINIMAL_MAX_WIDTH_DIPS)
}

/// Page index after `delta` steps with wrap-around (`Ctrl+Left` / `Ctrl+Right`).
pub fn cycle_page_index(current: usize, count: usize, delta: isize) -> usize {
    if count == 0 {
        return 0;
    }
    let count = count as isize;
    (current as isize + delta).rem_euclid(count) as usize
}

/// `Ctrl+1..9`: virtual key `'1'..='9'` to a zero-based page index.
pub fn ctrl_digit_page(vk: u16) -> Option<usize> {
    (u16::from(b'1')..=u16::from(b'9'))
        .contains(&vk)
        .then(|| usize::from(vk - u16::from(b'1')))
}

pub fn truncate_line(text: &str, max_chars: usize) -> String {
    let text = text.trim();
    if opentaskbar_core::text::grapheme_count(text) <= max_chars {
        return text.to_owned();
    }
    let mut out =
        opentaskbar_core::text::truncate_graphemes(text, max_chars.saturating_sub(1)).to_owned();
    out.push('\u{2026}');
    out
}

/// Localized string with an English fallback while a catalog lacks the key.
pub fn cursor_pos() -> Option<POINT> {
    let mut pt = POINT { x: 0, y: 0 };
    // SAFETY: `pt` is a valid out pointer.
    (unsafe { GetCursorPos(&mut pt) } != 0).then_some(pt)
}

/// `HMONITOR` (as `usize`) under the cursor, `0` when unknown.
pub fn cursor_monitor_handle() -> usize {
    cursor_pos().map_or(0, |pt| {
        // SAFETY: plain value query.
        unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) as usize }
    })
}

/// Brings a notification window to the foreground (restores it if minimized).
pub fn focus_target_window(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    let target = hwnd as HWND;
    // SAFETY: value queries / show on a validated top-level window handle.
    unsafe {
        if IsWindow(target) == 0 {
            return;
        }
        if IsIconic(target) != 0 {
            ShowWindow(target, SW_RESTORE);
        }
    }
    crate::dock::restore_app_foreground(hwnd as usize, 0);
}

/// Media-specific sub-rects inside an expanded Dynamic Island detail card.
#[derive(Clone, Debug, PartialEq)]
pub struct IslandMediaLayout {
    pub artwork: DipRect,
    pub position_label: DipRect,
    pub progress_bar: DipRect,
    pub duration_label: DipRect,
}

/// Sub-rects of the bottom expandable day-notes drawer inside the Dynamic Island Clock card.
#[derive(Clone, Debug, PartialEq)]
pub struct IslandClockNotesLayout {
    pub divider_y: f32,
    pub heading_rect: DipRect,
    pub close_btn: DipRect,
    /// `(chip_rect, delete_btn_rect)` for each visible note chip (up to 3).
    pub note_chips: Vec<(DipRect, DipRect)>,
    pub empty_rect: DipRect,
    pub input_rect: DipRect,
    pub add_btn: DipRect,
}

/// Clock-specific sub-rects inside an expanded Dynamic Island detail card.
#[derive(Clone, Debug, PartialEq)]
pub struct IslandClockLayout {
    pub time_rect: DipRect,
    pub weekday_rect: DipRect,
    pub date_rect: DipRect,
    pub tz_rect: DipRect,
    pub progress_label: DipRect,
    pub progress_bar: DipRect,
    pub divider_x: f32,
    pub divider_top: f32,
    pub divider_bottom: f32,
    pub cal_header: DipRect,
    pub cal_weekdays: DipRect,
    pub cal_grid: DipRect,
    pub notes_drawer: Option<IslandClockNotesLayout>,
}

/// Weather-specific sub-rects inside an expanded Dynamic Island detail card.
#[derive(Clone, Debug, PartialEq)]
pub struct IslandWeatherLayout {
    pub direction: opentaskbar_ui::direction::Direction,
    pub hero_icon: DipRect,
    pub hero_temp: DipRect,
    pub city_rect: DipRect,
    pub cond_rect: DipRect,
    pub pills_rect: DipRect,
    pub divider_x: f32,
    pub divider_top: f32,
    pub divider_bottom: f32,
    pub forecast_title: DipRect,
    pub forecast_today_range: DipRect,
    pub forecast_sep_y: f32,
    pub forecast_rows: Vec<DipRect>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WeatherForecastColumns {
    pub day: DipRect,
    pub icon: DipRect,
    pub low: DipRect,
    pub high: DipRect,
    pub track: DipRect,
}

/// The numeric temperature scale runs left to right in either UI direction.
pub(crate) fn weather_forecast_columns(
    row: DipRect,
    direction: opentaskbar_ui::direction::Direction,
) -> WeatherForecastColumns {
    let width = (row.2 - row.0).max(0.0);
    let scale = (width / 146.0).min(1.0);
    let extra = (width - 146.0).max(0.0);
    // Give surplus row width to the day label first so labels like "Tomorrow"
    // or "Morgen" are not ellipsized into "Tom..." / "Mor..." while keeping
    // the thermal track readable.
    let day_w = (38.0 * scale + extra.min(26.0)).min(64.0);
    let day_r = row.0 + day_w;
    let icon_l = day_r + 2.0 * scale;
    let icon_r = icon_l + 20.0 * scale;
    let low_l = icon_r + 4.0 * scale;
    let low_r = low_l + 28.0 * scale;
    let high_l = (row.2 - 28.0 * scale).max(low_r + 24.0 * scale);
    let track_l = low_r + 7.0 * scale;
    let track_r = (high_l - 7.0 * scale).max(track_l + 12.0 * scale);
    let span = |l, r| {
        let (l, r) = opentaskbar_ui::direction::mirror_span(direction, row.0, row.2, l, r);
        (l, row.1, r, row.3)
    };
    // Keep low, track and high in numeric order even when the day and icon
    // move to the opposite side of the row.
    let (low, high) = if direction.is_rtl() {
        (span(high_l, row.2), span(low_l, low_r))
    } else {
        (span(low_l, low_r), span(high_l, row.2))
    };
    let track = span(track_l, track_r);
    let cy = (row.1 + row.3) * 0.5;
    WeatherForecastColumns {
        day: span(row.0, day_r),
        icon: span(icon_l, icon_r),
        low,
        high,
        track: (track.0, cy - 2.5, track.2, cy + 2.5),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct IslandNotchStatsMetricLayout {
    pub tile: DipRect,
    pub label: DipRect,
    pub value: DipRect,
    pub bar: Option<DipRect>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IslandNotchStatsProcessLayout {
    pub name: DipRect,
    pub bar: DipRect,
    pub value: DipRect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IslandNotchStatsLayout {
    pub viewport: DipRect,
    pub metrics: Vec<IslandNotchStatsMetricLayout>,
    pub processes_title: DipRect,
    pub process_memory_label: DipRect,
    pub processes: Vec<IslandNotchStatsProcessLayout>,
    pub empty_message: DipRect,
    pub scroll_thumb: Option<DipRect>,
    pub max_scroll: f32,
    pub scroll_offset: f32,
}

/// Twitch / Kick / YouTube card sub-rects: 16:9 preview, avatar + channel row, title,
/// timeline and the eyebrow / link footer.
#[derive(Clone, Debug, PartialEq)]
pub struct IslandLiveLayout {
    pub thumbnail: DipRect,
    pub avatar: DipRect,
    pub channel: DipRect,
    pub meta: DipRect,
    pub title: DipRect,
    pub progress_bar: DipRect,
    pub elapsed_label: DipRect,
    pub total_label: DipRect,
    pub eyebrow: DipRect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IslandPack7Layout {
    pub header: DipRect,
    pub body: DipRect,
    pub footer: Option<DipRect>,
    pub extra: Vec<DipRect>,
}

/// Expanded detail card geometry shared by the renderer and the hit tester.
#[derive(Clone, Debug, PartialEq)]
pub struct IslandDetailLayout {
    pub panel: DipRect,
    pub title: DipRect,
    pub headline: DipRect,
    pub subtitle: DipRect,
    pub rows: Vec<DipRect>,
    pub buttons: Vec<DipRect>,
    pub media: Option<IslandMediaLayout>,
    pub clock: Option<IslandClockLayout>,
    pub weather: Option<IslandWeatherLayout>,
    pub quote_viewport: Option<(DipRect, f32)>,
    pub notch_stats: Option<IslandNotchStatsLayout>,
    pub live: Option<IslandLiveLayout>,
    pub(crate) system: Option<IslandSystemLayout>,
    pub pack7: Option<IslandPack7Layout>,
}

/// Cycles an optional keyboard-focused control index forward or backward across `0..count`.
pub fn island_key_cycle_index(
    current: Option<usize>,
    count: usize,
    backwards: bool,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    // The focused item may have disappeared when the card or overlay changed.
    let current = current.filter(|&index| index < count);
    Some(match (current, backwards) {
        (None, false) => 0,
        (None, true) => count - 1,
        (Some(i), false) => (i + 1) % count,
        (Some(i), true) => {
            if i == 0 {
                count - 1
            } else {
                i - 1
            }
        }
    })
}

/// A summary and up to four stat rows above the action bar. When space permits,
/// rows span the panel beneath the summary; compact panels use two columns.
pub fn island_detail_layout(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    rows: usize,
    buttons: usize,
) -> IslandDetailLayout {
    island_detail_layout_with_bottom_inset(
        width_dips,
        header_h,
        total_h,
        island_geo::DETAILS_PADDING_BOTTOM_DIPS,
        rows,
        buttons,
    )
}

/// Same as [`island_detail_layout`] with a configurable bottom inset (e.g. to
/// leave room for page dots along the bottom edge of the expanded capsule).
pub fn island_detail_layout_with_bottom_inset(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    bottom_inset: f32,
    rows: usize,
    buttons: usize,
) -> IslandDetailLayout {
    let width = if width_dips.is_finite() {
        width_dips.max(80.0)
    } else {
        island_geo::EXPANDED_PREFERRED_MIN_DIPS
    };
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    let top = header_h + island_geo::DETAILS_PADDING_TOP_DIPS;
    let bottom = (total_h - bottom_inset.max(0.0)).max(top + 40.0);
    let panel = (px, top, (width - px).max(px + 40.0), bottom);
    let inner_l = panel.0 + 14.0;
    let inner_r = (panel.2 - 14.0).max(inner_l + 20.0);
    let inner_t = panel.1 + 12.0;
    let inner_b = (panel.3 - 12.0).max(inner_t + 20.0);
    let inner_w = inner_r - inner_l;

    let rows = rows.min(4);
    let buttons = buttons.min(4);
    let btn_h = ACTION_H;
    let gap = 8.0;
    let mut button_rects = Vec::with_capacity(buttons);
    let content_b = if buttons > 0 {
        // Wrap buttons into 2 rows when a single row at 40 DIP min width would overflow inner_w.
        let single_row_min = buttons as f32 * 40.0 + gap * buttons.saturating_sub(1) as f32;
        if buttons > 2 && single_row_min > inner_w {
            let cols = buttons.div_ceil(2);
            let btn_rows = 2usize;
            let total_btn_h = btn_rows as f32 * btn_h + gap;
            let start_top = (inner_b - total_btn_h).max(inner_t + 10.0);
            let bw = ((inner_w - gap * cols.saturating_sub(1) as f32) / cols as f32).max(1.0);
            for i in 0..buttons {
                let r = i / cols;
                let c = i % cols;
                let x = inner_l + c as f32 * (bw + gap);
                let y = start_top + r as f32 * (btn_h + gap);
                button_rects.push((x, y, (x + bw).min(inner_r), (y + btn_h).min(inner_b)));
            }
            (start_top - 10.0).max(inner_t + 10.0)
        } else {
            let btn_top = (inner_b - btn_h).max(inner_t + 10.0);
            let bw = ((inner_w - gap * buttons.saturating_sub(1) as f32) / buttons as f32)
                .clamp(1.0, ACTION_MAX_SINGLE_W);
            let mut x = inner_l;
            for _ in 0..buttons {
                button_rects.push((
                    x,
                    btn_top,
                    (x + bw).min(inner_r),
                    (btn_top + btn_h).min(inner_b),
                ));
                x += bw + gap;
            }
            (btn_top - 10.0).max(inner_t + 10.0)
        }
    } else {
        inner_b
    };

    // Prefer full-width rows for translated labels and values when they fit above
    // the action bar. Keep the two-column layout for dense cards.
    let summary_height = 68.0;
    let row_spacing = 6.0;
    let single_column = width < 360.0
        || inner_w < 260.0
        || (rows > 0 && content_b - inner_t >= summary_height + row_spacing + rows as f32 * 20.0);
    let left_w = if rows > 0 && !single_column {
        (inner_w * 0.38).clamp(120.0, 220.0).min(inner_w)
    } else {
        inner_w
    };
    let title = (
        inner_l,
        inner_t,
        inner_l + left_w,
        (inner_t + 16.0).min(content_b),
    );
    let headline = (
        inner_l,
        (inner_t + 18.0).min(content_b),
        inner_l + left_w,
        (inner_t + 48.0).min(content_b),
    );
    let subtitle_t = (inner_t + 50.0).min(content_b);
    let subtitle = (
        inner_l,
        subtitle_t,
        inner_l + left_w,
        (inner_t + 68.0).min(content_b).max(subtitle_t),
    );
    let mut row_rects = Vec::with_capacity(rows);
    if rows > 0 {
        if single_column {
            let rows_top = (subtitle.3 + 6.0).min(content_b);
            let avail_h = (content_b - rows_top).max(rows as f32 * 10.0);
            let row_h = (avail_h / rows as f32).clamp(10.0, 26.0);
            for i in 0..rows {
                let t = rows_top + i as f32 * row_h;
                let b = (t + row_h - 2.0).min(content_b).max(t);
                row_rects.push((inner_l, t, inner_r, b));
            }
        } else {
            let col_l = (inner_l + left_w + 18.0).min(inner_r - 10.0);
            let row_h = ((content_b - inner_t) / rows as f32).clamp(18.0, 30.0);
            for i in 0..rows {
                let t = inner_t + i as f32 * row_h;
                row_rects.push((col_l, t, inner_r, (t + row_h - 2.0).min(content_b).max(t)));
            }
        }
    }
    IslandDetailLayout {
        panel,
        title,
        headline,
        subtitle,
        rows: row_rects,
        buttons: button_rects,
        media: None,
        clock: None,
        weather: None,
        quote_viewport: None,
        notch_stats: None,
        live: None,
        system: None,
        pack7: None,
    }
}

/// A fixed header and action bar frame the scrolling quote rows.
pub fn island_quote_layout(
    width: f32,
    height: f32,
    bottom_inset: f32,
    count: usize,
    buttons: usize,
    offset: f32,
) -> IslandDetailLayout {
    let mut layout = island_detail_layout_with_bottom_inset(
        width,
        MEDIA_EXPANDED_HEADER_DIPS,
        height,
        bottom_inset,
        0,
        buttons,
    );
    let (left, top, right, bottom) = layout.panel;
    let x = left + 16.0;
    let end = right - 16.0;
    let mid = (x + end) * 0.5;
    let dir = opentaskbar_ui::direction::direction();
    let (tl, tr) = opentaskbar_ui::direction::mirror_span(dir, x, end, x, mid);
    let (sl, sr) = opentaskbar_ui::direction::mirror_span(dir, x, end, mid, end);
    layout.title = (tl, top + 8.0, tr, top + 32.0);
    layout.subtitle = (sl, top + 8.0, sr, top + 32.0);
    let top = top + 40.0;
    let bottom = layout
        .buttons
        .first()
        .map_or(bottom - 8.0, |button| button.1 - 8.0)
        .max(top);
    let row_height = 48.0;
    let max_scroll = (count as f32 * row_height - (bottom - top)).max(0.0);
    let offset = island_detail_scroll_offset(offset, max_scroll, 0.0);
    layout.rows = (0..count)
        .map(|index| {
            let y = top + index as f32 * row_height - offset;
            (x, y, end, y + row_height)
        })
        .collect();
    layout.quote_viewport = Some(((x, top, end, bottom), max_scroll));
    layout
}

/// Where the converted amount is drawn: right of the last button on the amount row,
/// `None` when the row has no space left.
pub(crate) fn converter_result_rect(layout: &IslandDetailLayout) -> Option<DipRect> {
    let ((start, _, end, _), _) = layout.quote_viewport?;
    let unit = layout.buttons.get(1)?;
    if opentaskbar_ui::direction::direction().is_rtl() {
        let right = unit.0 - 8.0;
        (right - start >= 24.0).then_some((start, unit.1, right, unit.3))
    } else {
        let left = unit.2 + 8.0;
        (end - left >= 24.0).then_some((left, unit.1, end, unit.3))
    }
}

/// Expanded productivity card: a header (title + meta) above the widget body.
/// `rows` hold the painted blocks and `buttons` the hit targets in
/// [`ProductivityDetail::targets`] order; `headline` is the empty-state area.
pub fn island_productivity_layout(
    width_dips: f32,
    total_h: f32,
    bottom_inset: f32,
    detail: &ProductivityDetail,
) -> IslandDetailLayout {
    let width = if width_dips.is_finite() {
        width_dips.max(160.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    let top = MEDIA_EXPANDED_HEADER_DIPS - 4.0;
    let bottom = (total_h - bottom_inset.max(0.0)).max(top + 80.0);
    let panel = (px, top, (width - px).max(px + 120.0), bottom);
    let (left, right) = (panel.0 + 6.0, panel.2 - 6.0);
    let inner_bottom = panel.3 - 4.0;
    let header = (top + 4.0, top + 28.0);
    let mid = (left + right) * 0.5;
    let body_top = header.1 + 12.0;
    let list_row = |index: usize, height: f32| {
        let y = body_top + index as f32 * height;
        (left - 2.0, y, right + 2.0, y + height)
    };
    let dir = opentaskbar_ui::direction::direction();
    let m = |l: f32, r: f32| opentaskbar_ui::direction::mirror_span(dir, left, right, l, r);
    let (rows, buttons) = match detail {
        ProductivityDetail::WorldClock { cities, .. } => {
            let count = cities.len().max(1);
            let gap = 16.0;
            let column = (right - left - gap * (count - 1) as f32) / count as f32;
            let columns = (0..cities.len())
                .map(|index| {
                    let x = left + index as f32 * (column + gap);
                    let (ml, mr) = m(x, x + column);
                    (ml, body_top, mr, inner_bottom)
                })
                .collect();
            (columns, Vec::new())
        }
        ProductivityDetail::Notes { notes, .. } => {
            let compose = (left - 2.0, inner_bottom - 40.0, right + 2.0, inner_bottom);
            let fits = ((compose.1 - 12.0 - body_top) / 44.0).floor().max(0.0) as usize;
            let rows: Vec<_> = (0..notes.len().min(fits))
                .map(|i| list_row(i, 44.0))
                .collect();
            let mut buttons = rows.clone();
            buttons.push(compose);
            (rows, buttons)
        }
        ProductivityDetail::Clipboard { clips, .. } => {
            let fits = ((inner_bottom - body_top) / 44.0).floor().max(0.0) as usize;
            let rows: Vec<_> = (0..clips.len().min(fits))
                .map(|i| list_row(i, 44.0))
                .collect();
            (rows.clone(), rows)
        }
        ProductivityDetail::Awake { presets, .. } => {
            // The status chip takes the header's meta slot.
            let (stl, str_) = m(mid, right);
            let status = (stl, header.0, str_, header.1);
            let mut stack = CardStack {
                l: left,
                r: right,
                y: header.1,
            };
            let row = stack.gap(4.0).row(40.0);
            let (tl, tr) = m(row.0, right - 52.0);
            let time = (tl, row.1, tr, row.3);
            let track = stack.gap(10.0).row(32.0);
            let option = stack.gap(20.0).row(28.0);
            let switch_y = (time.1 + time.3) * 0.5;
            let (swl, swr) = m(right - 40.0, right);
            let mut buttons = vec![(swl, switch_y - 12.0, swr, switch_y + 12.0)];
            let count = presets.len().max(1) as f32;
            let pill_w = (track.2 - track.0 - 4.0 - 2.0 * (count - 1.0)) / count;
            for index in 0..presets.len() {
                let x = track.0 + 2.0 + index as f32 * (pill_w + 2.0);
                let (pl, pr) =
                    opentaskbar_ui::direction::mirror_span(dir, track.0, track.2, x, x + pill_w);
                buttons.push((pl, track.1 + 2.0, pr, track.3 - 2.0));
            }
            buttons.push(option);
            (vec![time, status, track, option], buttons)
        }
    };
    let (title_l, title_r) = m(left, mid);
    let (sub_l, sub_r) = m(mid, right);
    IslandDetailLayout {
        panel,
        title: (title_l, header.0, title_r, header.1),
        headline: (left, body_top, right, body_top + 44.0),
        subtitle: (sub_l, header.0, sub_r, header.1),
        rows,
        buttons,
        media: None,
        clock: None,
        weather: None,
        quote_viewport: None,
        notch_stats: None,
        live: None,
        system: None,
        pack7: None,
    }
}

/// Computes layout for Pack 7 expanded Dynamic Island cards (Email, Todo, FileDrop,
/// KeyboardLayout, Screenshot) so rendering and hit-testing share one exact geometry snapshot.
pub fn island_pack7_detail_layout(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    bottom_inset: f32,
    detail: &crate::dock::dcomp::IslandPack7Detail,
) -> IslandDetailLayout {
    use crate::dock::dcomp::IslandPack7Detail;

    let width = if width_dips.is_finite() {
        width_dips.max(120.0)
    } else {
        island_geo::EXPANDED_PREFERRED_MIN_DIPS
    };
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    let top = header_h + island_geo::DETAILS_PADDING_TOP_DIPS;
    let bottom = (total_h - bottom_inset.max(0.0)).max(top + 60.0);
    let panel = (px, top, (width - px).max(px + 80.0), bottom);
    let inner_l = panel.0 + 14.0;
    let inner_r = (panel.2 - 14.0).max(inner_l + 40.0);
    let inner_t = panel.1 + 10.0;
    let inner_b = (panel.3 - 10.0).max(inner_t + 40.0);
    let inner_w = inner_r - inner_l;

    let hd_h = 22.0_f32;
    let header = (inner_l, inner_t, inner_r, (inner_t + hd_h).min(inner_b));
    let body_t = (header.3 + 8.0).min(inner_b);
    let body = (inner_l, body_t, inner_r, inner_b);
    let mut rows = Vec::new();
    let mut buttons = Vec::new();
    let mut footer = None;
    let mut extra = Vec::new();

    match detail {
        IslandPack7Detail::Email(email) => {
            let dir = opentaskbar_ui::direction::direction();
            let mi = |l: f32, r: f32| {
                opentaskbar_ui::direction::mirror_span(dir, inner_l, inner_r, l, r)
            };
            if email.signed_out {
                // Setup card: 38x38 icon box at inline-start + text + primary button aligned under text.
                let (il, ir) = mi(inner_l, inner_l + 38.0);
                let icon_rect = (il, body_t + 4.0, ir, body_t + 42.0);
                let text_l = (inner_l + 50.0).min(inner_r - 20.0);
                let btn_t = (body_t + 54.0).min(inner_b - 30.0).max(body_t + 26.0);
                // Too narrow for a button aligned under the text: span the whole card.
                const MIN_SETUP_BTN_W: f32 = 112.0;
                let beside_icon = inner_r - text_l;
                let (btn_l, btn_w) = if beside_icon < MIN_SETUP_BTN_W {
                    (inner_l, inner_w)
                } else {
                    let natural = email.setup_button.chars().count() as f32 * 7.2 + 28.0;
                    (text_l, natural.clamp(MIN_SETUP_BTN_W, beside_icon))
                };
                let (bl, br) = mi(btn_l, (btn_l + btn_w).min(inner_r));
                let btn = (bl, btn_t, br, (btn_t + 30.0).min(inner_b));
                extra.push(icon_rect);
                buttons.push(btn);
            } else {
                let foot_h = 26.0_f32;
                let foot_t = (inner_b - foot_h).max(body_t + 24.0);
                footer = Some((inner_l, foot_t, inner_r, inner_b));
                let list_b = (foot_t - 6.0).max(body_t);
                let count = email.rows.len().min(3);
                if count > 0 {
                    let rh = ((list_b - body_t) / count as f32).clamp(24.0, 38.0);
                    for i in 0..count {
                        let y0 = body_t + i as f32 * rh;
                        rows.push((inner_l, y0, inner_r, (y0 + rh - 2.0).min(list_b)));
                    }
                }
                let btn_h = 22.0_f32;
                let btn_y = foot_t + (foot_h - btn_h) * 0.5;
                let refresh_w = 68.0_f32;
                let inbox_w = 84.0_f32;
                let refresh_l = (inner_r - refresh_w).max(inner_l + 80.0);
                let inbox_l = (refresh_l - 6.0 - inbox_w).max(inner_l + 40.0);
                let (inl, inr) = mi(inbox_l, (inbox_l + inbox_w).min(refresh_l - 4.0));
                let (rfl, rfr) = mi(refresh_l, inner_r);
                buttons.push((inl, btn_y, inr, btn_y + btn_h));
                buttons.push((rfl, btn_y, rfr, btn_y + btn_h));
            }
        }
        IslandPack7Detail::Todo(todo) => {
            let compose_h = 34.0_f32;
            let compose_t = (inner_b - compose_h).max(body_t + 20.0);
            let compose_rect = (inner_l, compose_t, inner_r, inner_b);
            let list_b = (compose_t - 8.0).max(body_t);
            let count = todo.tasks.len().min(4);
            if count > 0 {
                let rh = ((list_b - body_t) / count as f32).clamp(22.0, 30.0);
                for i in 0..count {
                    let y0 = body_t + i as f32 * rh;
                    let r = (inner_l, y0, inner_r, (y0 + rh - 2.0).min(list_b));
                    rows.push(r);
                    buttons.push(r);
                }
            }
            footer = Some(compose_rect);
            buttons.push(compose_rect);
        }
        IslandPack7Detail::FileDrop(fd) => {
            // Header clear button at inline-end of header
            let clear_w = 62.0_f32;
            let (cl, cr) = opentaskbar_ui::direction::mirror_span(
                opentaskbar_ui::direction::direction(),
                inner_l,
                inner_r,
                (inner_r - clear_w).max(inner_l + 60.0),
                inner_r,
            );
            buttons.push((cl, header.1, cr, header.3));
            // Dashed drop zone at top of body
            let drop_h = 42.0_f32;
            let drop_rect = (
                inner_l,
                body_t,
                inner_r,
                (body_t + drop_h).min(inner_b - 24.0),
            );
            extra.push(drop_rect);
            buttons.push(drop_rect);
            // Horizontal side-by-side equal columns (up to 3 tiles)
            let tiles_t = (drop_rect.3 + 8.0).min(inner_b);
            let tile_count = fd.files.len().min(3);
            if tile_count > 0 && inner_b - tiles_t >= 28.0 {
                let cols = 3usize;
                let gap = 8.0_f32;
                let col_w = ((inner_w - gap * (cols - 1) as f32) / cols as f32).max(40.0);
                for i in 0..tile_count {
                    let x0 = inner_l + i as f32 * (col_w + gap);
                    let x1 = (x0 + col_w).min(inner_r);
                    let tile_rect = (x0, tiles_t, x1, inner_b);
                    let rm_rect = (
                        (x1 - 20.0).max(x0),
                        tiles_t + 3.0,
                        x1 - 3.0,
                        (tiles_t + 20.0).min(inner_b),
                    );
                    rows.push(tile_rect);
                    // Put remove-x before tile_main because `hit_action` returns the first matching rect.
                    buttons.push(rm_rect);
                    buttons.push(tile_rect);
                }
            }
        }
        IslandPack7Detail::Keyboard(kb) => {
            let count = kb.rows.len().min(4);
            if count > 0 {
                let gap = 3.0_f32;
                let avail_h = (inner_b - body_t).max(20.0);
                let rh = ((avail_h - gap * count.saturating_sub(1) as f32) / count as f32)
                    .clamp(24.0, 36.0);
                for i in 0..count {
                    let y0 = body_t + i as f32 * (rh + gap);
                    let r = (inner_l, y0, inner_r, (y0 + rh).min(inner_b));
                    rows.push(r);
                    buttons.push(r);
                }
            }
        }
        IslandPack7Detail::Screenshot(_) => {
            // 3 equal-width capture mode buttons at top + compact last-capture row at bottom.
            let last_h = 44.0_f32;
            let last_t = (inner_b - last_h).max(body_t + 40.0);
            let modes_b = (last_t - 10.0).max(body_t + 34.0);
            let gap = 8.0_f32;
            let mode_w = ((inner_w - gap * 2.0) / 3.0).max(40.0);
            for i in 0..3 {
                let x0 = inner_l + i as f32 * (mode_w + gap);
                let x1 = (x0 + mode_w).min(inner_r);
                buttons.push((x0, body_t, x1, modes_b));
            }
            footer = Some((inner_l, last_t, inner_r, inner_b));
            // Bottom row: 52x32 thumbnail + filename + Copy / Folder buttons
            let thumb = (
                inner_l,
                last_t + 6.0,
                inner_l + 52.0,
                (last_t + 38.0).min(inner_b),
            );
            extra.push(thumb);
            let btn_h = 26.0_f32;
            let btn_y = last_t + (last_h - btn_h) * 0.5;
            let folder_w = 66.0_f32;
            let copy_w = 68.0_f32;
            let folder_l = (inner_r - folder_w).max(thumb.2 + 40.0);
            let copy_l = (folder_l - 6.0 - copy_w).max(thumb.2 + 20.0);
            buttons.push((
                copy_l,
                btn_y,
                (copy_l + copy_w).min(folder_l - 4.0),
                btn_y + btn_h,
            ));
            buttons.push((folder_l, btn_y, inner_r, btn_y + btn_h));
        }
    }

    IslandDetailLayout {
        panel,
        title: header,
        headline: header,
        subtitle: header,
        rows,
        buttons,
        media: None,
        clock: None,
        weather: None,
        notch_stats: None,
        live: None,
        quote_viewport: None,
        system: None,
        pack7: Some(IslandPack7Layout {
            header,
            body,
            footer,
            extra,
        }),
    }
}

/// Height of the month label row above the contributions grid, its spacing included.
pub const DEV_HEATMAP_MONTHS_H: f32 = 14.0;
/// Row spacing of the contributions grid; also the smallest column spacing.
pub const DEV_HEATMAP_GAP: f32 = 2.0;

/// Week grid of the contributions card: `cols` newest weeks of square-ish cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DevHeatmapMetrics {
    pub cols: usize,
    pub cell_w: f32,
    pub cell_h: f32,
    pub col_gap: f32,
    pub months: bool,
}

/// Fits the grid to the card: the body height sets the cell size, as many weeks as fit are
/// shown and the column spacing (then the cell width) takes up the rest of `inner_w`.
pub fn dev_heatmap_metrics(inner_w: f32, body_h: f32, weeks: usize) -> DevHeatmapMetrics {
    const ROWS: f32 = 7.0;
    const CELL_MIN: f32 = 5.0;
    const CELL_MAX: f32 = 11.0;
    const GAP_MAX: f32 = 4.0;
    const LEGEND_H: f32 = 20.0; // legend row and the space above it
    let months = inner_w >= 220.0 && body_h >= 96.0;
    let grid_h = body_h - LEGEND_H - if months { DEV_HEATMAP_MONTHS_H } else { 0.0 };
    let cell_h = ((grid_h - DEV_HEATMAP_GAP * (ROWS - 1.0)) / ROWS)
        .floor()
        .clamp(CELL_MIN, CELL_MAX);
    let fit = ((inner_w + DEV_HEATMAP_GAP) / (cell_h + DEV_HEATMAP_GAP)).floor() as usize;
    let cols = weeks.min(fit).max(1);
    let gaps = cols.saturating_sub(1).max(1) as f32;
    let col_gap = ((inner_w - cols as f32 * cell_h) / gaps).clamp(DEV_HEATMAP_GAP, GAP_MAX);
    let cell_w = ((inner_w - (cols - 1) as f32 * col_gap) / cols as f32).min(CELL_MAX);
    DevHeatmapMetrics {
        cols,
        cell_w,
        cell_h,
        col_gap,
        months,
    }
}

/// `(column, month)` labels of a grid whose first cell is day `first_day`: a column is labelled
/// when its month differs from the one before; the first only when its month starts there.
pub fn dev_heatmap_month_labels(first_day: i64, cols: usize) -> Vec<(usize, u32)> {
    let date = |col: usize| opentaskbar_core::civil_from_days(first_day + 7 * col as i64);
    (0..cols)
        .filter(|&col| {
            let (_, month, day) = date(col);
            if col == 0 {
                day <= 7
            } else {
                month != date(col - 1).1
            }
        })
        .map(|col| (col, date(col).1 as u32))
        .collect()
}

pub const GITHUB_COLUMNS_ROW_HEIGHT_DIPS: f32 = 22.0;
const GITHUB_COLUMNS_MAX_ROW_HEIGHT_DIPS: f32 = 36.0;
pub const GITHUB_COLUMNS_BUTTON_HEIGHT_DIPS: f32 = 30.0;
pub const GITHUB_COLUMNS_GAP_DIPS: f32 = 8.0;

#[derive(Clone, Debug, PartialEq)]
pub struct IslandGitHubColumnRects {
    pub box_rect: DipRect,
    pub header_rect: DipRect,
    pub empty_rect: DipRect,
    pub item_rects: Vec<DipRect>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IslandGitHubColumnsGeometry {
    pub columns: Vec<IslandGitHubColumnRects>,
}

/// Dynamic expanded height (`~228–276 DIP`) for the 3-column interactive GitHub card.
#[must_use]
pub fn island_github_columns_height(
    columns: &[crate::widgets::IslandGitHubColumn],
    bottom_inset: f32,
) -> f32 {
    let max_items = columns
        .iter()
        .map(|col| {
            col.items
                .len()
                .min(crate::widgets::telemetry::GITHUB_MAX_ITEMS_PER_COLUMN)
        })
        .max()
        .unwrap_or(0);
    let visible_rows = max_items.clamp(2, crate::widgets::telemetry::GITHUB_MAX_ITEMS_PER_COLUMN);
    let box_h = 34.0 + visible_rows as f32 * GITHUB_COLUMNS_ROW_HEIGHT_DIPS;
    let panel_h = 38.0 + box_h + 10.0 + GITHUB_COLUMNS_BUTTON_HEIGHT_DIPS + 10.0;
    let top = (MEDIA_EXPANDED_HEADER_DIPS - 4.0).max(24.0);
    (top + panel_h + bottom_inset.max(0.0)).max(228.0)
}

/// Shared 3-column box and clickable item-row geometry used by both layout hit-testing
/// and D2D surface painting.
#[must_use]
pub fn island_github_columns_geometry(
    panel: DipRect,
    footer_top: f32,
    columns: &[crate::widgets::IslandGitHubColumn],
) -> IslandGitHubColumnsGeometry {
    let inner_l = panel.0 + 14.0;
    let inner_r = (panel.2 - 14.0).max(inner_l + 40.0);
    let inner_t = panel.1 + 10.0;
    let available_top = inner_t + 20.0 + 8.0;
    let available_bottom = (footer_top - 10.0).max(available_top + 40.0);
    let visible_rows = columns
        .iter()
        .take(3)
        .map(|column| column.items.len())
        .max()
        .unwrap_or(0)
        .clamp(2, crate::widgets::telemetry::GITHUB_MAX_ITEMS_PER_COLUMN);
    let available_height = available_bottom - available_top;
    // The expanded card may already have spare space from its minimum height.
    // Distribute only space beyond that baseline to maximized rows.
    let expanded_available = (island_github_columns_height(columns, 0.0)
        - panel.1
        - 20.0
        - GITHUB_COLUMNS_BUTTON_HEIGHT_DIPS)
        .max(40.0);
    let extra = (available_height - expanded_available).max(0.0);
    let row_height = (GITHUB_COLUMNS_ROW_HEIGHT_DIPS + extra / visible_rows as f32)
        .min(GITHUB_COLUMNS_MAX_ROW_HEIGHT_DIPS);
    let box_height = (available_height - extra
        + (row_height - GITHUB_COLUMNS_ROW_HEIGHT_DIPS) * visible_rows as f32)
        .min(available_height);
    let body_t = available_top + (available_height - box_height) * 0.5;
    let body_b = body_t + box_height;
    let col_count = columns.len().clamp(1, 3);
    let mut col_boxes = crate::dock::dynamic_island::card_kit::split(
        (inner_l, body_t, inner_r, body_b),
        col_count,
        GITHUB_COLUMNS_GAP_DIPS,
    );
    if opentaskbar_ui::direction::direction().is_rtl() {
        col_boxes.reverse();
    }
    let mut out = Vec::with_capacity(col_count);
    for (col, &box_rect) in columns.iter().take(col_count).zip(&col_boxes) {
        let pad_x = 8.0;
        let pad_y = 6.0;
        let cl = box_rect.0 + pad_x;
        let cr = (box_rect.2 - pad_x).max(cl + 8.0);
        let hdr_t = box_rect.1 + pad_y;
        let hdr_b = (hdr_t + 18.0).min(box_rect.3 - pad_y).max(hdr_t);
        let header_rect = (cl, hdr_t, cr, hdr_b);
        let rows_t = hdr_b + 4.0;
        let rows_b = (box_rect.3 - pad_y).max(rows_t);
        let empty_rect = (
            cl,
            rows_t,
            cr,
            (rows_t + row_height).min(rows_b).max(rows_t),
        );
        let item_count = col
            .items
            .len()
            .min(crate::widgets::telemetry::GITHUB_MAX_ITEMS_PER_COLUMN);
        let mut item_rects = Vec::with_capacity(item_count);
        for i in 0..item_count {
            let rt = rows_t + i as f32 * row_height;
            let rb = (rt + row_height).min(rows_b).max(rt);
            item_rects.push((
                box_rect.0 + 4.0,
                rt,
                (box_rect.2 - 4.0).max(box_rect.0 + 12.0),
                rb,
            ));
        }
        out.push(IslandGitHubColumnRects {
            box_rect,
            header_rect,
            empty_rect,
            item_rects,
        });
    }
    IslandGitHubColumnsGeometry { columns: out }
}

/// Full expanded layout for the 3-column interactive GitHub card.
/// `layout.buttons[0]` is the proportional Refresh button (`30 DIP` tall), followed by
/// every clickable item row in `(column, index)` order, and an optional Open Details button.
#[must_use]
pub fn island_github_columns_layout(
    width_dips: f32,
    header_h: f32,
    bottom_inset: f32,
    columns: &[crate::widgets::IslandGitHubColumn],
    refresh_label: &str,
    open_full_label: Option<&str>,
) -> (IslandDetailLayout, f32) {
    let width = if width_dips.is_finite() {
        width_dips.max(80.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let total_h = island_github_columns_height(columns, bottom_inset);
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    let top = (header_h - 4.0).max(24.0);
    let bottom = (total_h - bottom_inset.max(0.0)).max(top + 40.0);
    let panel = (px, top, (width - px).max(px + 40.0), bottom);

    let inner_l = panel.0 + 14.0;
    let inner_r = (panel.2 - 14.0).max(inner_l + 40.0);
    let inner_t = panel.1 + 10.0;
    let inner_b = (panel.3 - 10.0).max(inner_t + 40.0);
    let inner_w = (inner_r - inner_l).max(40.0);

    let btn_top = (inner_b - GITHUB_COLUMNS_BUTTON_HEIGHT_DIPS).max(inner_t + 40.0);
    let refresh_w = (crate::dock::dynamic_island::card_kit::text_width(refresh_label, 12.0) + 26.0)
        .clamp(74.0, 168.0)
        .min(inner_w);
    let refresh_rect = (
        inner_l,
        btn_top,
        (inner_l + refresh_w).min(inner_r),
        (btn_top + GITHUB_COLUMNS_BUTTON_HEIGHT_DIPS).min(inner_b),
    );

    let geo = island_github_columns_geometry(panel, btn_top, columns);
    let item_count: usize = geo.columns.iter().map(|c| c.item_rects.len()).sum();
    let mut buttons = Vec::with_capacity(1 + item_count + usize::from(open_full_label.is_some()));
    buttons.push(refresh_rect);
    for col in &geo.columns {
        buttons.extend_from_slice(&col.item_rects);
    }
    if let Some(open_label) = open_full_label {
        let open_x = refresh_rect.2 + GITHUB_COLUMNS_GAP_DIPS;
        if open_x + 40.0 <= inner_r {
            let open_w = (crate::dock::dynamic_island::card_kit::text_width(open_label, 12.0)
                + 26.0)
                .clamp(74.0, 168.0)
                .min(inner_r - open_x);
            buttons.push((
                open_x,
                btn_top,
                (open_x + open_w).min(inner_r),
                (btn_top + GITHUB_COLUMNS_BUTTON_HEIGHT_DIPS).min(inner_b),
            ));
        }
    }

    let layout = IslandDetailLayout {
        panel,
        title: (inner_l, inner_t, inner_r, (inner_t + 20.0).min(inner_b)),
        headline: (0.0, 0.0, 0.0, 0.0),
        subtitle: (0.0, 0.0, 0.0, 0.0),
        rows: Vec::new(),
        buttons,
        media: None,
        clock: None,
        weather: None,
        notch_stats: None,
        pack7: None,
        live: None,
        quote_viewport: None,
        system: None,
    };
    (layout, total_h)
}

/// Clean 8/12/16px-grid layout for Developer & Analytics unified expanded cards.
pub fn island_dev_detail_layout(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    bottom_inset: f32,
    buttons: usize,
) -> IslandDetailLayout {
    let width = if width_dips.is_finite() {
        width_dips.max(80.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    let top = (header_h - 4.0).max(24.0);
    let bottom = (total_h - bottom_inset.max(0.0)).max(top + 40.0);
    let panel = (px, top, (width - px).max(px + 40.0), bottom);

    let inner_l = panel.0 + 16.0;
    let inner_r = (panel.2 - 16.0).max(inner_l + 40.0);
    let inner_t = panel.1 + 12.0;
    let inner_b = (panel.3 - 12.0).max(inner_t + 40.0);
    let inner_w = (inner_r - inner_l).max(40.0);

    let buttons = buttons.min(4);
    let btn_h = 28.0;
    let gap = 8.0;
    let mut button_rects = Vec::with_capacity(buttons);
    if buttons > 0 {
        let btn_top = (inner_b - btn_h).max(inner_t + 10.0);
        let bw =
            ((inner_w - gap * buttons.saturating_sub(1) as f32) / buttons as f32).clamp(1.0, 150.0);
        let mut x = inner_l;
        for _ in 0..buttons {
            button_rects.push((
                x,
                btn_top,
                (x + bw).min(inner_r),
                (btn_top + btn_h).min(inner_b),
            ));
            x += bw + gap;
        }
    }

    IslandDetailLayout {
        panel,
        title: (inner_l, inner_t, inner_r, (inner_t + 20.0).min(inner_b)),
        headline: (0.0, 0.0, 0.0, 0.0),
        subtitle: (0.0, 0.0, 0.0, 0.0),
        rows: Vec::new(),
        buttons: button_rects,
        media: None,
        clock: None,
        weather: None,
        notch_stats: None,
        pack7: None,
        live: None,
        quote_viewport: None,
        system: None,
    }
}

/// Computes a clamped vertical offset for a scrollable detail body.
pub fn island_detail_scroll_offset(current: f32, max_scroll: f32, delta: f32) -> f32 {
    let max_scroll = if max_scroll.is_finite() {
        max_scroll.max(0.0)
    } else {
        0.0
    };
    let current = if current.is_finite() {
        current.clamp(0.0, max_scroll)
    } else {
        0.0
    };
    if delta.is_finite() {
        (current + delta).clamp(0.0, max_scroll)
    } else {
        current
    }
}

/// Layout for the constrained, scrollable System Stats Notch body.
pub fn island_notch_stats_detail_layout(
    width_dips: f32,
    total_h: f32,
    metric_count: usize,
    process_count: usize,
    show_empty_message: bool,
    requested_offset: f32,
) -> IslandDetailLayout {
    const HORIZONTAL_INSET: f32 = 18.0;
    const TILE_HEIGHT: f32 = 64.0;
    const TILE_GAP: f32 = 8.0;
    const PROCESS_ROW_HEIGHT: f32 = 24.0;

    let width = if width_dips.is_finite() {
        width_dips.max(80.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let height = if total_h.is_finite() {
        total_h.max(NOTCH_STATS_HEADER_DIPS)
    } else {
        NOTCH_STATS_EXPANDED_HEIGHT_DIPS
    };
    let viewport = (0.0, NOTCH_STATS_HEADER_DIPS, width, height);
    let content_left = HORIZONTAL_INSET.min(width * 0.25);
    // Reserve the design's scrollbar gutter while keeping the Notch cards at
    // the reference 134-DIP width on a 328-DIP display.
    let content_right = (width - HORIZONTAL_INSET - 12.0).max(content_left + 32.0);
    let content_width = (content_right - content_left).max(32.0);
    let columns = if content_width >= 280.0 { 2 } else { 1 };
    let metric_count = metric_count.min(4);
    let metric_rows = metric_count.div_ceil(columns);
    let tile_gap_x = 12.0f32.min((content_width * 0.08).max(2.0));
    let tile_width = ((content_width - tile_gap_x * (columns.saturating_sub(1) as f32))
        / columns as f32)
        .max(1.0);
    let tile_top = viewport.1 + 12.0;
    let mut metric_layouts = Vec::with_capacity(metric_count);
    for i in 0..metric_count {
        let row = i / columns;
        let column = i % columns;
        let left = content_left + column as f32 * (tile_width + tile_gap_x);
        let top = tile_top + row as f32 * (TILE_HEIGHT + TILE_GAP);
        let tile = (left, top, left + tile_width, top + TILE_HEIGHT);
        metric_layouts.push(IslandNotchStatsMetricLayout {
            tile,
            label: (left + 10.0, top + 8.0, tile.2 - 10.0, top + 25.0),
            value: (left + 10.0, top + 28.0, tile.2 - 10.0, top + 55.0),
            bar: Some((left + 10.0, top + 55.0, tile.2 - 10.0, top + 61.0)),
        });
    }

    let grid_height = if metric_rows == 0 {
        0.0
    } else {
        metric_rows as f32 * TILE_HEIGHT + metric_rows.saturating_sub(1) as f32 * TILE_GAP
    };
    let title_top = tile_top + grid_height + if metric_rows == 0 { 0.0 } else { 12.0 };
    let processes_title = (
        content_left,
        title_top,
        content_right - 56.0,
        title_top + 18.0,
    );
    let process_memory_label = (
        content_right - 56.0,
        title_top,
        content_right,
        title_top + 18.0,
    );
    let rows_top = title_top + 24.0;
    let mut process_layouts = Vec::with_capacity(process_count.min(8));
    let track_left = (content_left + content_width * 0.52).min(content_right - 48.0);
    let value_left = (content_right - 44.0).max(track_left + 16.0);
    for i in 0..process_count.min(8) {
        let top = rows_top + i as f32 * PROCESS_ROW_HEIGHT;
        process_layouts.push(IslandNotchStatsProcessLayout {
            name: (content_left, top, track_left - 6.0, top + 20.0),
            bar: (
                track_left,
                top + 9.0,
                (value_left - 6.0).max(track_left + 1.0),
                top + 15.0,
            ),
            value: (value_left, top, content_right, top + 20.0),
        });
    }
    let empty_message = (content_left, rows_top, content_right, rows_top + 24.0);
    let content_bottom = if !process_layouts.is_empty() {
        rows_top + process_layouts.len() as f32 * PROCESS_ROW_HEIGHT + 12.0
    } else if show_empty_message {
        empty_message.3 + 12.0
    } else {
        title_top + 12.0
    };
    let max_scroll = (content_bottom - viewport.3).max(0.0);
    let scroll_offset = island_detail_scroll_offset(requested_offset, max_scroll, 0.0);
    let shift = |rect: DipRect| {
        (
            rect.0,
            rect.1 - scroll_offset,
            rect.2,
            rect.3 - scroll_offset,
        )
    };
    let track_top = viewport.1 + 8.0;
    let track_bottom = (viewport.3 - 8.0).max(track_top);
    let track_height = track_bottom - track_top;
    let content_height = (content_bottom - viewport.1).max(1.0);
    let scroll_thumb = (max_scroll > 0.0 && track_height > 0.0).then(|| {
        let thumb_height = (track_height * (track_height / content_height))
            .clamp(24.0f32.min(track_height), track_height);
        let travel = track_height - thumb_height;
        let progress = if max_scroll > 0.0 {
            scroll_offset / max_scroll
        } else {
            0.0
        };
        let top = track_top + travel * progress.clamp(0.0, 1.0);
        (width - 9.0, top, width - 6.0, top + thumb_height)
    });
    let notch_stats = IslandNotchStatsLayout {
        viewport,
        metrics: metric_layouts
            .into_iter()
            .map(|metric| IslandNotchStatsMetricLayout {
                tile: shift(metric.tile),
                label: shift(metric.label),
                value: shift(metric.value),
                bar: metric.bar.map(shift),
            })
            .collect(),
        processes_title: shift(processes_title),
        process_memory_label: shift(process_memory_label),
        processes: process_layouts
            .into_iter()
            .map(|process| IslandNotchStatsProcessLayout {
                name: shift(process.name),
                bar: shift(process.bar),
                value: shift(process.value),
            })
            .collect(),
        empty_message: shift(empty_message),
        scroll_thumb,
        max_scroll,
        scroll_offset,
    };

    IslandDetailLayout {
        panel: viewport,
        title: (0.0, 0.0, 0.0, 0.0),
        headline: (0.0, 0.0, 0.0, 0.0),
        subtitle: (0.0, 0.0, 0.0, 0.0),
        rows: Vec::new(),
        buttons: Vec::new(),
        media: None,
        clock: None,
        weather: None,
        quote_viewport: None,
        notch_stats: Some(notch_stats),
        live: None,
        system: None,
        pack7: None,
    }
}

/// Dedicated expanded layout for the Dynamic Island Media card:
/// large rounded artwork on the left, track metadata + icon transport buttons
/// on the right, and a full-width timeline bar with elapsed/total times below.
pub fn island_media_detail_layout(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    bottom_inset: f32,
) -> IslandDetailLayout {
    let width = if width_dips.is_finite() {
        width_dips.max(80.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    // The header chip is hidden while the Media card is expanded, so start
    // directly beneath the compact top control row (pin + collapse chevron).
    let top = (header_h - 4.0).max(24.0);
    let bottom = (total_h - bottom_inset.max(0.0)).max(top + 40.0);
    let panel = (px, top, (width - px).max(px + 40.0), bottom);

    let inner_l = panel.0 + 10.0;
    let inner_r = (panel.2 - 10.0).max(inner_l + 40.0);
    let inner_t = panel.1 + 4.0;
    let inner_b = (panel.3 - 8.0).max(inner_t + 40.0);

    // Bottom timeline row: `[elapsed] [==== progress ====] [duration]`
    let timeline_h = 20.0;
    let timeline_t = (inner_b - timeline_h).max(inner_t + 20.0);
    let time_w = 34.0;
    let bar_gap = 6.0;
    let position_label = (inner_l, timeline_t, inner_l + time_w, inner_b);
    let duration_label = (
        (inner_r - time_w).max(inner_l + time_w),
        timeline_t,
        inner_r,
        inner_b,
    );
    let bar_l = position_label.2 + bar_gap;
    let bar_r = (duration_label.0 - bar_gap).max(bar_l + 12.0);
    let bar_cy = (timeline_t + inner_b) * 0.5;
    let progress_bar = (bar_l, bar_cy - 2.5, bar_r, bar_cy + 2.5);

    // Upper body above the timeline bar: artwork on the left, track + transport buttons on the right.
    let upper_b = (timeline_t - 12.0).max(inner_t + 32.0);
    let upper_h = (upper_b - inner_t).max(32.0);
    let art_sz = upper_h.clamp(48.0, 108.0);
    let art_t = inner_t + (upper_h - art_sz) * 0.5;
    let artwork = (inner_l, art_t, inner_l + art_sz, art_t + art_sz);

    let right_l = artwork.2 + 14.0;
    let right_r = inner_r.max(right_l + 40.0);
    let headline = (right_l, art_t + 2.0, right_r, (art_t + 24.0).min(upper_b));
    let subtitle = (
        right_l,
        headline.3 + 2.0,
        right_r,
        (headline.3 + 20.0).min(upper_b),
    );

    // Right-side icon transport buttons: Prev (36), Play/Pause (42), Next (36).
    let side_btn = 36.0;
    let play_btn = 42.0;
    let btn_gap = 10.0;
    let cluster_w = side_btn + btn_gap + play_btn + btn_gap + side_btn;
    let btn_x0 = right_l + ((right_r - right_l - cluster_w) * 0.5).max(0.0);
    let btn_cy = (artwork.3 - play_btn * 0.5).max(subtitle.3 + play_btn * 0.5 + 4.0);
    let prev_rect = (
        btn_x0,
        btn_cy - side_btn * 0.5,
        btn_x0 + side_btn,
        btn_cy + side_btn * 0.5,
    );
    let play_x = prev_rect.2 + btn_gap;
    let play_rect = (
        play_x,
        btn_cy - play_btn * 0.5,
        play_x + play_btn,
        btn_cy + play_btn * 0.5,
    );
    let next_x = play_rect.2 + btn_gap;
    let next_rect = (
        next_x,
        btn_cy - side_btn * 0.5,
        next_x + side_btn,
        btn_cy + side_btn * 0.5,
    );

    IslandDetailLayout {
        panel,
        title: (0.0, 0.0, 0.0, 0.0),
        headline,
        subtitle,
        rows: Vec::new(),
        buttons: vec![prev_rect, play_rect, next_rect],
        media: Some(IslandMediaLayout {
            artwork,
            position_label,
            progress_bar,
            duration_label,
        }),
        clock: None,
        weather: None,
        quote_viewport: None,
        notch_stats: None,
        live: None,
        system: None,
        pack7: None,
    }
}

const LIVE_PAD_DIPS: f32 = 12.0;
const LIVE_THUMB_MAX_H_DIPS: f32 = 220.0;
const LIVE_THUMB_MIN_H_DIPS: f32 = 24.0;
const LIVE_CHANNEL_ROW_DIPS: f32 = 26.0;
const LIVE_TITLE_DIPS: f32 = 24.0;
const LIVE_BAR_DIPS: f32 = 5.0;
const LIVE_TIMES_DIPS: f32 = 16.0;
const LIVE_FOOTER_DIPS: f32 = 28.0;
const LIVE_LINK_MAX_W_DIPS: f32 = 220.0;

/// Panel top of the live card: like Media, the header chip is hidden while expanded.
fn live_panel_top(header_h: f32) -> f32 {
    (header_h - 4.0).max(24.0)
}

/// 16:9 preview size for a panel of `panel_w` DIPs, capped so wide strips stay compact.
fn live_thumbnail_size(panel_w: f32) -> (f32, f32) {
    let inner_w = (panel_w - LIVE_PAD_DIPS * 2.0).max(32.0);
    let w = inner_w.min(LIVE_THUMB_MAX_H_DIPS * 16.0 / 9.0);
    (w, w * 9.0 / 16.0)
}

/// Preview size of a card `total_h` DIPs tall. A card shortened to the monitor gives up
/// preview height first, so the channel, timeline and link rows stay on screen.
fn live_thumbnail_size_in(panel_w: f32, header_h: f32, total_h: f32, inset: f32) -> (f32, f32) {
    let (w, h) = live_thumbnail_size(panel_w);
    let room = total_h
        - live_panel_top(header_h)
        - LIVE_PAD_DIPS * 2.0
        - live_body_height_dips()
        - inset.max(0.0);
    if !room.is_finite() || room >= h - 0.01 {
        return (w, h);
    }
    let h = room.max(LIVE_THUMB_MIN_H_DIPS);
    (h * 16.0 / 9.0, h)
}

/// Height of the stacked content below the preview (channel row through footer).
const fn live_body_height_dips() -> f32 {
    10.0 + LIVE_CHANNEL_ROW_DIPS
        + 6.0
        + LIVE_TITLE_DIPS
        + 8.0
        + LIVE_BAR_DIPS
        + 4.0
        + LIVE_TIMES_DIPS
        + 8.0
        + LIVE_FOOTER_DIPS
}

/// Expanded island height that fits the live card at `width_dips` exactly.
pub fn island_live_expanded_height(width_dips: f32, bottom_inset: f32) -> f32 {
    let width = if width_dips.is_finite() {
        width_dips.max(80.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let panel_w = width - island_geo::DETAILS_PADDING_X_DIPS * 2.0;
    let (_, thumb_h) = live_thumbnail_size(panel_w);
    live_panel_top(MEDIA_EXPANDED_HEADER_DIPS)
        + LIVE_PAD_DIPS * 2.0
        + thumb_h
        + live_body_height_dips()
        + bottom_inset.max(0.0)
}

/// Expanded Twitch / Kick / YouTube card: 16:9 preview, avatar + channel + meta row,
/// title, elapsed / total timeline and an eyebrow / link footer. With `has_link` the
/// footer link is the only control (`buttons[0]`); otherwise up to three setup actions
/// share the footer row.
pub fn island_live_detail_layout(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    bottom_inset: f32,
    has_link: bool,
    actions: usize,
) -> IslandDetailLayout {
    let width = if width_dips.is_finite() {
        width_dips.max(80.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    let top = live_panel_top(header_h);
    let bottom = (total_h - bottom_inset.max(0.0)).max(top + 40.0);
    let panel = (px, top, (width - px).max(px + 40.0), bottom);
    let inner_l = panel.0 + LIVE_PAD_DIPS;
    let inner_r = (panel.2 - LIVE_PAD_DIPS).max(inner_l + 32.0);

    let (thumb_w, thumb_h) =
        live_thumbnail_size_in(panel.2 - panel.0, header_h, total_h, bottom_inset);
    let thumb_l = inner_l + ((inner_r - inner_l - thumb_w) * 0.5).max(0.0);
    let thumb_t = panel.1 + LIVE_PAD_DIPS;
    let thumbnail = (thumb_l, thumb_t, thumb_l + thumb_w, thumb_t + thumb_h);

    let row_t = thumbnail.3 + 10.0;
    let row_b = row_t + LIVE_CHANNEL_ROW_DIPS;
    let avatar = (inner_l, row_t, inner_l + LIVE_CHANNEL_ROW_DIPS, row_b);
    let meta_w = ((inner_r - inner_l) * 0.4).min(150.0);
    let meta = (inner_r - meta_w, row_t, inner_r, row_b);
    let channel = (
        avatar.2 + 8.0,
        row_t,
        (meta.0 - 8.0).max(avatar.2 + 8.0),
        row_b,
    );

    let title_t = row_b + 6.0;
    let title = (inner_l, title_t, inner_r, title_t + LIVE_TITLE_DIPS);
    let bar_t = title.3 + 8.0;
    let progress_bar = (inner_l, bar_t, inner_r, bar_t + LIVE_BAR_DIPS);
    let times_t = progress_bar.3 + 4.0;
    let half = (inner_l + inner_r) * 0.5;
    let elapsed_label = (inner_l, times_t, half, times_t + LIVE_TIMES_DIPS);
    let total_label = (half, times_t, inner_r, times_t + LIVE_TIMES_DIPS);

    let footer_t = elapsed_label.3 + 8.0;
    let footer_b = footer_t + LIVE_FOOTER_DIPS;
    let mut buttons = Vec::new();
    let eyebrow_r = if has_link {
        let link_w = ((inner_r - inner_l) * 0.5).min(LIVE_LINK_MAX_W_DIPS);
        buttons.push((inner_r - link_w, footer_t, inner_r, footer_b));
        inner_r - link_w - 8.0
    } else {
        let count = actions.min(3);
        let gap = 8.0;
        let bw = ((inner_r - inner_l - gap * count.saturating_sub(1) as f32) / count.max(1) as f32)
            .clamp(1.0, 150.0);
        let mut x = inner_l;
        for _ in 0..count {
            buttons.push((x, footer_t, (x + bw).min(inner_r), footer_b));
            x += bw + gap;
        }
        if count == 0 { inner_r } else { inner_l }
    };
    let eyebrow = (inner_l, footer_t, eyebrow_r.max(inner_l), footer_b);

    IslandDetailLayout {
        panel,
        title: (0.0, 0.0, 0.0, 0.0),
        headline: title,
        subtitle: meta,
        rows: Vec::new(),
        buttons,
        media: None,
        clock: None,
        weather: None,
        notch_stats: None,
        live: Some(IslandLiveLayout {
            thumbnail,
            avatar,
            channel,
            meta,
            title,
            progress_bar,
            elapsed_label,
            total_label,
            eyebrow,
        }),
        quote_viewport: None,
        pack7: None,
        system: None,
    }
}

/// Dedicated expanded layout for the Dynamic Island Clock card:
/// left column with large time, full weekday + date, timezone pill, settings
/// icon button, and slim day-progress bar; right column with a compact monthly
/// mini calendar highlighting today.
pub fn island_clock_detail_layout(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    bottom_inset: f32,
) -> IslandDetailLayout {
    island_clock_detail_layout_with_notes(width_dips, header_h, total_h, bottom_inset, None)
}

/// Expanded Clock card layout with an optional bottom day-notes drawer.
/// When `drawer_note_count` is `Some(count)`, the upper clock + mini-calendar
/// columns keep their standard `CLOCK_EXPANDED_HEIGHT_DIPS` height so nothing
/// shifts when a day is selected, and the drawer sits cleanly beneath them.
pub fn island_clock_detail_layout_with_notes(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    bottom_inset: f32,
    drawer_note_count: Option<usize>,
) -> IslandDetailLayout {
    let width = if width_dips.is_finite() {
        width_dips.max(80.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    let top = (header_h - 4.0).max(24.0);
    let bottom = (total_h - bottom_inset.max(0.0)).max(top + 40.0);
    let panel = (px, top, (width - px).max(px + 40.0), bottom);

    let inner_l = panel.0 + 10.0;
    let inner_r = (panel.2 - 10.0).max(inner_l + 40.0);
    let inner_t = panel.1 + 4.0;
    let drawer_h = if drawer_note_count.is_some() {
        CLOCK_NOTES_DRAWER_HEIGHT_DIPS
    } else {
        0.0
    };
    let inner_b = (panel.3 - 6.0 - drawer_h).max(inner_t + 40.0);
    let inner_w = (inner_r - inner_l).max(80.0);

    let left_w = (inner_w * 0.42).clamp(132.0, 174.0);
    let left_r = (inner_l + left_w).min(inner_r - 40.0);

    let time_rect = (
        inner_l,
        inner_t + 4.0,
        left_r,
        (inner_t + 38.0).min(inner_b),
    );
    let weekday_rect = (
        inner_l,
        time_rect.3 + 4.0,
        left_r,
        (time_rect.3 + 23.0).min(inner_b),
    );
    let date_rect = (
        inner_l,
        weekday_rect.3 + 1.0,
        left_r,
        (weekday_rect.3 + 19.0).min(inner_b),
    );

    let progress_bar = (
        inner_l,
        (inner_b - 6.0).max(date_rect.3 + 6.0),
        left_r,
        (inner_b - 1.5).max(date_rect.3 + 10.0),
    );
    let progress_label = (
        inner_l,
        (progress_bar.1 - 18.0).max(date_rect.3 + 2.0),
        left_r,
        (progress_bar.1 - 3.0).max(date_rect.3 + 16.0),
    );

    let btn_sz = 22.0;
    let settings_btn = (
        (left_r - btn_sz).max(inner_l),
        (progress_label.1 - btn_sz - 3.0).max(date_rect.3 + 4.0),
        left_r,
        (progress_label.1 - 3.0).max(date_rect.3 + 4.0 + btn_sz),
    );
    let tz_rect = (
        inner_l,
        settings_btn.1 + 2.0,
        (settings_btn.0 - 6.0).max(inner_l + 20.0),
        settings_btn.3 - 2.0,
    );

    let divider_x = (left_r + 12.0).min(inner_r - 20.0);
    let divider_top = inner_t + 6.0;
    let divider_bottom = (inner_b - 4.0).max(divider_top + 10.0);

    let cal_l = (divider_x + 12.0).min(inner_r - 20.0);
    let cal_r = inner_r;
    // Keep the calendar compact on a maximized host. The extra space is shared
    // above and below the calendar, including its heading and weekday labels.
    const MAX_CALENDAR_GRID_HEIGHT: f32 = 6.0 * 28.0;
    let grid_top = inner_t + 42.0;
    let calendar_inset = ((inner_b - 2.0 - grid_top - MAX_CALENDAR_GRID_HEIGHT).max(0.0)) * 0.5;
    let calendar_top = inner_t + calendar_inset;
    let cal_header = (
        cal_l,
        calendar_top + 4.0,
        cal_r,
        (calendar_top + 22.0).min(inner_b),
    );
    let cal_weekdays = (
        cal_l,
        cal_header.3 + 2.0,
        cal_r,
        (cal_header.3 + 17.0).min(inner_b),
    );
    let cal_grid = (
        cal_l,
        cal_weekdays.3 + 3.0,
        cal_r,
        (inner_b - 2.0 - calendar_inset).max(cal_weekdays.3 + 20.0),
    );

    let notes_drawer = drawer_note_count.map(|note_count| {
        let divider_y = inner_b + 6.0;
        let row1_t = divider_y + 6.0;
        let row1_b = row1_t + 18.0;
        let close_w = 20.0;
        let close_btn = ((inner_r - close_w).max(inner_l), row1_t, inner_r, row1_b);
        let heading_rect = (
            inner_l,
            row1_t,
            (close_btn.0 - 6.0).max(inner_l + 20.0),
            row1_b,
        );

        let row2_t = row1_b + 5.0;
        let row2_b = row2_t + 24.0;
        let empty_rect = (inner_l, row2_t, inner_r, row2_b);
        let visible_notes = note_count.min(3);
        let mut note_chips = Vec::with_capacity(visible_notes);
        if visible_notes > 0 {
            let gap = 6.0;
            let total_gaps = gap * (visible_notes.saturating_sub(1) as f32);
            let chip_w = ((inner_w - total_gaps) / visible_notes as f32).max(48.0);
            for idx in 0..visible_notes {
                let cl = inner_l + idx as f32 * (chip_w + gap);
                let cr = (cl + chip_w).min(inner_r);
                let del_w = 18.0_f32.min((cr - cl) * 0.35);
                let chip_rect = (cl, row2_t, cr, row2_b);
                let del_rect = ((cr - del_w).max(cl), row2_t, cr, row2_b);
                note_chips.push((chip_rect, del_rect));
            }
        }

        let row3_t = row2_b + 6.0;
        let row3_b = (panel.3 - 6.0).max(row3_t + 24.0);
        let add_w = 56.0_f32.min((inner_w * 0.28).max(44.0));
        let add_btn = ((inner_r - add_w).max(inner_l), row3_t, inner_r, row3_b);
        let input_rect = (
            inner_l,
            row3_t,
            (add_btn.0 - 6.0).max(inner_l + 30.0),
            row3_b,
        );

        IslandClockNotesLayout {
            divider_y,
            heading_rect,
            close_btn,
            note_chips,
            empty_rect,
            input_rect,
            add_btn,
        }
    });

    IslandDetailLayout {
        panel,
        title: (0.0, 0.0, 0.0, 0.0),
        headline: time_rect,
        subtitle: date_rect,
        rows: Vec::new(),
        buttons: vec![settings_btn],
        media: None,
        clock: Some(IslandClockLayout {
            time_rect,
            weekday_rect,
            date_rect,
            tz_rect,
            progress_label,
            progress_bar,
            divider_x,
            divider_top,
            divider_bottom,
            cal_header,
            cal_weekdays,
            cal_grid,
            notes_drawer,
        }),
        weather: None,
        quote_viewport: None,
        notch_stats: None,
        live: None,
        system: None,
        pack7: None,
    }
}

/// Maps between logical and visual calendar columns. The mapping is its own inverse.
pub(crate) fn clock_calendar_column(column: u32, rtl: bool) -> u32 {
    if rtl { 6 - column } else { column }
}

/// Bounds of an in-month calendar cell, using the same grid as painting and hit testing.
pub(crate) fn clock_calendar_day_rect(
    cal_grid: DipRect,
    grid: crate::widgets::telemetry::CalendarGridInfo,
    day: u32,
    rtl: bool,
) -> Option<DipRect> {
    if !(1..=grid.days_in_month).contains(&day) {
        return None;
    }
    let cell = grid.leading_blanks + day - 1;
    let width = (cal_grid.2 - cal_grid.0) / 7.0;
    let height = (cal_grid.3 - cal_grid.1) / grid.week_rows as f32;
    let left = cal_grid.0 + clock_calendar_column(cell % 7, rtl) as f32 * width;
    let top = cal_grid.1 + (cell / 7) as f32 * height;
    Some((left, top, left + width, top + height))
}

/// Maps a DIP point inside `cal_grid` to the in-month day (`1..=days_in_month`),
/// or `None` when the pointer is outside the grid or over an adjacent-month cell.
#[must_use]
pub fn hit_clock_calendar_day(
    cal_grid: DipRect,
    grid: crate::widgets::telemetry::CalendarGridInfo,
    rtl: bool,
    mx: f32,
    my: f32,
) -> Option<u32> {
    if !rect_contains(cal_grid, mx, my) {
        return None;
    }
    let week_rows = grid.week_rows as i32;
    let grid_w = (cal_grid.2 - cal_grid.0).max(1.0);
    let grid_h = (cal_grid.3 - cal_grid.1).max(1.0);
    let col = (((mx - cal_grid.0) / grid_w) * 7.0).floor() as i32;
    let row = (((my - cal_grid.1) / grid_h) * week_rows as f32).floor() as i32;
    if !(0..7).contains(&col) || !(0..week_rows).contains(&row) {
        return None;
    }
    grid.day_at(row, clock_calendar_column(col as u32, rtl) as i32)
}

/// Dedicated expanded layout for the Dynamic Island Weather card:
/// inline-start column with weather details and refresh, and inline-end forecast.
pub fn island_weather_detail_layout(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    bottom_inset: f32,
    forecast_count: usize,
) -> IslandDetailLayout {
    island_weather_detail_layout_for_direction(
        width_dips,
        header_h,
        total_h,
        bottom_inset,
        forecast_count,
        opentaskbar_ui::direction::direction(),
    )
}

pub(crate) fn island_weather_detail_layout_for_direction(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    bottom_inset: f32,
    forecast_count: usize,
    direction: opentaskbar_ui::direction::Direction,
) -> IslandDetailLayout {
    let width = if width_dips.is_finite() {
        width_dips.max(80.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    let top = (header_h - 4.0).max(24.0);
    let bottom = (total_h - bottom_inset.max(0.0)).max(top + 40.0);
    let panel = (px, top, (width - px).max(px + 40.0), bottom);

    let inner_l = panel.0 + 10.0;
    let inner_r = (panel.2 - 10.0).max(inner_l + 40.0);
    let inner_t = panel.1 + 4.0;
    let inner_b = (panel.3 - 6.0).max(inner_t + 40.0);
    let inner_w = (inner_r - inner_l).max(80.0);

    let left_w = (inner_w * 0.43).clamp(136.0, 178.0);
    let left_r = (inner_l + left_w).min(inner_r - 40.0);

    let hero_icon = (inner_l, inner_t + 6.0, inner_l + 34.0, inner_t + 40.0);
    let hero_temp = (
        hero_icon.2 + 8.0,
        inner_t + 4.0,
        left_r,
        (inner_t + 40.0).min(inner_b),
    );
    let city_rect = (
        inner_l,
        hero_temp.3 + 6.0,
        left_r,
        (hero_temp.3 + 24.0).min(inner_b),
    );
    let cond_rect = (
        inner_l,
        city_rect.3 + 1.0,
        left_r,
        (city_rect.3 + 18.0).min(inner_b),
    );

    let btn_sz = 24.0;
    let refresh_btn = (
        (left_r - btn_sz).max(inner_l),
        (inner_b - btn_sz - 2.0).max(cond_rect.3 + 6.0),
        left_r,
        (inner_b - 2.0).max(cond_rect.3 + 6.0 + btn_sz),
    );
    let pills_rect = (
        inner_l,
        (inner_b - 44.0).max(cond_rect.3 + 6.0),
        (refresh_btn.0 - 6.0).max(inner_l + 30.0),
        inner_b - 2.0,
    );

    let divider_x = (left_r + 12.0).min(inner_r - 20.0);
    let divider_top = inner_t + 6.0;
    let divider_bottom = (inner_b - 4.0).max(divider_top + 10.0);

    let right_l = (divider_x + 12.0).min(inner_r - 20.0);
    let right_r = inner_r;
    let hdr_b = (inner_t + 22.0).min(inner_b);
    let right_w = (right_r - right_l).max(40.0);
    let hdr_gap = 6.0;
    let range_w = (right_w * 0.48)
        .clamp(72.0, 112.0)
        .min((right_w - 46.0).max(40.0));
    let forecast_today_range = (
        (right_r - range_w).max(right_l),
        inner_t + 4.0,
        right_r,
        hdr_b,
    );
    let forecast_title = (
        right_l,
        inner_t + 4.0,
        (forecast_today_range.0 - hdr_gap).max(right_l + 24.0),
        hdr_b,
    );
    let forecast_sep_y = hdr_b + 3.0;

    let rows_top = forecast_sep_y + 8.0;
    let rows_count = forecast_count.min(3);
    let mut forecast_rows = Vec::with_capacity(rows_count);
    if rows_count > 0 {
        let avail_h = (inner_b - rows_top - 4.0).max(rows_count as f32 * 18.0);
        let row_h = (avail_h / rows_count as f32).clamp(22.0, 36.0);
        let total_rows_h = row_h * rows_count as f32;
        let start_y = rows_top + ((avail_h - total_rows_h) * 0.5).max(0.0);
        for i in 0..rows_count {
            let rt = start_y + i as f32 * row_h;
            forecast_rows.push((right_l, rt, right_r, (rt + row_h).min(inner_b)));
        }
    }

    let mirror = |rect: DipRect| -> DipRect {
        let (l, r) = opentaskbar_ui::direction::mirror_span(direction, 0.0, width, rect.0, rect.2);
        (l, rect.1, r, rect.3)
    };
    let hero_temp = mirror(hero_temp);
    let cond_rect = mirror(cond_rect);
    IslandDetailLayout {
        panel,
        title: (0.0, 0.0, 0.0, 0.0),
        headline: hero_temp,
        subtitle: cond_rect,
        rows: Vec::new(),
        buttons: vec![mirror(refresh_btn)],
        media: None,
        clock: None,
        weather: Some(IslandWeatherLayout {
            direction,
            hero_icon: mirror(hero_icon),
            hero_temp,
            city_rect: mirror(city_rect),
            cond_rect,
            pills_rect: mirror(pills_rect),
            divider_x: if direction.is_rtl() {
                width - divider_x
            } else {
                divider_x
            },
            divider_top,
            divider_bottom,
            forecast_title: mirror(forecast_title),
            forecast_today_range: mirror(forecast_today_range),
            forecast_sep_y,
            forecast_rows: forecast_rows.into_iter().map(mirror).collect(),
        }),
        quote_viewport: None,
        notch_stats: None,
        live: None,
        system: None,
        pack7: None,
    }
}

/// Media key the Island sends for a click at `rel_x`, `None` for the chip body.
pub(crate) fn island_media_chip_command(
    rel_x: f32,
    width: f32,
    chip_h: f32,
    has_media: bool,
) -> Option<u16> {
    if !has_media {
        // The idle chip draws a lone Play button at its right edge.
        return (rel_x >= width - 38.0).then_some(VK_MEDIA_PLAY_PAUSE);
    }
    match chip_sub_zone("media", rel_x, width, chip_h)? {
        0 => Some(VK_MEDIA_PREV_TRACK),
        1 => Some(VK_MEDIA_PLAY_PAUSE),
        _ => Some(VK_MEDIA_NEXT_TRACK),
    }
}

/// Hover/press sub-zone inside a chip, mirroring its painter (`media` transport buttons,
/// Quick Settings toggles, timer play/pause).
pub fn chip_sub_zone(widget_id: &str, rel_x: f32, width: f32, chip_h: f32) -> Option<u8> {
    match registry::canonical_widget_id(widget_id) {
        "media" => {
            let [prev, play, next] =
                crate::widgets::media_chip_controls(width, chip_h, true).buttons;
            // The gaps belong to the nearest button, so no click between two icons is lost.
            if rel_x < prev.0 {
                None
            } else if rel_x < (prev.1 + play.0) * 0.5 {
                Some(0)
            } else if rel_x < (play.1 + next.0) * 0.5 {
                Some(1)
            } else {
                Some(2)
            }
        }
        "quicksettings" => Some(crate::dock::layout::quick_settings_zone(
            rel_x,
            width,
            &opentaskbar_core::settings::QuickSettingsGroup::ALL,
        )),
        "screenshot" => Some(crate::widgets::widget_screenshot::screenshot_chip_zone(
            rel_x, width,
        )),
        "focus" | "stopwatch" | "countdown" => Some(u8::from(rel_x >= width - 36.0)),
        _ => None,
    }
}

/// Whether a chip must refresh every second (seconds clock, running timers).
pub fn chip_is_time_sensitive(spec: &WidgetChipSpec, settings: &DockSettings) -> bool {
    match spec {
        WidgetChipSpec::Timed { running, .. } => *running,
        WidgetChipSpec::Clock { second, .. } => settings.clock_show_seconds || second.is_some(),
        WidgetChipSpec::IslandProductivity(ProductivityChip::Awake { mood, countdown }) => {
            mood.is_active() && countdown.contains(':')
        }
        _ => false,
    }
}

/// Custom island colour from `DynamicIslandBackgroundColor` (`#RRGGBB` / `#AARRGGBB`).
pub fn custom_island_rgb(settings: &DockSettings) -> Option<Rgb> {
    settings
        .dynamic_island_background_hex()
        .and_then(design::parse_hex_rgb)
        .or_else(|| {
            settings
                .dynamic_island_background_color
                .as_deref()
                .and_then(design::parse_hex_rgb)
        })
}

/// `(glass tint, rim)` for the island. `UseTheme` follows the active theme surface:
/// Dock/neutral is the base and the translucent Island overlay
/// (`WidgetIsland`/`WidgetIslandStroke`) is composited over it per channel;
/// Island alone is used only when no dock token is authored. No rim fallback is
/// applied here so the caller can compose the layers first.
pub fn island_theme_tint(settings: &DockSettings) -> (Option<Rgb>, Option<Rgb>) {
    if settings.dynamic_island_use_theme {
        let (island_tint, island_rim) =
            design::theme::theme_surface_tint_rgba("WidgetIsland", "WidgetIslandStroke");
        let (dock_tint, dock_rim) =
            design::theme::theme_surface_tint_rgba("DockMaterial", "DockBorderMaterial");
        let compose = |base: Option<design::tokens::Rgba>,
                       overlay: Option<design::tokens::Rgba>|
         -> Option<Rgb> {
            match (base, overlay) {
                // Island brushes are translucent overlays, not opaque surfaces:
                // composite them over the dock base instead of replacing it.
                (Some(base), Some(overlay)) => {
                    let color = overlay.composite_over(base);
                    Some((color.r, color.g, color.b))
                }
                (Some(base), None) => Some((base.r, base.g, base.b)),
                (None, Some(overlay)) => Some((overlay.r, overlay.g, overlay.b)),
                (None, None) => None,
            }
        };
        (
            compose(dock_tint, island_tint),
            compose(dock_rim, island_rim),
        )
    } else {
        (custom_island_rgb(settings), None)
    }
}

/// Solid / glass-fallback fill colour of the island capsule.
pub fn island_fill_rgb(settings: &DockSettings, is_dark: bool) -> Rgb {
    let neutral = design::active_palette(is_dark).dock_pill;
    if settings.dynamic_island_use_theme {
        island_theme_tint(settings).0.unwrap_or(neutral)
    } else {
        custom_island_rgb(settings).unwrap_or(neutral)
    }
}

/// A single line of the 246px details panel (`WidgetChipDetails` / `GetDetails()`).
#[derive(Clone, Debug, PartialEq)]
pub struct DetailLine {
    pub label: String,
    pub value: String,
    pub accent: bool,
}

/// Per-widget details provider result (`GetDetails()` on TimedWidgetTile / Clock / etc.).
#[derive(Clone, Debug, PartialEq)]
pub struct WidgetDetails {
    pub widget_id: String,
    pub title: String,
    pub lines: Vec<DetailLine>,
}

/// Global input pre-process outcome. `Consumed` means the dock must not forward
/// the key to the focused widget or the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputDisposition {
    PassThrough,
    Consumed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandInput {
    Escape,
    Left,
    Right,
}

/// Island page specification: collapsed chip width and optional expanded width.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)]
pub struct PageWidth {
    pub collapsed: f32,
    pub expanded: f32,
}

#[allow(dead_code)]
pub const STANDARD_PAGE: PageWidth = PageWidth {
    collapsed: 168.0,
    expanded: island_geo::EXPANDED_PREFERRED_MIN_DIPS,
};
#[allow(dead_code)]
pub const TIMED_PAGE: PageWidth = PageWidth {
    collapsed: 196.0,
    expanded: island_geo::EXPANDED_PREFERRED_MIN_DIPS,
};
#[allow(dead_code)]
pub const MEDIA_PAGE: PageWidth = PageWidth {
    collapsed: 314.0,
    expanded: 560.0,
};

/// One draggable value bar of a System & Controls card: its caption row and track.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IslandSliderLayout {
    pub(crate) kind: crate::widgets::island_system::SystemSlider,
    pub(crate) label: DipRect,
    pub(crate) track: DipRect,
}

/// Expanded System & Controls card geometry. Interactive controls other than the
/// sliders are [`IslandDetailLayout::buttons`], in the card's action order.
#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct IslandSystemLayout {
    /// Card heading: widget glyph and name.
    pub(crate) title: DipRect,
    /// List rows: wireless devices, drives or busiest processes.
    pub(crate) rows: Vec<DipRect>,
    /// Stats metric tiles.
    pub(crate) tiles: Vec<DipRect>,
    /// Column captions above the process rows.
    pub(crate) row_header: Option<DipRect>,
    /// Network chart.
    pub(crate) chart: Option<DipRect>,
    /// Large readings: download/upload blocks, timer clock or day percent.
    pub(crate) values: Vec<DipRect>,
    /// Caption above the audio output dropdown.
    pub(crate) caption: Option<DipRect>,
    pub(crate) sliders: Vec<IslandSliderLayout>,
    /// Day progress hour cells and their `00:00 / 24:00` captions.
    pub(crate) timeline: Option<DipRect>,
    pub(crate) timeline_labels: Option<DipRect>,
}

/// Action index of the expanded System card slider whose track (with a 4 DIP
/// hover margin) is under the pointer. Sliders continue the button index
/// space as `buttons_len + index`, the same index the keyboard focus sets and
/// the System card painter tests with `hovered`.
pub(crate) fn system_slider_action_index(
    buttons_len: usize,
    sliders: &[IslandSliderLayout],
    mx: f32,
    my: f32,
) -> Option<usize> {
    sliders.iter().enumerate().find_map(|(index, slider)| {
        let track = slider.track;
        let hit = (track.0 - 4.0, track.1 - 4.0, track.2 + 4.0, track.3 + 4.0);
        rect_contains(hit, mx, my).then_some(buttons_len + index)
    })
}

/// Quick Settings actions retain their semantic order in both reading directions.
pub(crate) fn quick_tile_buttons(
    left: f32,
    right: f32,
    top: f32,
    direction: opentaskbar_ui::direction::Direction,
) -> [DipRect; 6] {
    let mid = (left + right) * 0.5;
    let half_gap = 4.0;
    let more_width = 32.0;
    let height = 40.0;
    let split_bottom = top + height;
    let second_top = split_bottom + 8.0;
    let second_bottom = second_top + height;
    [
        (left, top, mid - half_gap - more_width, split_bottom),
        (
            mid - half_gap - more_width,
            top,
            mid - half_gap,
            split_bottom,
        ),
        (mid + half_gap, top, right - more_width, split_bottom),
        (right - more_width, top, right, split_bottom),
        (left, second_top, mid - half_gap, second_bottom),
        (mid + half_gap, second_top, right, second_bottom),
    ]
    .map(|(l, t, r, b)| {
        let (l, r) = opentaskbar_ui::direction::mirror_span(direction, left, right, l, r);
        (l, t, r, b)
    })
}

/// Position of `x` along a slider track as `0..=1`, with no thumb inset:
/// system sliders fill edge-to-edge, unlike the media seek bar whose thumb
/// travels inset by its radius (see `media_ext::island_slider_ratio_at`).
pub(crate) fn island_slider_ratio(track: DipRect, x: f32) -> f32 {
    let width = track.2 - track.0;
    if !x.is_finite() || width <= 0.0 {
        return 0.0;
    }
    let raw = ((x - track.0) / width).clamp(0.0, 1.0);
    if opentaskbar_ui::direction::direction().is_rtl() {
        1.0 - raw
    } else {
        raw
    }
}

/// Expanded layout of a System & Controls card, sized by
/// [`crate::widgets::island_system::SystemCard::expanded_height`].
pub(crate) fn island_system_detail_layout(
    card: &crate::widgets::island_system::SystemCard,
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    bottom_inset: f32,
) -> IslandDetailLayout {
    use crate::widgets::island_system::{COUNTDOWN_PRESETS, ProcessList, SystemCard, SystemSlider};
    let width = if width_dips.is_finite() {
        width_dips.max(120.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    let top = (header_h - 4.0).max(24.0);
    let bottom = (total_h - bottom_inset.max(0.0)).max(top + 40.0);
    let panel = (px, top, (width - px).max(px + 40.0), bottom);
    let l = panel.0 + 10.0;
    let r = (panel.2 - 10.0).max(l + 60.0);
    let w = r - l;
    let mut y = panel.1 + 4.0;
    let mut system = IslandSystemLayout {
        title: (l, y, r, y + 20.0),
        ..IslandSystemLayout::default()
    };
    y += 30.0;
    let mut buttons = Vec::new();
    let half_gap = 4.0;
    let mid = l + w * 0.5;
    // Maximized cards can use extra room for readable rows without stretching
    // controls indefinitely on tall monitors. Expanded geometry stays unchanged.
    let extra_height = (total_h - header_h - card.expanded_height()).max(0.0);
    match card {
        SystemCard::Wireless { devices, .. } => {
            let count = devices.len().clamp(1, 4);
            let extra = (extra_height / count as f32).min(8.0);
            for i in 0..count {
                let t = y + i as f32 * (30.0 + extra);
                system.rows.push((l, t, r, t + 26.0 + extra));
            }
        }
        SystemCard::Storage { drives, .. } => {
            let count = drives.len().clamp(1, 4);
            let extra = (extra_height / count as f32).min(8.0);
            for i in 0..count {
                let t = y + i as f32 * (40.0 + extra);
                system.rows.push((l, t, r, t + 32.0 + extra));
            }
        }
        SystemCard::Stats(stats) => {
            let tile_rows = stats.metrics.len().div_ceil(2).max(1);
            let tile_extra = (extra_height / (tile_rows as f32 + 2.0)).min(16.0);
            let tile_h = 104.0 + tile_extra;
            if stats.metrics.len() == 1 {
                system.tiles.push((l, y, r, y + tile_h));
            } else {
                for (index, _) in stats.metrics.iter().enumerate() {
                    let top = y + (index / 2) as f32 * (tile_h + 8.0);
                    let (left, right) = if index % 2 == 0 {
                        (l, mid - half_gap)
                    } else {
                        (mid + half_gap, r)
                    };
                    system.tiles.push((left, top, right, top + tile_h));
                }
            }
            y += stats.metrics.len().div_ceil(2).max(1) as f32 * (tile_h + 8.0) + 4.0;
            system.row_header = Some((l, y, r, y + 18.0));
            y += 24.0;
            let rows = match &stats.processes {
                ProcessList::Ready(rows) => rows.len().max(1),
                ProcessList::Status(_) => 1,
            };
            let remaining = (extra_height - tile_extra * tile_rows as f32).max(0.0);
            let row_extra = (remaining / rows as f32).min(6.0);
            for i in 0..rows {
                let t = y + i as f32 * (26.0 + row_extra);
                system.rows.push((l, t, r, t + 22.0 + row_extra));
            }
        }
        SystemCard::Net(_) => {
            let block_h = 104.0;
            let chart_r = l + w * 0.36;
            let chart_t = y + (block_h - 64.0) * 0.5;
            system.chart = Some((l, chart_t, chart_r, chart_t + 64.0));
            let values_l = chart_r + 16.0;
            system
                .values
                .push((values_l, y, r, y + block_h * 0.5 - 4.0));
            system
                .values
                .push((values_l, y + block_h * 0.5 + 4.0, r, y + block_h));
        }
        SystemCard::Audio(_) => {
            system.caption = Some((l, y, r, y + 16.0));
            buttons.push((l, y + 22.0, r, y + 58.0));
            y += 72.0;
            system.sliders.push(IslandSliderLayout {
                kind: SystemSlider::Volume,
                label: (l, y, r, y + 18.0),
                track: (l, y + 26.0, r, y + 50.0),
            });
        }
        SystemCard::Quick(quick) => {
            let tiles = quick_tile_buttons(l, r, y, opentaskbar_ui::direction::direction());
            y = tiles[5].3 + 14.0;
            buttons.extend(tiles);
            let mut push_slider = |kind| {
                system.sliders.push(IslandSliderLayout {
                    kind,
                    label: (l, y, r, y + 18.0),
                    track: (l, y + 22.0, r, y + 58.0),
                });
                y += 68.0;
            };
            if quick.brightness.is_some() {
                push_slider(SystemSlider::Brightness);
            }
            push_slider(SystemSlider::Opacity);
        }
        SystemCard::Timer { countdown, .. } => {
            let button_w = ((w - 8.0) * 0.5).min(128.0);
            let pair = |t: f32, buttons: &mut Vec<DipRect>| {
                buttons.push((l, t, l + button_w, t + 36.0));
                buttons.push((l + button_w + 8.0, t, l + button_w * 2.0 + 8.0, t + 36.0));
            };
            if countdown.is_some() {
                let mut stack = CardStack {
                    l,
                    r,
                    y: system.title.3,
                };
                system.values.push(stack.gap(8.0).row(44.0));
                system.timeline = Some(stack.gap(10.0).row(6.0));
                let chips = stack.gap(12.0).row(CHIP_H);
                pair(stack.gap(10.0).row(36.0).1, &mut buttons);
                // Action order: start/pause, reset, then the presets.
                buttons.extend(chip_bar(chips, COUNTDOWN_PRESETS.len()));
            } else {
                system.values.push((l, y, r, y + 48.0));
                pair(y + 62.0, &mut buttons);
            }
        }
        SystemCard::Day { .. } => {
            let mut stack = CardStack {
                l,
                r,
                y: system.title.3,
            };
            system.values.push(stack.gap(8.0).row(42.0));
            system.timeline = Some(stack.gap(8.0).row(24.0));
            system.timeline_labels = Some(stack.gap(4.0).row(14.0));
            system.tiles = metric_row(stack.gap(12.0).row(46.0), 2);
        }
    }
    IslandDetailLayout {
        panel,
        title: system.title,
        headline: system.title,
        subtitle: system.title,
        rows: Vec::new(),
        buttons,
        media: None,
        clock: None,
        weather: None,
        system: Some(system),
        notch_stats: None,
        pack7: None,
        live: None,
        quote_viewport: None,
    }
}

/// Hit regions of the compact Quick Settings capsule, in capsule-local DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuickPillLayout {
    pub wifi: DipRect,
    pub wifi_more: DipRect,
    pub bluetooth: DipRect,
    pub bluetooth_more: DipRect,
    pub night_light: DipRect,
    pub do_not_disturb: DipRect,
    pub separator_x: f32,
    pub opacity_icon: DipRect,
    pub opacity_track: DipRect,
    pub opacity_value: DipRect,
}

/// Width of the compact Quick Settings capsule.
pub const QUICK_PILL_WIDTH_DIPS: f32 = 384.0;

/// Interactive regions of the compact Quick Settings capsule.
pub fn quick_pill_layout(width: f32, height: f32) -> QuickPillLayout {
    let width = if width.is_finite() {
        width.max(QUICK_PILL_WIDTH_DIPS * 0.75)
    } else {
        QUICK_PILL_WIDTH_DIPS
    };
    let cy = if height.is_finite() {
        height * 0.5
    } else {
        19.0
    };
    let (t, b) = (cy - 13.0, cy + 13.0);
    let mut x = 8.0;
    let mut take = |w: f32, gap: f32| {
        let rect = (x, t, x + w, b);
        x += w + gap;
        rect
    };
    let wifi = take(30.0, 0.0);
    let wifi_more = take(20.0, 6.0);
    let bluetooth = take(30.0, 0.0);
    let bluetooth_more = take(20.0, 6.0);
    let night_light = take(30.0, 6.0);
    let do_not_disturb = take(30.0, 8.0);
    let separator_x = x;
    x += 9.0;
    let opacity_icon = (x, t, x + 18.0, b);
    x += 24.0;
    let value_w = 36.0;
    let right = width - 12.0;
    let opacity_value = ((right - value_w).max(x + 40.0), t, right, b);
    let opacity_track = (
        x,
        cy - 12.0,
        (opacity_value.0 - 6.0).max(x + 24.0),
        cy + 12.0,
    );
    let dir = opentaskbar_ui::direction::direction();
    let mirror = |rect: DipRect| -> DipRect {
        let (l, r) = opentaskbar_ui::direction::mirror_span(dir, 0.0, width, rect.0, rect.2);
        (l, rect.1, r, rect.3)
    };
    let separator_x = if dir.is_rtl() {
        width - separator_x
    } else {
        separator_x
    };
    QuickPillLayout {
        wifi: mirror(wifi),
        wifi_more: mirror(wifi_more),
        bluetooth: mirror(bluetooth),
        bluetooth_more: mirror(bluetooth_more),
        night_light: mirror(night_light),
        do_not_disturb: mirror(do_not_disturb),
        separator_x,
        opacity_icon: mirror(opacity_icon),
        opacity_track: mirror(opacity_track),
        opacity_value: mirror(opacity_value),
    }
}

/// Bounding box and divider edge for a two-segment pill (the main toggle and
/// its "more" chevron) whose rects [`quick_pill_layout`] already mirrors for
/// RTL.
///
/// The filled background must span both segments, so it is the bounding box of
/// the two rects. Using `(main.0, more.2)` instead collapses to zero width in
/// RTL, where mirroring puts `more` to the left of `main` and `main.0 ==
/// more.2`. The divider sits on the edge the two segments share: `more.0` in
/// LTR, `more.2` in RTL.
pub fn pill_split_rects(main: DipRect, more: DipRect, is_rtl: bool) -> (DipRect, f32) {
    let whole = (main.0.min(more.0), main.1, main.2.max(more.2), main.3);
    let divider = if is_rtl { more.2 } else { more.0 };
    (whole, divider)
}
