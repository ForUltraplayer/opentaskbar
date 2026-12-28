#![allow(clippy::unchecked_time_subtraction)]
#![allow(
    clippy::case_sensitive_file_extension_comparisons,
    clippy::duration_suboptimal_units
)]
use super::*;
use crate::dock::layout::{centered_shell_rect, content_strip_width};

/// Test-local forwards to the production `*_for`/`*_with` entry points (the
/// old default-argument wrappers were removed as dead production code).
fn build_slots(pins: &[PinnedApp], running: &[RunningWindow], prev: &[DockSlot]) -> Vec<DockSlot> {
    build_slots_for(pins, running, prev, &DockSettings::default())
}

fn profile_peak(settings: &DockSettings) -> f32 {
    profile_peak_with_animations(settings, &settings.icon_animations.sanitized())
}

fn profile_max_scale(settings: &DockSettings) -> f32 {
    profile_max_scale_with_animations(settings, &settings.icon_animations.sanitized())
}

fn compute_window_rect(
    settings: &DockSettings,
    slot_count: usize,
    monitor: MonitorInfo,
) -> (i32, i32, i32, i32) {
    compute_window_rect_with(settings, slot_count, &monitor, &EffectiveMetrics::default())
}

fn widget_has_flyout_ci(id: &str) -> bool {
    let canonical = registry::canonical_widget_id(id);
    widgets::widget_has_flyout(canonical)
        || registry::widget_descriptor(canonical).is_some_and(|widget| widget.has_flyout)
        || widgets::widget_has_flyout(&id.to_ascii_lowercase())
}

#[test]
fn hover_flyout_gate_accepts_legacy_casing_and_custom_ids() {
    assert!(widget_has_flyout_ci("clock"));
    assert!(widget_has_flyout_ci("Clock"));
    assert!(widget_has_flyout_ci("SystemStats"));
    assert!(widget_has_hover_flyout_ci("Clock"));
    assert!(widget_has_hover_flyout_ci("SystemStats"));
    // AI quota widgets remain flyout-free.
    assert!(!widget_has_flyout_ci("AiUsageClaude"));
    assert!(!widget_has_hover_flyout_ci("AiUsageClaude"));
    assert!(!widget_has_flyout_ci("screenshot"));
    assert!(!widget_has_hover_flyout_ci("screenshot"));
    assert!(!widget_has_flyout_ci("battery"));
    assert!(!widget_has_hover_flyout_ci("Battery"));
    assert!(!widget_has_flyout_ci("no_such_widget"));
    assert!(!widget_has_hover_flyout_ci("no_such_widget"));
}

#[test]
fn multi_monitor_anchor_selects_the_dock_on_the_flyout_monitor() {
    let anchors = [
        (11, FlyoutKind::Start, (100, 900, 160, 940)), // primary dock
        (22, FlyoutKind::Start, (-1860, 900, -1800, 940)), // left secondary dock
        (33, FlyoutKind::Start, (0, 0, 0, 0)),         // hidden Start button
    ];
    let monitors = |hwnd: usize| match hwnd {
        11 => 1,
        22 | 33 => 2,
        900 => 2, // the flyout lives on monitor 2
        _ => 0,
    };
    // A flyout on monitor 2 must use the secondary dock, not the global primary.
    assert_eq!(
        select_anchor_for(&anchors, FlyoutKind::Start, 900, monitors),
        (-1860, 900, -1800, 940)
    );
    assert_eq!(
        select_anchor_for(&anchors, FlyoutKind::Start, 11, monitors),
        (100, 900, 160, 940)
    );
    // Empty anchor is never chosen; unknown monitors fall back to the first
    // valid dock so a missing monitor cannot leave a flyout unanchored.
    assert_eq!(
        select_anchor_for(&anchors, FlyoutKind::Start, 0, monitors),
        (100, 900, 160, 940)
    );
    assert_eq!(
        select_anchor_for(
            &[(33, FlyoutKind::Start, (0, 0, 0, 0))],
            FlyoutKind::Start,
            900,
            monitors
        ),
        (0, 0, 0, 0)
    );
    assert!(!anchor_is_valid((0, 0, 0, 0)));
    assert!(anchor_is_valid((0, 0, 1, 1)));
}

#[test]
fn shell_anchors_are_selected_per_kind_not_across_kinds() {
    // Same dock, three different buttons; each kind must resolve its own rect.
    let anchors = [
        (11, FlyoutKind::Start, (100, 900, 160, 940)),
        (11, FlyoutKind::Search, (200, 900, 260, 940)),
        (11, FlyoutKind::ControlCenter, (300, 900, 360, 940)),
        // A second monitor's buttons must never leak into the first.
        (22, FlyoutKind::Start, (-1860, 900, -1800, 940)),
        (22, FlyoutKind::Search, (-1860, 900, -1800, 940)),
    ];
    let monitors = |hwnd: usize| match hwnd {
        11 => 1,
        22 => 2,
        900 => 2,
        _ => 0,
    };
    for (kind, expected) in [
        (FlyoutKind::Start, (-1860, 900, -1800, 940)),
        (FlyoutKind::Search, (-1860, 900, -1800, 940)),
        // No CC dock on monitor 2: fall back to the first valid *CC* rect,
        // never to another kind's rect on the same monitor.
        (FlyoutKind::ControlCenter, (300, 900, 360, 940)),
    ] {
        assert_eq!(select_anchor_for(&anchors, kind, 900, monitors), expected);
    }
    assert_eq!(
        first_valid_anchor(&anchors, FlyoutKind::ControlCenter),
        (300, 900, 360, 940)
    );
    assert_eq!(
        select_anchor_for(&anchors, FlyoutKind::ControlCenter, 11, monitors),
        (300, 900, 360, 940)
    );
    // An invalid rect for one kind cannot act as a fallback for another.
    let only_invalid = [(11, FlyoutKind::Search, (0, 0, 0, 0))];
    assert_eq!(
        select_anchor_for(&only_invalid, FlyoutKind::ControlCenter, 900, monitors),
        (0, 0, 0, 0)
    );
}

#[test]
fn destroying_a_dock_drops_only_its_own_start_anchor_entries() {
    let mut anchors = vec![
        (11, FlyoutKind::Start, (100, 900, 160, 940)),
        (11, FlyoutKind::ControlCenter, (300, 900, 360, 940)),
        (22, FlyoutKind::Start, (-1860, 900, -1800, 940)),
    ];
    retain_dock(&mut anchors, 11);
    // The destroyed dock's Start *and* other kinds are gone; the surviving dock
    // keeps its anchor so a monitor-only Start open still resolves a real owner.
    assert_eq!(
        anchors,
        vec![(22, FlyoutKind::Start, (-1860, 900, -1800, 940))]
    );
    retain_dock(&mut anchors, 22);
    assert_eq!(anchors.len(), 0);
    // A handle with no published anchors is a no-op, not a panic.
    retain_dock(&mut anchors, 99);
    assert_eq!(anchors.len(), 0);
}

#[test]
fn clicked_start_button_anchor_wins_over_the_resting_rect() {
    use crate::platform::start_menu_state::choose_start_anchor;
    let clicked = (120, 900, 180, 940);
    let resting = (100, 900, 160, 940);
    // A valid press-time rect keeps the flyout on the clicked (magnified) cell.
    assert_eq!(choose_start_anchor(clicked, resting), clicked);
    // An invalid click rect (hidden button / stale geometry) uses the registry.
    assert_eq!(choose_start_anchor((0, 0, 0, 0), resting), resting);
    assert_eq!(choose_start_anchor((5, 5, 5, 40), resting), resting);
    assert_eq!(choose_start_anchor((5, 5, 40, 5), resting), resting);
}

#[test]
fn clicked_dock_anchor_wins_over_monitor_guess() {
    // The Start window can live on a monitor hosting several docks. The dock
    // whose button was clicked must supply the anchor, with the flyout HWND's
    // monitor used only as a fallback.
    let anchors = [
        (11, FlyoutKind::Start, (100, 900, 160, 940)),
        (22, FlyoutKind::Start, (-1860, 900, -1800, 940)),
    ];
    let monitors = |hwnd: usize| match hwnd {
        11 => 1,
        22 => 2,
        900 => 2, // Start window on monitor 2
        _ => 0,
    };
    assert_eq!(
        select_anchor_for_owner(&anchors, FlyoutKind::Start, 11, 900, monitors),
        (100, 900, 160, 940)
    );
    assert_eq!(
        select_anchor_for_owner(&anchors, FlyoutKind::Start, 22, 900, monitors),
        (-1860, 900, -1800, 940)
    );
    // Unknown owner falls back to the flyout monitor's dock.
    assert_eq!(
        select_anchor_for_owner(&anchors, FlyoutKind::Start, 0, 900, monitors),
        (-1860, 900, -1800, 940)
    );
    // A stale owner without a valid rect also falls back to the monitor.
    assert_eq!(
        select_anchor_for_owner(&anchors, FlyoutKind::Start, 33, 900, monitors),
        (-1860, 900, -1800, 940)
    );
}

#[test]
fn windows_key_start_picks_the_dock_on_the_start_windows_monitor() {
    // No dock pressed (Windows key): `dock_hwnd == 0`. The anchor must come
    // from the monitor where the Start window opened, not the first-inserted
    // (primary) dock. The old `select_anchor_for(hwnd == 0)` returned the
    // primary dock here.
    let anchors = [
        (11, FlyoutKind::Start, (100, 900, 160, 940)), // primary (inserted first)
        (22, FlyoutKind::Start, (-1860, 900, -1800, 940)), // left secondary dock
        (33, FlyoutKind::Start, (0, 0, 0, 0)),         // hidden Start button
    ];
    let monitors = |hwnd: usize| match hwnd {
        11 => 1,
        22 | 33 => 2,
        900 => 2, // the Start window opened on monitor 2
        _ => 0,
    };
    assert_eq!(
        select_start_owner_for(&anchors, 0, monitors),
        (11, (100, 900, 160, 940)),
        "an unknown Start window keeps the deterministic first-valid dock"
    );
    assert_eq!(
        select_start_owner_for(&anchors, 900, monitors),
        (22, (-1860, 900, -1800, 940))
    );
    // Only when the Start window's monitor hosts no dock does the first valid
    // dock win; a hidden rect is never selected.
    let monitors_other = |hwnd: usize| match hwnd {
        11 => 1,
        22 => 2,
        900 => 3,
        _ => 0,
    };
    assert_eq!(
        select_start_owner_for(&anchors, 900, monitors_other),
        (11, (100, 900, 160, 940))
    );
    assert_eq!(
        select_anchor_for(&anchors, FlyoutKind::Start, 900, monitors),
        (-1860, 900, -1800, 940)
    );
}

#[test]
fn win_key_preposition_picks_the_dock_on_the_snapshotted_monitor() {
    // The Win-key hook snapshots the foreground monitor at keydown and must
    // anchor to that monitor's dock, never the first-inserted (primary) one.
    let anchors = [
        (11, FlyoutKind::Start, (100, 900, 160, 940)),
        (22, FlyoutKind::Start, (-1860, 900, -1800, 940)),
        (33, FlyoutKind::Start, (0, 0, 0, 0)),
        (22, FlyoutKind::Search, (-700, 900, -640, 940)),
    ];
    let monitors = |hwnd: usize| match hwnd {
        11 => 1,
        22 | 33 => 2,
        _ => 0,
    };
    assert_eq!(
        select_anchor_for_monitor_handle(&anchors, FlyoutKind::Start, 2, monitors),
        (-1860, 900, -1800, 940)
    );
    assert_eq!(
        select_anchor_for_monitor_handle(&anchors, FlyoutKind::Start, 1, monitors),
        (100, 900, 160, 940)
    );
    // Unknown monitor handle keeps the deterministic first-valid dock.
    assert_eq!(
        select_anchor_for_monitor_handle(&anchors, FlyoutKind::Start, 0, monitors),
        (100, 900, 160, 940)
    );
    // A monitor without a dock falls back the same way; hidden rects never win.
    assert_eq!(
        select_anchor_for_monitor_handle(&anchors, FlyoutKind::Start, 9, monitors),
        (100, 900, 160, 940)
    );
    // Kind-scoped: the Search rect on monitor 2 is not a Start anchor.
    assert_eq!(
        select_anchor_for_monitor_handle(&anchors, FlyoutKind::Search, 2, monitors),
        (-700, 900, -640, 940)
    );
}

#[test]
fn resting_start_anchor_matches_the_painted_cell_not_a_magnified_one() {
    use crate::dock::layout::centered_shell_rect;
    use crate::dock::shell_buttons::is_shell_button_visible;
    use crate::dock::sync::shell_button_screen_anchor_in;
    let settings = DockSettings::default();
    assert!(is_shell_button_visible(&settings, ShellButton::Start));
    assert!(!is_shell_button_visible(
        &settings,
        ShellButton::NotificationCenter
    ));
    let mut enabled_nc = settings.clone();
    enabled_nc.show_notification_center_button = true;
    assert!(is_shell_button_visible(
        &enabled_nc,
        ShellButton::NotificationCenter
    ));
    let base = settings.size_profile().cell;
    let center = 60.0;
    // The resting cell is exactly what `shell_button_anchor_dips` returns
    // (`rest_pill_geometry_at` + `rest_scroll_metrics`, cell = painted width).
    let resting = centered_shell_rect(center, base, 960.0, 1024.0);
    for dpi in [96.0, 120.0, 144.0, 168.0] {
        for window in [(0, 900, 800, 1080), (-1920, 0, -1120, 1080)] {
            let painted = shell_button_screen_anchor_in(window, Some(resting), dpi);
            // Press-time and registry rects are built by the same helper, so
            // they agree bit for bit (no repeated repositioning).
            assert_eq!(
                shell_button_screen_anchor_in(
                    window,
                    Some(centered_shell_rect(center, base, 960.0, 1024.0)),
                    dpi
                ),
                painted
            );
            // The old live path used the magnified (>= 1x) cell. That rect is
            // wider than the painted one and must never be the press anchor.
            let magnified = centered_shell_rect(center, base * 1.25, 960.0, 1024.0);
            assert!(
                shell_button_screen_anchor_in(window, Some(magnified), dpi).2
                    - shell_button_screen_anchor_in(window, Some(magnified), dpi).0
                    > painted.2 - painted.0
            );
            // The magnified rect also lifts the top edge onto the icon band.
            let lifted = centered_shell_rect(center, base * 1.25, 930.0, 1024.0);
            assert!(
                shell_button_screen_anchor_in(window, Some(lifted), dpi).1
                    < shell_button_screen_anchor_in(window, Some(resting), dpi).1
            );
            let left_inset = f64::from(base) * 0.5 * f64::from(dpi);
            let expected_left = (f64::from(window.0) + f64::from(center) * f64::from(dpi)
                - left_inset)
                .round() as i32;
            assert_eq!(painted.0, expected_left);
        }
    }
    // A hidden button never produces a fake anchor.
    assert_eq!(
        shell_button_screen_anchor_in((0, 0, 800, 1080), None, 1.0),
        (0, 0, 0, 0)
    );
}

#[test]
fn flyout_message_codes_are_distinct_and_round_trip() {
    let mut codes = std::collections::HashSet::new();
    for kind in [
        FlyoutKind::Start,
        FlyoutKind::Search,
        FlyoutKind::ControlCenter,
    ] {
        let code = flyout_code(kind);
        assert!(codes.insert(code), "duplicate flyout code for {kind:?}");
        assert_eq!(flyout_kind_from_code(code), kind);
    }
    // Unknown codes default to Start instead of dispatching a wrong flyout.
    assert_eq!(flyout_kind_from_code(usize::MAX), FlyoutKind::Start);
}

#[test]
fn every_shell_flyout_open_path_posts_the_anchor_request() {
    // Source-level assertion: opening Search/CC must only post the message;
    // the anchor lookup and worker spawn belong to the UI-thread handler.
    let dock_src = concat!(
        include_str!("atmosphere_motif_test.rs"),
        include_str!("alt_tab_3d/trace.rs"),
        include_str!("dcomp/chips/ghost.rs"),
        include_str!("dcomp/counters.rs"),
        include_str!("drag_input.rs"),
        include_str!("input_trace.rs"),
        include_str!("widget_drag_ghost.rs"),
        include_str!("widget_transfer.rs"),
        include_str!("window_move.rs"),
        include_str!("alt_tab_3d/cache.rs"),
        include_str!("alt_tab_3d/accessible.rs"),
        include_str!("alt_tab_3d/capture.rs"),
        include_str!("alt_tab_3d/layout.rs"),
        include_str!("alt_tab_3d/mod.rs"),
        include_str!("alt_tab_3d/scene.rs"),
        include_str!("metrics.rs"),
        include_str!("badge_motion.rs"),
        include_str!("app_volume.rs"),
        include_str!("clipboard_history.rs"),
        include_str!("stacks.rs"),
        include_str!("monitors.rs"),
        include_str!("shell_buttons.rs"),
        include_str!("state.rs"),
        include_str!("slots.rs"),
        include_str!("visual.rs"),
        include_str!("autohide.rs"),
        include_str!("drag_physics.rs"),
        include_str!("reflow.rs"),
        include_str!("edit_mode.rs"),
        include_str!("external_drop.rs"),
        include_str!("drag_hover.rs"),
        include_str!("edit_mode/chrome.rs"),
        include_str!("effects.rs"),
        include_str!("sync.rs"),
        include_str!("sync/frame.rs"),
        include_str!("sync/geometry.rs"),
        include_str!("sync/helpers.rs"),
        include_str!("sync/icon_styles.rs"),
        include_str!("sync/icons.rs"),
        include_str!("sync/settings.rs"),
        include_str!("sync/visuals.rs"),
        include_str!("ui_font.rs"),
        include_str!("vsync.rs"),
        include_str!("wake_scheduler.rs"),
        include_str!("flyouts.rs"),
        include_str!("genie.rs"),
        include_str!("genie/gpu.rs"),
        include_str!("messages.rs"),
        include_str!("messages/helpers.rs"),
        include_str!("messages/hooks.rs"),
        include_str!("messages/input.rs"),
        include_str!("messages/session.rs"),
        include_str!("messages/wndproc.rs"),
        include_str!("run.rs"),
        include_str!("screen_time.rs"),
        include_str!("dcomp.rs"),
        include_str!("dcomp/recovery.rs"),
        include_str!("dcomp/live_card.rs"),
        include_str!("dcomp/system_paint.rs"),
        include_str!("dcomp/ink.rs"),
        include_str!("dcomp/card_paint.rs"),
        include_str!("dynamic_island/card_kit.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("dcomp/chips/geometry.rs"),
        include_str!("dcomp/chips/helpers.rs"),
        include_str!("dcomp/chips/paint.rs"),
        include_str!("dcomp/chips/clock_styles.rs"),
        include_str!("dcomp/chips/media_styles.rs"),
        include_str!("dcomp/chips/net_speed.rs"),
        include_str!("dcomp/chips/chip_marks.rs"),
        include_str!("dcomp/chips/opencode.rs"),
        include_str!("dcomp/chips/power_mode_styles.rs"),
        include_str!("dcomp/chips/resources.rs"),
        include_str!("dcomp/chips/screen_time.rs"),
        include_str!("dcomp/chips/squeeze.rs"),
        include_str!("dcomp/chips/weather.rs"),
        include_str!("dcomp/chips/wireless_battery.rs"),
        include_str!("dcomp/chips/text.rs"),
        include_str!("dcomp/chips/productivity.rs"),
        include_str!("dynamic_island.rs"),
        include_str!("dynamic_island/input/actions.rs"),
        include_str!("dynamic_island/input/helpers.rs"),
        include_str!("dynamic_island/input/keyboard.rs"),
        include_str!("dynamic_island/input/pointer.rs"),
        include_str!("dynamic_island/input/system.rs"),
        include_str!("dynamic_island/tooltip.rs"),
        include_str!("clipboard_history.rs"),
        include_str!("layout.rs"),
        include_str!("lifecycle.rs"),
        include_str!("layout/geometry.rs"),
        include_str!("layout/helpers.rs"),
        include_str!("layout/policy.rs"),
        include_str!("layout/sizing.rs"),
        include_str!("preview.rs"),
        include_str!("show_desktop.rs"),
        include_str!("tray.rs"),
        include_str!("worker_queue.rs"),
        include_str!("dcomp/chips.rs"),
        include_str!("dcomp/glass.rs"),
        include_str!("dcomp/model.rs"),
        include_str!("dcomp/surfaces.rs"),
        include_str!("dcomp/text.rs"),
        include_str!("dynamic_island/accessible.rs"),
        include_str!("dynamic_island/atmosphere.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere.rs"),
        include_str!("dynamic_island/detail_model.rs"),
        include_str!("dynamic_island/geometry.rs"),
        include_str!("dynamic_island/input.rs"),
        include_str!("dynamic_island/model.rs"),
        include_str!("dynamic_island/render.rs"),
        include_str!("dynamic_island/strip.rs"),
        include_str!("dynamic_island/suspension.rs"),
        include_str!("mod.rs"),
    );
    let main_src = include_str!("../lib.rs");
    for needle in [
        "self.request_flyout_anchor(FlyoutKind::Search);",
        "state.request_flyout_anchor(FlyoutKind::Search);",
        "self.request_flyout_anchor(FlyoutKind::ControlCenter);",
        "crate::on_shell_flyout_opened(kind, lparam as usize);",
    ] {
        assert!(dock_src.contains(needle), "dock must contain {needle:?}");
    }
    assert!(main_src.contains("dock::shell_button_anchor_for(owner_hwnd, kind)"));
    assert!(main_src.contains("reposition_flyout(kind, anchor, hwnd)"));
    // Start's opened hook must resolve from the dock that was clicked, not
    // solely from the Start window's monitor.
    assert!(main_src.contains("on_opened(|hwnd, dock_hwnd|"));
    assert!(main_src.contains("dock::start_button_anchor_for_dock(hwnd, dock_hwnd)"));
}

#[test]
fn start_toggle_debounces_rapid_double_clicks() {
    let now = Instant::now();
    assert!(start_toggle_allowed(None, now));
    assert!(!start_toggle_allowed(
        Some(now - Duration::from_millis(100)),
        now
    ));
    assert!(start_toggle_allowed(
        Some(now - Duration::from_millis(301)),
        now
    ));
    assert!(!start_toggle_allowed(
        Some(now + Duration::from_millis(50)),
        now
    ));
}

#[test]
fn start_foreground_is_not_a_focus_restore_target() {
    // Foreground is the Start flyout or our own dock: keep the prior app.
    assert_eq!(restore_target_for_press(0, 0, 10), 0);
    assert_eq!(restore_target_for_press(99, 99, 10), 0);
    assert_eq!(restore_target_for_press(10, 99, 10), 0);
    // A real app is remembered as the restore target.
    assert_eq!(restore_target_for_press(42, 99, 10), 42);
}

#[test]
fn negative_x_secondary_monitor_positions_correctly() {
    let settings = DockSettings::default();
    let left_monitor = MonitorInfo {
        handle: 2,
        device_name: r"\\.\DISPLAY2".to_owned(),
        stable_id: None,
        left: -2560,
        top: 0,
        right: 0,
        bottom: 1440,
        dpi_scale: 1.0,
        is_primary: false,
    };
    let (x, y, w, h) = compute_window_rect(&settings, 8, left_monitor.clone());
    assert!(
        x < 0,
        "dock on left monitor must keep negative X (Issue #95)"
    );
    assert!(x >= left_monitor.left && x + w <= left_monitor.right);
    assert_eq!(y + h, left_monitor.bottom);
}

#[test]
fn mixed_dpi_monitor_scales_window_bounds() {
    let settings = DockSettings::default();
    let hidpi = MonitorInfo {
        handle: 1,
        device_name: r"\\.\DISPLAY1".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 3840,
        bottom: 2160,
        dpi_scale: 1.5,
        is_primary: true,
    };
    let (x, y, w, h) = compute_window_rect(&settings, 6, hidpi);
    assert!(w > 0 && w <= 3840);
    assert!(h > 0 && y + h == 2160);
    assert_eq!(x, (3840 - w) / 2);
}

#[test]
fn side_dock_gaps_change_the_available_window_geometry() {
    let settings = DockSettings {
        edge: DockEdge::Left,
        dock_custom_width_dips: Some(200.0),
        ..Default::default()
    };
    let monitor = MonitorInfo {
        handle: 2,
        device_name: r"\\.\DISPLAY2".to_owned(),
        stable_id: None,
        left: -1600,
        top: -100,
        right: 0,
        bottom: 900,
        dpi_scale: 1.5,
        is_primary: false,
    };
    let base = compute_window_rect(&settings, 8, monitor.clone());
    let with_gaps = compute_window_rect_with(
        &settings,
        8,
        &monitor,
        &EffectiveMetrics {
            top_gap_dips: Some(40),
            bottom_gap_dips: Some(20),
            ..Default::default()
        },
    );

    assert!(with_gaps.1 > base.1);
    assert_eq!(with_gaps.3, base.3);
    assert!(with_gaps.1 >= monitor.top);
    assert!(with_gaps.1 + with_gaps.3 <= monitor.bottom);
}

#[test]
fn full_height_side_dock_respects_top_and_bottom_gaps() {
    let settings = DockSettings {
        edge: DockEdge::Left,
        dock_shell_style: opentaskbar_core::settings::DockShellStyle::FullWidthBar,
        ..Default::default()
    };
    let monitor = MonitorInfo {
        handle: 2,
        device_name: r"\\.\DISPLAY2".to_owned(),
        stable_id: None,
        left: -1600,
        top: -100,
        right: 0,
        bottom: 900,
        dpi_scale: 1.5,
        is_primary: false,
    };
    let rect = compute_window_rect_with(
        &settings,
        8,
        &monitor,
        &EffectiveMetrics {
            top_gap_dips: Some(40),
            bottom_gap_dips: Some(20),
            ..Default::default()
        },
    );

    assert!(rect.1 >= monitor.top + 60);
    assert!(rect.1 + rect.3 <= monitor.bottom - 30);
    assert!(rect.3 < monitor.height());
}

#[test]
fn full_width_modes_span_the_signed_monitor_bounds() {
    let monitor = MonitorInfo {
        handle: 2,
        device_name: r"\\.\DISPLAY2".to_owned(),
        stable_id: None,
        left: -1920,
        top: -120,
        right: 0,
        bottom: 960,
        dpi_scale: 1.5,
        is_primary: false,
    };
    let legacy = DockSettings {
        dock_width_mode: DockWidthMode::Fill,
        dock_custom_width_dips: Some(280.0),
        ..Default::default()
    };
    let legacy_rect = compute_window_rect(&legacy, 8, monitor.clone());

    let themed = DockSettings {
        dock_shell_style: opentaskbar_core::settings::DockShellStyle::FullWidthBar,
        ..Default::default()
    };
    let themed_rect = compute_window_rect(&themed, 8, monitor.clone());

    for (x, y, width, height) in [legacy_rect, themed_rect] {
        assert_eq!(x, monitor.left);
        assert_eq!(width, monitor.width());
        assert_eq!(y + height, monitor.bottom);
    }
}

#[test]
fn build_slots_preserves_unified_user_order() {
    let pins = vec![
        PinnedApp {
            name: "Alpha".into(),
            launch_path: r"C:\Alpha.lnk".into(),
            target_exe: Some(r"C:\Alpha.exe".into()),
            aumid: None,
            icon_source: r"C:\Alpha.exe".into(),
        },
        PinnedApp {
            name: "Beta".into(),
            launch_path: r"C:\Beta.lnk".into(),
            target_exe: Some(r"C:\Beta.exe".into()),
            aumid: None,
            icon_source: r"C:\Beta.exe".into(),
        },
    ];
    let running = vec![RunningWindow {
        hwnd: 100,
        pid: 42,
        title: "Gamma Window".into(),
        exe_path: r"C:\Gamma.exe".into(),
        is_foreground: true,
        aumid: "".into(),
    }];
    let initial = build_slots(&pins, &running, &[]);
    assert_eq!(initial.len(), 3);
    // Simulate user dragging unpinned Gamma between Alpha and Beta.
    let reordered = vec![initial[0].clone(), initial[2].clone(), initial[1].clone()];
    let after_poll = build_slots(&pins, &running, &reordered);
    assert_eq!(after_poll[0].label, "Alpha");
    assert_eq!(after_poll[1].label, "Gamma");
    assert_eq!(after_poll[2].label, "Beta");
}

#[test]
fn foreground_switch_does_not_trigger_strip_reflow() {
    let running = [RunningWindow {
        hwnd: 100,
        pid: 42,
        title: "Alpha Window".into(),
        exe_path: r"C:\Alpha.exe".into(),
        aumid: "".into(),
        is_foreground: false,
    }];
    let current = build_slots(&[], &running, &[]);
    let mut next = current.clone();
    next[0].is_foreground = true;

    assert!(!sync::slot_layout_changed(&next, &current));
}

#[test]
fn background_pin_is_independent_of_the_application_pin() {
    let path = r"C:\Apps\Steam.exe";
    let other = r"C:\Apps\Normal.exe".to_owned();
    let mut settings = DockSettings {
        user_pinned_apps: vec![path.to_lowercase(), other.clone()],
        pin_order: Some(vec![other.clone(), path.to_lowercase()]),
        ..DockSettings::default()
    };
    update_background_pin(&mut settings, path, true);
    update_background_pin(&mut settings, &path.to_lowercase(), true);
    assert_eq!(settings.user_pinned_background_apps, [path]);
    assert_eq!(
        settings.user_pinned_apps,
        [path.to_lowercase(), other.clone()]
    );
    assert_eq!(
        settings.pin_order.as_deref(),
        Some(&[other, path.to_lowercase()][..])
    );

    update_background_pin(&mut settings, &path.to_lowercase(), false);
    assert_eq!(
        settings.user_pinned_background_apps,
        [] as [std::string::String; 0]
    );
    assert_eq!(settings.user_unpinned_apps, [] as [std::string::String; 0]);
}

#[test]
fn compact_pins_fit_before_the_background_button_and_overflow_on_narrow_monitors() {
    let mut settings = DockSettings {
        user_pinned_background_apps: (0..12).map(|index| format!("app{index}")).collect(),
        ..DockSettings::default()
    };
    let base = layout::size_profile(&settings).cell;
    let cell = tray_pin_cell(base);
    assert!(cell < base);
    let count = visible_tray_pin_count(&settings, 3, 570.0);
    assert!(count > 0 && count < settings.user_pinned_background_apps.len());
    assert_eq!(visible_tray_pin_count(&settings, 3, 1920.0), 12);
    assert!(visible_tray_pin_count(&settings, 80, 900.0) > 0);
    let tray = (500.0, 20.0, 500.0 + base, 70.0);
    let gap = widget_gap(&settings);
    let last = tray_pin_rect(tray, cell, gap, count, count - 1);
    assert_eq!(last.2, tray.0 - gap);
    let first = tray_pin_rect(tray, cell, gap, count, 0);
    assert!((first.0 - (tray.0 - gap - count as f32 * cell)).abs() < 0.01);
    settings.show_tray_button = false;
    assert_eq!(visible_tray_pin_count(&settings, 3, 1920.0), 0);
    // Pins that live only in the tray menu are never drawn beside the tray,
    // even on a wide monitor with the tray button visible.
    settings.show_tray_button = true;
    settings
        .extra
        .insert("TrayPinsInFlyoutOnly".into(), serde_json::json!(true));
    assert_eq!(visible_tray_pin_count(&settings, 3, 1920.0), 0);
}

#[test]
fn tray_pin_visuals_go_stale_when_a_pin_is_removed_or_added_on_reload() {
    // Regression for the tray-pin removal crash: the live visuals keep the old
    // count across a reload, so removing a pin must read as stale (triggering
    // a rebuild that prunes them) instead of walking off the pinned list.
    let mut settings = DockSettings {
        user_pinned_background_apps: vec!["a.exe".to_owned(), "b.exe".to_owned()],
        ..DockSettings::default()
    };
    assert!(!tray_pin_visual_count_stale(2, &settings, 3, 1920.0));

    settings.user_pinned_background_apps.pop();
    assert!(tray_pin_visual_count_stale(2, &settings, 3, 1920.0));
    assert!(!tray_pin_visual_count_stale(1, &settings, 3, 1920.0));

    settings
        .user_pinned_background_apps
        .push("c.exe".to_owned());
    assert!(tray_pin_visual_count_stale(1, &settings, 3, 1920.0));
    assert!(!tray_pin_visual_count_stale(2, &settings, 3, 1920.0));

    // Hiding the tray button drops the visible count to zero.
    settings.show_tray_button = false;
    assert!(tray_pin_visual_count_stale(2, &settings, 3, 1920.0));
    assert!(!tray_pin_visual_count_stale(0, &settings, 3, 1920.0));

    // A narrower monitor budget shrinks the visible count the same way.
    settings.show_tray_button = true;
    settings.user_pinned_background_apps = (0..12).map(|index| format!("app{index}")).collect();
    let wide = visible_tray_pin_count(&settings, 3, 1920.0);
    assert_eq!(wide, 12);
    assert!(tray_pin_visual_count_stale(wide, &settings, 3, 570.0));
}

#[test]
fn closing_slot_waits_for_the_last_window_and_cancels_if_the_app_reopens() {
    let mut windows = vec![RunningWindow {
        hwnd: 100,
        pid: 42,
        title: "First".into(),
        exe_path: r"C:\Apps\Running.exe".into(),
        is_foreground: true,
        aumid: "".into(),
    }];
    windows.push(RunningWindow {
        hwnd: 101,
        title: "Second".into(),
        ..windows[0].clone()
    });
    let previous = build_slots(&[], &windows, &[]);
    let now = Instant::now();
    let mut next = build_slots(&[], &windows[1..], &previous);
    keep_closing_slots(&previous, &mut next, now, |hwnd| hwnd == 101);
    assert!(next[0].close_started.is_none());

    let mut closing = build_slots(&[], &[], &next);
    keep_closing_slots(&next, &mut closing, now, |_| false);
    assert!(closing[0].is_exiting());
    assert_eq!(closing[0].windows.len(), 0);
    assert!(closing[0].layout_fraction(now + CLOSE_DURATION / 2) < 0.5);
    assert_eq!(closing[0].layout_fraction(now + CLOSE_DURATION), 0.0);

    let mut reopened = build_slots(&[], &windows, &closing);
    keep_closing_slots(&closing, &mut reopened, now, |_| false);
    assert!(!reopened[0].is_exiting());
    let mut expired = Vec::new();
    keep_closing_slots(&closing, &mut expired, now + CLOSE_DURATION, |_| false);
    assert_eq!(expired.len(), 0);
    assert!(closing[0].exit_finished(now + CLOSE_DURATION));
    assert!(closing[0].is_exiting());
    let settings = DockSettings {
        animations_enabled: true,
        ..Default::default()
    };
    let startup = build_slot_list(&[], &windows, None, &settings);
    assert!(startup[0].open_started.is_none());
    let later = build_slots_for(&[], &windows, &expired, &settings);
    assert!(later[0].open_started.is_some());
    assert_eq!(later[0].indicator_presence, 0.0);

    let pin = PinnedApp {
        name: "Running".into(),
        launch_path: windows[0].exe_path.to_string(),
        target_exe: Some(windows[0].exe_path.to_string()),
        aumid: None,
        icon_source: windows[0].exe_path.to_string(),
    };
    let pins = [pin];
    let previous = build_slots(&pins, &windows, &[]);
    let mut pinned = build_slots(&pins, &[], &previous);
    keep_closing_slots(&previous, &mut pinned, now, |_| false);
    assert_eq!(pinned[0].close_started, Some(now));
    assert!(!pinned[0].is_exiting());
    assert_eq!(pinned[0].layout_fraction(now + CLOSE_DURATION / 2), 1.0);
}

#[test]
fn scroll_metrics_prevent_apps_and_widgets_overlap_and_clamp_edge_indicators() {
    // Natural-width dock (`vp_w = shell_w + apps_w + right_w + 28.0`): never triggers false scrollbars.
    let shell_w = 200.0;
    let natural = compute_scroll_metrics(
        150.0,
        150.0 + shell_w + 260.0 + 320.0 + 28.0,
        260.0,
        320.0,
        shell_w,
        0.0,
        DockContentAlignment::Center,
    );
    assert_eq!(natural.max_scroll, 0.0);
    assert!(!natural.can_scroll_left);
    assert!(!natural.can_scroll_right);
    assert_eq!(natural.shell_start_x, 164.0);
    assert_eq!(natural.apps_start_x, natural.shell_start_x + shell_w);
    assert_eq!(
        natural.right_anchor_x,
        150.0 + shell_w + 260.0 + 320.0 + 28.0 - 14.0
    );

    // Overflowing dock (e.g. many apps + many widgets): zero overlap and accurate chevrons.
    let start = compute_scroll_metrics(
        150.0,
        750.0,
        420.0,
        620.0,
        shell_w,
        0.0,
        DockContentAlignment::Center,
    );
    assert!(start.max_scroll > 600.0);
    assert!(!start.can_scroll_left);
    assert!(start.can_scroll_right);
    let apps_end = start.apps_start_x + 420.0;
    let widgets_left = start.right_anchor_x - 620.0;
    assert!(
        widgets_left >= apps_end - 0.01,
        "widgets ({widgets_left}) must never overlap apps ({apps_end})"
    );

    let mid = compute_scroll_metrics(
        150.0,
        750.0,
        420.0,
        620.0,
        shell_w,
        start.max_scroll * 0.5,
        DockContentAlignment::Center,
    );
    assert!(mid.can_scroll_left);
    assert!(mid.can_scroll_right);
    assert!(mid.shell_start_x < start.shell_start_x);
    assert_eq!(mid.apps_start_x, mid.shell_start_x + shell_w);

    let end = compute_scroll_metrics(
        150.0,
        750.0,
        420.0,
        620.0,
        shell_w,
        start.max_scroll + 200.0,
        DockContentAlignment::Center,
    );
    assert!((end.offset - start.max_scroll).abs() < 0.01);
    assert!(end.shell_start_x < end.vp_left);
    assert!(end.can_scroll_left);
    assert!(!end.can_scroll_right);
    assert!((end.right_anchor_x - 736.0).abs() < 0.01);
}

/// Pure geometry probe: an auto-width dock with a fixed number of slots.
/// Mirrors `live_pill_geometry` + `scroll_metrics_for_pill` without a HWND.
fn spacing_case(padding: i32) -> (f32, f32, f32, f32, f32) {
    let settings = DockSettings {
        dock_icon_padding: padding,
        ..DockSettings::default()
    };
    let base = layout::size_profile(&settings).cell;
    let shell_w = shell_lead_width(&settings);
    let apps_w = section_width(base, slot_gap(&settings), 4);
    let trail_w = base_trail_width(&settings);
    let pill_w = pill_width_for_content(content_strip_width(shell_w, apps_w, trail_w, 0.0));
    let pill_left = 12.0; // (window width - pill width) / 2 at rest
    let (vp_left, vp_right) = pill_viewport(pill_left, pill_w);
    let sm = compute_scroll_metrics(
        vp_left,
        vp_right,
        apps_w,
        trail_w,
        shell_w,
        0.0,
        settings.content_alignment,
    );
    assert!(
        !sm.can_scroll_right && sm.max_scroll == 0.0,
        "a resting dock must never report overflow"
    );
    let start_center = sm.shell_start_x + base * 0.5;
    let anchor = centered_shell_rect(start_center, base, 960.0, 1004.0);
    (
        sm.shell_start_x,
        sm.apps_start_x + base * 0.5,
        (anchor.0 + anchor.2) * 0.5,
        base + slot_gap(&settings),
        sm.right_anchor_x,
    )
}

#[test]
fn spacing_does_not_shift_start_and_is_counted_once() {
    // Numeric example (Compact, 4 apps): padding 0 -> Start x = 27 DIP,
    // first slot center = 185 DIP; padding 12 -> Start x = 27 DIP,
    // first slot center = 209 DIP (2 shell gaps grew by 12 each).
    let (start0, first0, anchor0, stride0, trail0) = spacing_case(0);
    let (start12, first12, anchor12, stride12, trail12) = spacing_case(12);
    assert_eq!(start0, 27.0);
    assert_eq!(first0, 185.0);
    assert_eq!(start12, start0, "spacing must never drag Start left");
    assert_eq!(
        anchor12, anchor0,
        "Start anchor tracks the fixed shell cell"
    );
    assert_eq!(anchor0, start0 + 19.0);
    assert_eq!(stride12 - stride0, 12.0, "padding counted once, not twice");
    assert_eq!(first12 - first0, 24.0, "two shell gaps, each +12 DIP");
    assert_eq!(trail12 - trail0, 84.0, "apps/shell/trail each grow once");
}

#[test]
fn widgets_sit_inline_after_apps_and_before_trail_group() {
    let mut settings = DockSettings::default();
    settings.set_widget_enabled("clock", true);
    settings.set_widget_enabled("audio", true);
    settings.show_tray_button = true;
    settings.show_recycle_bin = true;

    let base = layout::size_profile(&settings).cell;
    let shell_w = shell_section_width(&settings);
    let apps_w = 3.0 * base + 2.0 * slot_gap(&settings);
    let widgets_w = widgets_strip_width(&settings, true);
    let trail_w = base_trail_width(&settings);

    assert!(widgets_w > 0.0);
    assert!(trail_w > 0.0);

    let sm = compute_scroll_metrics(
        100.0,
        100.0 + shell_w + apps_w + widgets_w + trail_w + 28.0,
        apps_w + widgets_w,
        trail_w,
        shell_w,
        0.0,
        DockContentAlignment::Center,
    );
    let first_widget_x = sm.apps_start_x + apps_w + 8.0;
    let last_widget_right = sm.apps_start_x + apps_w + widgets_w - widget_gap(&settings);
    let trail_left = sm.right_anchor_x - trail_w;
    assert!(first_widget_x > sm.apps_start_x + apps_w);
    assert!(
        last_widget_right < trail_left,
        "widgets end ({last_widget_right}) must stay left of trail group ({trail_left})"
    );
}

#[test]
fn wheel_route_payload_encodes_delta_axis_and_point() {
    // Mirrors what mouse_wheel_hook posts and WM_APP_WHEEL_ROUTE decodes.
    let delta: i16 = 240;
    let horizontal = true;
    let payload = ((delta as u16 as usize) << 1) | usize::from(horizontal);
    assert_eq!((payload >> 1) as u32 as i16, delta);
    assert_eq!((payload & 1) != 0, horizontal);
    let point = layout::pack_cursor_point(120, -40);
    assert_eq!(layout::unpack_cursor_point(point), (120, -40));
}

#[test]
fn wndproc_guard_is_scoped_per_hwnd() {
    let first = DockWndProcGuard::try_enter(11).expect("first dock");
    let second = DockWndProcGuard::try_enter(22).expect("second dock is not blocked");
    assert!(DockWndProcGuard::try_enter(11).is_none());
    drop(first);
    assert!(DockWndProcGuard::try_enter(11).is_some());
    assert!(DockWndProcGuard::try_enter(22).is_none());
    drop(second);
    assert!(DockWndProcGuard::try_enter(22).is_some());
}

#[test]
fn vsync_dropped_during_reentry_is_marked_and_cleared_once() {
    let hwnd = 0xDEAD_BEEFusize;
    assert!(!take_vsync_dropped(hwnd));
    mark_vsync_dropped(hwnd);
    mark_vsync_dropped(hwnd);
    assert!(take_vsync_dropped(hwnd));
    assert!(!take_vsync_dropped(hwnd));
}

#[test]
fn async_snapshot_and_widget_refresh_throttles_come_from_one_policy() {
    // The dock host consumes the layout policy; keep the budget constants
    // below the 800 ms poll tick so no hot path can starve a snapshot.
    assert!(layout::PERIODIC_WINDOW_SNAPSHOT_MAX_AGE <= Duration::from_millis(800));
    assert!(layout::WIDGET_REFRESH_MIN_INTERVAL >= Duration::from_millis(8));
    let now = Instant::now();
    assert!(layout::widget_refresh_due(None, now));
}

#[test]
fn window_creation_follow_up_stays_bounded_and_faster_than_the_poll() {
    // The creation chain is the only path that reaches snapshots before the
    // 800 ms poll; each step must stay well inside the 100 ms first-window
    // target or the UWP settle window, and the chain must always end.
    let delays = layout::WINDOW_CREATION_FOLLOW_UP_DELAYS;
    assert!(delays[0] <= Duration::from_millis(50));
    assert!(delays[0] < Duration::from_millis(750));
    assert!(delays.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(layout::creation_follow_up_delay(delays.len()), None);
    assert_eq!(TIMER_WINDOW_CREATION, 15);
}

#[test]
fn dock_timer_ids_are_unique() {
    use std::collections::HashSet;
    let ids = [
        TIMER_PREVIEW_SHOW,
        TIMER_PREVIEW_HIDE,
        TIMER_WIDGETS,
        TIMER_PREVIEW_WATCH,
        TIMER_SCHEDULER,
        TIMER_WIDGET_ANIM,
        TIMER_REVEALED_GUARD,
        TIMER_HOVER_INTENT,
        TIMER_HIDE_DELAY,
        TIMER_HOTKEY_CAPTURE,
        TIMER_DRAG_MERGE,
        TIMER_SIZE_SETTLE,
        TIMER_WINDOW_CREATION,
        TIMER_FULLSCREEN_RECHECK,
        TIMER_EDIT_HOLD,
        TIMER_MOTION_SETTLE,
        TIMER_GRAPHICS_RECOVERY,
        TIMER_DRAG_HOVER,
        TIMER_APP_VOLUME_TIP,
        TIMER_GLASS_LOOK,
    ];
    assert_eq!(
        ids.len(),
        ids.iter().copied().collect::<HashSet<_>>().len(),
        "dock timer IDs must be unique; a duplicate makes one WM_TIMER arm dead and \
         lets one feature's KillTimer stop another"
    );
}

#[test]
fn aumid_grouping_merges_packaged_windows_but_keeps_shared_hosts_separate() {
    let packaged = RunningWindow {
        hwnd: 1,
        pid: 10,
        title: "App".into(),
        exe_path: r"C:\Apps\Contoso.exe".into(),
        is_foreground: false,
        aumid: "Contoso.App_1.0_x64__abc".into(),
    };
    let second = RunningWindow {
        hwnd: 2,
        pid: 11,
        title: "App 2".into(),
        exe_path: r"C:\Apps\Contoso.exe".into(),
        is_foreground: true,
        aumid: "Contoso.App_1.0_x64__abc".into(),
    };
    assert_eq!(
        running_group_key(&packaged, false),
        running_group_key(&second, false)
    );
    assert_ne!(
        running_group_key(&packaged, false),
        running_group_key(&packaged, true)
    );
    assert_eq!(
        running_group_key(&packaged, true),
        format!("exe:{}", packaged.exe_path.to_lowercase())
    );
    let slots = build_slots_for(&[], &[packaged, second], &[], &DockSettings::default());
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].windows.len(), 2);
    assert!(slots[0].is_foreground);
}

#[test]
fn explorer_windows_join_the_aumid_only_file_explorer_pin() {
    let Some(explorer) = crate::platform::pins::explorer_launch_target(
        r"shell:AppsFolder\Microsoft.Windows.Explorer",
    ) else {
        panic!("Explorer AppsFolder spec must resolve to explorer.exe");
    };
    let pin = PinnedApp {
        name: "File Explorer".into(),
        launch_path: r"C:\Pins\File Explorer.lnk".into(),
        target_exe: None,
        aumid: Some("Microsoft.Windows.Explorer".into()),
        icon_source: String::new(),
    };
    let window = RunningWindow {
        hwnd: 1,
        pid: 10,
        title: "Documents".into(),
        exe_path: explorer.to_uppercase().into(),
        is_foreground: false,
        aumid: "".into(),
    };
    let slots = build_slots_for(&[pin], &[window], &[], &DockSettings::default());
    assert_eq!(slots.len(), 1);
    assert!(slots[0].pinned);
    assert_eq!(slots[0].label, "File Explorer");
    assert_eq!(slots[0].windows.len(), 1);
}

#[test]
fn wm_close_path_restores_taskbar_and_quits() {
    // Source-level contract: the dock WM_CLOSE handler must restore Explorer's
    // taskbar and end the message loop, and the Exit menu must do the same.
    let src = concat!(
        include_str!("metrics.rs"),
        include_str!("stacks.rs"),
        include_str!("monitors.rs"),
        include_str!("shell_buttons.rs"),
        include_str!("state.rs"),
        include_str!("slots.rs"),
        include_str!("visual.rs"),
        include_str!("autohide.rs"),
        include_str!("drag_physics.rs"),
        include_str!("reflow.rs"),
        include_str!("edit_mode.rs"),
        include_str!("external_drop.rs"),
        include_str!("drag_hover.rs"),
        include_str!("edit_mode/chrome.rs"),
        include_str!("effects.rs"),
        include_str!("sync.rs"),
        include_str!("sync/frame.rs"),
        include_str!("sync/geometry.rs"),
        include_str!("sync/helpers.rs"),
        include_str!("sync/icon_styles.rs"),
        include_str!("sync/icons.rs"),
        include_str!("sync/settings.rs"),
        include_str!("sync/visuals.rs"),
        include_str!("vsync.rs"),
        include_str!("wake_scheduler.rs"),
        include_str!("flyouts.rs"),
        include_str!("messages.rs"),
        include_str!("messages/helpers.rs"),
        include_str!("messages/hooks.rs"),
        include_str!("messages/input.rs"),
        include_str!("messages/session.rs"),
        include_str!("messages/wndproc.rs"),
        include_str!("run.rs"),
        include_str!("dcomp.rs"),
        include_str!("dcomp/recovery.rs"),
        include_str!("dcomp/live_card.rs"),
        include_str!("dcomp/system_paint.rs"),
        include_str!("dcomp/ink.rs"),
        include_str!("dcomp/card_paint.rs"),
        include_str!("dynamic_island/card_kit.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("dcomp/chips/geometry.rs"),
        include_str!("dcomp/chips/helpers.rs"),
        include_str!("dcomp/chips/paint.rs"),
        include_str!("dcomp/chips/clock_styles.rs"),
        include_str!("dcomp/chips/media_styles.rs"),
        include_str!("dcomp/chips/net_speed.rs"),
        include_str!("dcomp/chips/chip_marks.rs"),
        include_str!("dcomp/chips/opencode.rs"),
        include_str!("dcomp/chips/power_mode_styles.rs"),
        include_str!("dcomp/chips/resources.rs"),
        include_str!("dcomp/chips/screen_time.rs"),
        include_str!("dcomp/chips/squeeze.rs"),
        include_str!("dcomp/chips/weather.rs"),
        include_str!("dcomp/chips/wireless_battery.rs"),
        include_str!("dcomp/chips/text.rs"),
        include_str!("dcomp/chips/productivity.rs"),
        include_str!("dynamic_island.rs"),
        include_str!("dynamic_island/input/actions.rs"),
        include_str!("dynamic_island/input/helpers.rs"),
        include_str!("dynamic_island/input/keyboard.rs"),
        include_str!("dynamic_island/input/pointer.rs"),
        include_str!("dynamic_island/input/system.rs"),
        include_str!("dynamic_island/tooltip.rs"),
        include_str!("layout.rs"),
        include_str!("layout/geometry.rs"),
        include_str!("layout/helpers.rs"),
        include_str!("layout/policy.rs"),
        include_str!("layout/sizing.rs"),
        include_str!("preview.rs"),
        include_str!("show_desktop.rs"),
        include_str!("tray.rs"),
        include_str!("dcomp/chips.rs"),
        include_str!("dcomp/glass.rs"),
        include_str!("dcomp/model.rs"),
        include_str!("dcomp/surfaces.rs"),
        include_str!("dcomp/text.rs"),
        include_str!("dynamic_island/atmosphere.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere.rs"),
        include_str!("dynamic_island/geometry.rs"),
        include_str!("dynamic_island/input.rs"),
        include_str!("dynamic_island/model.rs"),
        include_str!("dynamic_island/render.rs"),
        include_str!("dynamic_island/strip.rs"),
        include_str!("dynamic_island/suspension.rs"),
        include_str!("mod.rs"),
    );
    let close = src
        .find("if msg == WM_CLOSE {")
        .expect("dock must handle WM_CLOSE");
    let guard = src[close..]
        .find("DockWndProcGuard::try_enter")
        .expect("dock must handle shutdown before checking for reentrancy");
    let arm = &src[close..close + guard];
    assert!(arm.contains("dismiss_active_flyout()"));
    assert!(arm.contains("end_replacement_for_shutdown()"));
    assert!(arm.contains("PostQuitMessage(0)"));
    // The centralized helper must still be the real restore call, not a
    // renamed no-op.
    assert!(src.contains("pub(crate) fn end_replacement_for_shutdown()"));
    assert!(src.contains("opentaskbar_shell::taskbar::end_replacement();"));
    assert!(src.contains("ContextAction::Exit =>"));
}

#[test]
fn dock_run_releases_thread_com_and_d2d_caches_before_ole_uninitialize() {
    // Regression guard for 0xC000000D in ntdll!TpReleaseTimer during LdrShutdownProcess:
    // dock::run must tear down every UI-thread COM/WinRT/D2D/WARP thread-local before
    // OleUninitialize() and before main() invokes std::process::exit().
    let run_src = include_str!("run.rs");
    let drop_start = run_src
        .find("impl Drop for DockUiComGuard")
        .expect("dock::run must manage COM lifetime via DockUiComGuard");
    let drop_body = &run_src[drop_start..];
    let co_uninit = drop_body
        .find("OleUninitialize()")
        .expect("DockUiComGuard::drop must call OleUninitialize()");
    for required in [
        "ui::menu::finish_closing_menu()",
        "design::d2d::release_thread_resources()",
        "widgets::media_ext::release_audio_meter_cache()",
        "tracker::release_thread_resources()",
        "design::spatial_glass::release_thread_resources()",
        "design::spatial_glass::release_shared_resources()",
    ] {
        let pos = drop_body
            .find(required)
            .unwrap_or_else(|| panic!("DockUiComGuard::drop must call {required}"));
        assert!(
            pos < co_uninit,
            "{required} must run before OleUninitialize()"
        );
    }
}

#[test]
fn dock_hotkey_starts_keyboard_navigation_not_focus_mode_toggle() {
    let src = concat!(
        include_str!("metrics.rs"),
        include_str!("stacks.rs"),
        include_str!("monitors.rs"),
        include_str!("shell_buttons.rs"),
        include_str!("state.rs"),
        include_str!("slots.rs"),
        include_str!("visual.rs"),
        include_str!("autohide.rs"),
        include_str!("drag_physics.rs"),
        include_str!("reflow.rs"),
        include_str!("edit_mode.rs"),
        include_str!("external_drop.rs"),
        include_str!("drag_hover.rs"),
        include_str!("edit_mode/chrome.rs"),
        include_str!("effects.rs"),
        include_str!("sync.rs"),
        include_str!("sync/frame.rs"),
        include_str!("sync/geometry.rs"),
        include_str!("sync/helpers.rs"),
        include_str!("sync/icon_styles.rs"),
        include_str!("sync/icons.rs"),
        include_str!("sync/settings.rs"),
        include_str!("sync/visuals.rs"),
        include_str!("vsync.rs"),
        include_str!("wake_scheduler.rs"),
        include_str!("flyouts.rs"),
        include_str!("messages.rs"),
        include_str!("messages/helpers.rs"),
        include_str!("messages/hooks.rs"),
        include_str!("messages/input.rs"),
        include_str!("messages/session.rs"),
        include_str!("messages/wndproc.rs"),
        include_str!("run.rs"),
        include_str!("dcomp.rs"),
        include_str!("dcomp/recovery.rs"),
        include_str!("dcomp/live_card.rs"),
        include_str!("dcomp/system_paint.rs"),
        include_str!("dcomp/ink.rs"),
        include_str!("dcomp/card_paint.rs"),
        include_str!("dynamic_island/card_kit.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("dcomp/chips/geometry.rs"),
        include_str!("dcomp/chips/helpers.rs"),
        include_str!("dcomp/chips/paint.rs"),
        include_str!("dcomp/chips/clock_styles.rs"),
        include_str!("dcomp/chips/media_styles.rs"),
        include_str!("dcomp/chips/net_speed.rs"),
        include_str!("dcomp/chips/chip_marks.rs"),
        include_str!("dcomp/chips/opencode.rs"),
        include_str!("dcomp/chips/power_mode_styles.rs"),
        include_str!("dcomp/chips/resources.rs"),
        include_str!("dcomp/chips/screen_time.rs"),
        include_str!("dcomp/chips/squeeze.rs"),
        include_str!("dcomp/chips/weather.rs"),
        include_str!("dcomp/chips/wireless_battery.rs"),
        include_str!("dcomp/chips/text.rs"),
        include_str!("dcomp/chips/productivity.rs"),
        include_str!("dynamic_island.rs"),
        include_str!("dynamic_island/input/actions.rs"),
        include_str!("dynamic_island/input/helpers.rs"),
        include_str!("dynamic_island/input/keyboard.rs"),
        include_str!("dynamic_island/input/pointer.rs"),
        include_str!("dynamic_island/input/system.rs"),
        include_str!("dynamic_island/tooltip.rs"),
        include_str!("layout.rs"),
        include_str!("layout/geometry.rs"),
        include_str!("layout/helpers.rs"),
        include_str!("layout/policy.rs"),
        include_str!("layout/sizing.rs"),
        include_str!("preview.rs"),
        include_str!("show_desktop.rs"),
        include_str!("tray.rs"),
        include_str!("dcomp/chips.rs"),
        include_str!("dcomp/glass.rs"),
        include_str!("dcomp/model.rs"),
        include_str!("dcomp/surfaces.rs"),
        include_str!("dcomp/text.rs"),
        include_str!("dynamic_island/atmosphere.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere.rs"),
        include_str!("dynamic_island/geometry.rs"),
        include_str!("dynamic_island/input.rs"),
        include_str!("dynamic_island/model.rs"),
        include_str!("dynamic_island/render.rs"),
        include_str!("dynamic_island/strip.rs"),
        include_str!("dynamic_island/suspension.rs"),
        include_str!("mod.rs"),
    );
    let hotkey = src.find("HOTKEY_DOCK_ID =>").expect("dock hotkey arm");
    let arm = &src[hotkey..hotkey + 320];
    assert!(arm.contains("start_keyboard_navigation()"));
    assert!(!arm.contains("focus_mode = !"));
}

#[test]
fn keyboard_navigation_exits_on_pointer_foreground_activation_and_hide() {
    let wndproc = include_str!("messages/wndproc.rs");
    let input = include_str!("messages/input.rs");
    let hooks = include_str!("messages/hooks.rs");
    let autohide = include_str!("autohide.rs");

    assert!(
        wndproc.contains("pub(crate) fn clear_keyboard_navigation"),
        "shared keyboard-navigation exit path must exist"
    );
    assert!(
        input.contains("self.clear_keyboard_navigation(true)"),
        "pointer movement over the dock must clear keyboard navigation while preserving pointer hover"
    );
    assert!(
        wndproc.contains("state.clear_keyboard_navigation(true)"),
        "pointer button presses must clear keyboard navigation"
    );
    assert!(
        hooks.contains("self.clear_keyboard_navigation(false)"),
        "external foreground changes must clear keyboard navigation"
    );
    assert!(
        autohide.contains("self.clear_keyboard_navigation(false)"),
        "hiding the dock must clear keyboard navigation"
    );
}

#[test]
fn gesture_timers_and_input_guards_are_wired_to_their_policies() {
    let src = concat!(
        include_str!("metrics.rs"),
        include_str!("stacks.rs"),
        include_str!("monitors.rs"),
        include_str!("shell_buttons.rs"),
        include_str!("state.rs"),
        include_str!("slots.rs"),
        include_str!("visual.rs"),
        include_str!("autohide.rs"),
        include_str!("drag_physics.rs"),
        include_str!("reflow.rs"),
        include_str!("edit_mode.rs"),
        include_str!("external_drop.rs"),
        include_str!("drag_hover.rs"),
        include_str!("edit_mode/chrome.rs"),
        include_str!("effects.rs"),
        include_str!("sync.rs"),
        include_str!("sync/frame.rs"),
        include_str!("sync/geometry.rs"),
        include_str!("sync/helpers.rs"),
        include_str!("sync/icon_styles.rs"),
        include_str!("sync/icons.rs"),
        include_str!("sync/settings.rs"),
        include_str!("sync/visuals.rs"),
        include_str!("vsync.rs"),
        include_str!("wake_scheduler.rs"),
        include_str!("flyouts.rs"),
        include_str!("messages.rs"),
        include_str!("messages/helpers.rs"),
        include_str!("messages/hooks.rs"),
        include_str!("messages/input.rs"),
        include_str!("messages/session.rs"),
        include_str!("messages/wndproc.rs"),
        include_str!("run.rs"),
        include_str!("dcomp.rs"),
        include_str!("dcomp/recovery.rs"),
        include_str!("dcomp/live_card.rs"),
        include_str!("dcomp/system_paint.rs"),
        include_str!("dcomp/ink.rs"),
        include_str!("dcomp/card_paint.rs"),
        include_str!("dynamic_island/card_kit.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("dcomp/chips/geometry.rs"),
        include_str!("dcomp/chips/helpers.rs"),
        include_str!("dcomp/chips/paint.rs"),
        include_str!("dcomp/chips/clock_styles.rs"),
        include_str!("dcomp/chips/media_styles.rs"),
        include_str!("dcomp/chips/net_speed.rs"),
        include_str!("dcomp/chips/chip_marks.rs"),
        include_str!("dcomp/chips/opencode.rs"),
        include_str!("dcomp/chips/power_mode_styles.rs"),
        include_str!("dcomp/chips/resources.rs"),
        include_str!("dcomp/chips/screen_time.rs"),
        include_str!("dcomp/chips/squeeze.rs"),
        include_str!("dcomp/chips/weather.rs"),
        include_str!("dcomp/chips/wireless_battery.rs"),
        include_str!("dcomp/chips/text.rs"),
        include_str!("dcomp/chips/productivity.rs"),
        include_str!("dynamic_island.rs"),
        include_str!("dynamic_island/input/actions.rs"),
        include_str!("dynamic_island/input/helpers.rs"),
        include_str!("dynamic_island/input/keyboard.rs"),
        include_str!("dynamic_island/input/pointer.rs"),
        include_str!("dynamic_island/input/system.rs"),
        include_str!("dynamic_island/tooltip.rs"),
        include_str!("layout.rs"),
        include_str!("layout/geometry.rs"),
        include_str!("layout/helpers.rs"),
        include_str!("layout/policy.rs"),
        include_str!("layout/sizing.rs"),
        include_str!("preview.rs"),
        include_str!("show_desktop.rs"),
        include_str!("tray.rs"),
        include_str!("dcomp/chips.rs"),
        include_str!("dcomp/glass.rs"),
        include_str!("dcomp/model.rs"),
        include_str!("dcomp/surfaces.rs"),
        include_str!("dcomp/text.rs"),
        include_str!("dynamic_island/atmosphere.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere.rs"),
        include_str!("dynamic_island/geometry.rs"),
        include_str!("dynamic_island/input.rs"),
        include_str!("dynamic_island/model.rs"),
        include_str!("dynamic_island/render.rs"),
        include_str!("dynamic_island/strip.rs"),
        include_str!("dynamic_island/suspension.rs"),
        include_str!("mod.rs"),
    );
    for needle in [
        "SetCapture(self.hwnd as HWND);",
        "layout::AUTOHIDE_DELAY_MS as u32",
        "release_held_keys()",
        "register_global_hotkeys(hwnd, &state.settings)",
        "restore_app_foreground(self.flyout_focus_return, start_hwnd)",
    ] {
        assert!(
            src.contains(needle),
            "production code must contain {needle:?}"
        );
    }
}

#[test]
fn secondary_docks_use_profile_shelf_and_fullscreen_guard() {
    let src = concat!(
        include_str!("metrics.rs"),
        include_str!("stacks.rs"),
        include_str!("monitors.rs"),
        include_str!("shell_buttons.rs"),
        include_str!("state.rs"),
        include_str!("slots.rs"),
        include_str!("visual.rs"),
        include_str!("autohide.rs"),
        include_str!("drag_physics.rs"),
        include_str!("reflow.rs"),
        include_str!("edit_mode.rs"),
        include_str!("external_drop.rs"),
        include_str!("drag_hover.rs"),
        include_str!("edit_mode/chrome.rs"),
        include_str!("effects.rs"),
        include_str!("sync.rs"),
        include_str!("sync/frame.rs"),
        include_str!("sync/geometry.rs"),
        include_str!("sync/helpers.rs"),
        include_str!("sync/icon_styles.rs"),
        include_str!("sync/icons.rs"),
        include_str!("sync/settings.rs"),
        include_str!("sync/visuals.rs"),
        include_str!("vsync.rs"),
        include_str!("wake_scheduler.rs"),
        include_str!("flyouts.rs"),
        include_str!("messages.rs"),
        include_str!("messages/helpers.rs"),
        include_str!("messages/hooks.rs"),
        include_str!("messages/input.rs"),
        include_str!("messages/session.rs"),
        include_str!("messages/wndproc.rs"),
        include_str!("run.rs"),
        include_str!("dcomp.rs"),
        include_str!("dcomp/recovery.rs"),
        include_str!("dcomp/live_card.rs"),
        include_str!("dcomp/system_paint.rs"),
        include_str!("dcomp/ink.rs"),
        include_str!("dcomp/card_paint.rs"),
        include_str!("dynamic_island/card_kit.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("dcomp/chips/geometry.rs"),
        include_str!("dcomp/chips/helpers.rs"),
        include_str!("dcomp/chips/paint.rs"),
        include_str!("dcomp/chips/clock_styles.rs"),
        include_str!("dcomp/chips/media_styles.rs"),
        include_str!("dcomp/chips/net_speed.rs"),
        include_str!("dcomp/chips/chip_marks.rs"),
        include_str!("dcomp/chips/opencode.rs"),
        include_str!("dcomp/chips/power_mode_styles.rs"),
        include_str!("dcomp/chips/resources.rs"),
        include_str!("dcomp/chips/screen_time.rs"),
        include_str!("dcomp/chips/squeeze.rs"),
        include_str!("dcomp/chips/weather.rs"),
        include_str!("dcomp/chips/wireless_battery.rs"),
        include_str!("dcomp/chips/text.rs"),
        include_str!("dcomp/chips/productivity.rs"),
        include_str!("dynamic_island.rs"),
        include_str!("dynamic_island/input/actions.rs"),
        include_str!("dynamic_island/input/helpers.rs"),
        include_str!("dynamic_island/input/keyboard.rs"),
        include_str!("dynamic_island/input/pointer.rs"),
        include_str!("dynamic_island/input/system.rs"),
        include_str!("dynamic_island/tooltip.rs"),
        include_str!("layout.rs"),
        include_str!("layout/geometry.rs"),
        include_str!("layout/helpers.rs"),
        include_str!("layout/policy.rs"),
        include_str!("layout/sizing.rs"),
        include_str!("preview.rs"),
        include_str!("show_desktop.rs"),
        include_str!("tray.rs"),
        include_str!("dcomp/chips.rs"),
        include_str!("dcomp/glass.rs"),
        include_str!("dcomp/model.rs"),
        include_str!("dcomp/surfaces.rs"),
        include_str!("dcomp/text.rs"),
        include_str!("dynamic_island/atmosphere.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere.rs"),
        include_str!("dynamic_island/geometry.rs"),
        include_str!("dynamic_island/input.rs"),
        include_str!("dynamic_island/model.rs"),
        include_str!("dynamic_island/render.rs"),
        include_str!("dynamic_island/strip.rs"),
        include_str!("dynamic_island/suspension.rs"),
        include_str!("mod.rs"),
    );
    for needle in [
        "state.light_strip_requested_rect().is_none_or(|rc|",
        "rc.bottom - rc.top > existing",
        "win32::is_any_fullscreen_on_monitor_cached(&self.monitor, force_rescan)",
        "!self.settings.mirror_main_dock",
        "self.fullscreen_on_own_monitor",
    ] {
        assert!(
            src.contains(needle),
            "secondary path must contain {needle:?}"
        );
    }
    // #179: no "any monitor except mine" predicate may remain. Build the
    // needles so this test's own source cannot satisfy its assertion.
    let stale_flag = format!("fullscreen_on_other{}", "_monitor");
    let stale_predicate = format!("monitor.handle != self.monitor.{}", "handle");
    assert!(!src.contains(&stale_flag));
    assert!(!src.contains(&stale_predicate));
}

#[test]
fn mirror_dock_registers_and_releases_its_own_appbar() {
    let src = concat!(
        include_str!("metrics.rs"),
        include_str!("stacks.rs"),
        include_str!("monitors.rs"),
        include_str!("shell_buttons.rs"),
        include_str!("state.rs"),
        include_str!("slots.rs"),
        include_str!("visual.rs"),
        include_str!("autohide.rs"),
        include_str!("drag_physics.rs"),
        include_str!("reflow.rs"),
        include_str!("edit_mode.rs"),
        include_str!("external_drop.rs"),
        include_str!("drag_hover.rs"),
        include_str!("edit_mode/chrome.rs"),
        include_str!("effects.rs"),
        include_str!("sync.rs"),
        include_str!("sync/frame.rs"),
        include_str!("sync/geometry.rs"),
        include_str!("sync/helpers.rs"),
        include_str!("sync/icon_styles.rs"),
        include_str!("sync/icons.rs"),
        include_str!("sync/settings.rs"),
        include_str!("sync/visuals.rs"),
        include_str!("vsync.rs"),
        include_str!("wake_scheduler.rs"),
        include_str!("flyouts.rs"),
        include_str!("messages.rs"),
        include_str!("messages/helpers.rs"),
        include_str!("messages/hooks.rs"),
        include_str!("messages/input.rs"),
        include_str!("messages/session.rs"),
        include_str!("messages/wndproc.rs"),
        include_str!("run.rs"),
        include_str!("dcomp.rs"),
        include_str!("dcomp/recovery.rs"),
        include_str!("dcomp/live_card.rs"),
        include_str!("dcomp/system_paint.rs"),
        include_str!("dcomp/ink.rs"),
        include_str!("dcomp/card_paint.rs"),
        include_str!("dynamic_island/card_kit.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("dcomp/chips/geometry.rs"),
        include_str!("dcomp/chips/helpers.rs"),
        include_str!("dcomp/chips/paint.rs"),
        include_str!("dcomp/chips/clock_styles.rs"),
        include_str!("dcomp/chips/media_styles.rs"),
        include_str!("dcomp/chips/net_speed.rs"),
        include_str!("dcomp/chips/chip_marks.rs"),
        include_str!("dcomp/chips/opencode.rs"),
        include_str!("dcomp/chips/power_mode_styles.rs"),
        include_str!("dcomp/chips/resources.rs"),
        include_str!("dcomp/chips/screen_time.rs"),
        include_str!("dcomp/chips/squeeze.rs"),
        include_str!("dcomp/chips/weather.rs"),
        include_str!("dcomp/chips/wireless_battery.rs"),
        include_str!("dcomp/chips/text.rs"),
        include_str!("dcomp/chips/productivity.rs"),
        include_str!("dynamic_island.rs"),
        include_str!("dynamic_island/input/actions.rs"),
        include_str!("dynamic_island/input/helpers.rs"),
        include_str!("dynamic_island/input/keyboard.rs"),
        include_str!("dynamic_island/input/pointer.rs"),
        include_str!("dynamic_island/input/system.rs"),
        include_str!("dynamic_island/tooltip.rs"),
        include_str!("layout.rs"),
        include_str!("layout/geometry.rs"),
        include_str!("layout/helpers.rs"),
        include_str!("layout/policy.rs"),
        include_str!("layout/sizing.rs"),
        include_str!("preview.rs"),
        include_str!("show_desktop.rs"),
        include_str!("tray.rs"),
        include_str!("dcomp/chips.rs"),
        include_str!("dcomp/glass.rs"),
        include_str!("dcomp/model.rs"),
        include_str!("dcomp/surfaces.rs"),
        include_str!("dcomp/text.rs"),
        include_str!("dynamic_island/atmosphere.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere.rs"),
        include_str!("dynamic_island/geometry.rs"),
        include_str!("dynamic_island/input.rs"),
        include_str!("dynamic_island/model.rs"),
        include_str!("dynamic_island/render.rs"),
        include_str!("dynamic_island/strip.rs"),
        include_str!("dynamic_island/suspension.rs"),
        include_str!("mod.rs"),
    );
    for needle in [
        "} else if !is_main && !light_strip && !auto_hide {",
        "opentaskbar_shell::appbar::register(hwnd_val, 0, reason)",
        "opentaskbar_shell::appbar::set_position_pinned(",
        "let reason = SECONDARY_DOCK_APPBAR;",
        "opentaskbar_shell::appbar::unregister(hwnd as usize, (*ptr).appbar_reason)",
    ] {
        assert!(src.contains(needle), "mirror dock must contain {needle:?}");
    }
}

/// Regression: a removal Explorer did not take was forgotten, so nothing gave
/// the reserved strip back and an empty band stayed after the exit.
#[test]
fn a_failed_appbar_removal_is_kept_for_a_retry() {
    let settings = include_str!("sync/settings.rs");
    assert_eq!(
        settings.matches("appbar::unregister(").count(),
        1,
        "every live release goes through release_appbar"
    );
    assert!(settings.contains("self.appbar_registered = !removed && !adopted;"));

    let run = include_str!("run.rs");
    assert!(run.contains("opentaskbar_shell::appbar::remove_before_destroy("));
    let clear = run
        .find("\n        opentaskbar_shell::taskbar::clear_appbar_registration();")
        .expect("teardown clears the primary reservation on exit and rebuild");
    let destroy = run[clear..]
        .find("DestroyWindow(hwnd);")
        .expect("dock windows are destroyed afterwards");
    assert!(destroy > 0);
}

#[test]
fn multi_window_click_activates_windows_without_picker() {
    let src = concat!(
        include_str!("metrics.rs"),
        include_str!("stacks.rs"),
        include_str!("monitors.rs"),
        include_str!("shell_buttons.rs"),
        include_str!("state.rs"),
        include_str!("slots.rs"),
        include_str!("visual.rs"),
        include_str!("autohide.rs"),
        include_str!("drag_physics.rs"),
        include_str!("reflow.rs"),
        include_str!("edit_mode.rs"),
        include_str!("external_drop.rs"),
        include_str!("drag_hover.rs"),
        include_str!("edit_mode/chrome.rs"),
        include_str!("effects.rs"),
        include_str!("sync.rs"),
        include_str!("sync/frame.rs"),
        include_str!("sync/geometry.rs"),
        include_str!("sync/helpers.rs"),
        include_str!("sync/icon_styles.rs"),
        include_str!("sync/icons.rs"),
        include_str!("sync/settings.rs"),
        include_str!("sync/visuals.rs"),
        include_str!("vsync.rs"),
        include_str!("wake_scheduler.rs"),
        include_str!("flyouts.rs"),
        include_str!("messages.rs"),
        include_str!("messages/helpers.rs"),
        include_str!("messages/hooks.rs"),
        include_str!("messages/input.rs"),
        include_str!("messages/session.rs"),
        include_str!("messages/wndproc.rs"),
        include_str!("run.rs"),
        include_str!("dcomp.rs"),
        include_str!("dcomp/recovery.rs"),
        include_str!("dcomp/live_card.rs"),
        include_str!("dcomp/system_paint.rs"),
        include_str!("dcomp/ink.rs"),
        include_str!("dcomp/card_paint.rs"),
        include_str!("dynamic_island/card_kit.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("dcomp/chips/geometry.rs"),
        include_str!("dcomp/chips/helpers.rs"),
        include_str!("dcomp/chips/paint.rs"),
        include_str!("dcomp/chips/clock_styles.rs"),
        include_str!("dcomp/chips/media_styles.rs"),
        include_str!("dcomp/chips/net_speed.rs"),
        include_str!("dcomp/chips/chip_marks.rs"),
        include_str!("dcomp/chips/opencode.rs"),
        include_str!("dcomp/chips/power_mode_styles.rs"),
        include_str!("dcomp/chips/resources.rs"),
        include_str!("dcomp/chips/screen_time.rs"),
        include_str!("dcomp/chips/squeeze.rs"),
        include_str!("dcomp/chips/weather.rs"),
        include_str!("dcomp/chips/wireless_battery.rs"),
        include_str!("dcomp/chips/text.rs"),
        include_str!("dcomp/chips/productivity.rs"),
        include_str!("dynamic_island.rs"),
        include_str!("dynamic_island/input/actions.rs"),
        include_str!("dynamic_island/input/helpers.rs"),
        include_str!("dynamic_island/input/keyboard.rs"),
        include_str!("dynamic_island/input/pointer.rs"),
        include_str!("dynamic_island/input/system.rs"),
        include_str!("dynamic_island/tooltip.rs"),
        include_str!("layout.rs"),
        include_str!("layout/geometry.rs"),
        include_str!("layout/helpers.rs"),
        include_str!("layout/policy.rs"),
        include_str!("layout/sizing.rs"),
        include_str!("preview.rs"),
        include_str!("show_desktop.rs"),
        include_str!("tray.rs"),
        include_str!("dcomp/chips.rs"),
        include_str!("dcomp/glass.rs"),
        include_str!("dcomp/model.rs"),
        include_str!("dcomp/surfaces.rs"),
        include_str!("dcomp/text.rs"),
        include_str!("dynamic_island/atmosphere.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere.rs"),
        include_str!("dynamic_island/geometry.rs"),
        include_str!("dynamic_island/input.rs"),
        include_str!("dynamic_island/model.rs"),
        include_str!("dynamic_island/render.rs"),
        include_str!("dynamic_island/strip.rs"),
        include_str!("dynamic_island/suspension.rs"),
        include_str!("mod.rs"),
    );
    // The picker screen was removed: no click path opens it; multi-window
    // clicks activate/cycle windows directly.
    assert!(!src.contains("show_picker_for_windows"));
    assert!(!src.contains("window_picker::show("));
    // Group flyouts open away from the dock edge like every other dock flyout.
    assert!(src.contains("FlyoutOptions::stack().with_edge(self.dock_flyout_edge())"));
}

#[test]
fn native_app_menu_wrappers_are_wired_into_the_context_menu() {
    let src = concat!(
        include_str!("messages/wndproc.rs"),
        include_str!("../../../opentaskbar-ui/src/context_menu.rs"),
    );
    for needle in [
        "menu::native_app_menu_entries(target)",
        "AppContextAction::NativeAppCommand(target, command)",
        "crate::ui::menu::invoke_native_app_command(target, command)",
        "remap_app_native_entries(filtered,",
    ] {
        assert!(src.contains(needle), "native menu must contain {needle:?}");
    }
}

#[test]
fn session_unlock_releases_physical_modifiers() {
    let src = concat!(
        include_str!("metrics.rs"),
        include_str!("stacks.rs"),
        include_str!("monitors.rs"),
        include_str!("shell_buttons.rs"),
        include_str!("state.rs"),
        include_str!("slots.rs"),
        include_str!("visual.rs"),
        include_str!("autohide.rs"),
        include_str!("drag_physics.rs"),
        include_str!("reflow.rs"),
        include_str!("edit_mode.rs"),
        include_str!("external_drop.rs"),
        include_str!("drag_hover.rs"),
        include_str!("edit_mode/chrome.rs"),
        include_str!("effects.rs"),
        include_str!("sync.rs"),
        include_str!("sync/frame.rs"),
        include_str!("sync/geometry.rs"),
        include_str!("sync/helpers.rs"),
        include_str!("sync/icon_styles.rs"),
        include_str!("sync/icons.rs"),
        include_str!("sync/settings.rs"),
        include_str!("sync/visuals.rs"),
        include_str!("vsync.rs"),
        include_str!("wake_scheduler.rs"),
        include_str!("flyouts.rs"),
        include_str!("messages.rs"),
        include_str!("messages/helpers.rs"),
        include_str!("messages/hooks.rs"),
        include_str!("messages/input.rs"),
        include_str!("messages/session.rs"),
        include_str!("messages/wndproc.rs"),
        include_str!("run.rs"),
        include_str!("dcomp.rs"),
        include_str!("dcomp/recovery.rs"),
        include_str!("dcomp/live_card.rs"),
        include_str!("dcomp/system_paint.rs"),
        include_str!("dcomp/ink.rs"),
        include_str!("dcomp/card_paint.rs"),
        include_str!("dynamic_island/card_kit.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("dcomp/chips/geometry.rs"),
        include_str!("dcomp/chips/helpers.rs"),
        include_str!("dcomp/chips/paint.rs"),
        include_str!("dcomp/chips/clock_styles.rs"),
        include_str!("dcomp/chips/media_styles.rs"),
        include_str!("dcomp/chips/net_speed.rs"),
        include_str!("dcomp/chips/chip_marks.rs"),
        include_str!("dcomp/chips/opencode.rs"),
        include_str!("dcomp/chips/power_mode_styles.rs"),
        include_str!("dcomp/chips/resources.rs"),
        include_str!("dcomp/chips/screen_time.rs"),
        include_str!("dcomp/chips/squeeze.rs"),
        include_str!("dcomp/chips/weather.rs"),
        include_str!("dcomp/chips/wireless_battery.rs"),
        include_str!("dcomp/chips/text.rs"),
        include_str!("dcomp/chips/productivity.rs"),
        include_str!("dynamic_island.rs"),
        include_str!("dynamic_island/input/actions.rs"),
        include_str!("dynamic_island/input/helpers.rs"),
        include_str!("dynamic_island/input/keyboard.rs"),
        include_str!("dynamic_island/input/pointer.rs"),
        include_str!("dynamic_island/input/system.rs"),
        include_str!("dynamic_island/tooltip.rs"),
        include_str!("layout.rs"),
        include_str!("layout/geometry.rs"),
        include_str!("layout/helpers.rs"),
        include_str!("layout/policy.rs"),
        include_str!("layout/sizing.rs"),
        include_str!("preview.rs"),
        include_str!("show_desktop.rs"),
        include_str!("tray.rs"),
        include_str!("dcomp/chips.rs"),
        include_str!("dcomp/glass.rs"),
        include_str!("dcomp/model.rs"),
        include_str!("dcomp/surfaces.rs"),
        include_str!("dcomp/text.rs"),
        include_str!("dynamic_island/atmosphere.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere.rs"),
        include_str!("dynamic_island/geometry.rs"),
        include_str!("dynamic_island/input.rs"),
        include_str!("dynamic_island/model.rs"),
        include_str!("dynamic_island/render.rs"),
        include_str!("dynamic_island/strip.rs"),
        include_str!("dynamic_island/suspension.rs"),
        include_str!("mod.rs"),
    );
    let unlock = src
        .find("if event == WTS_SESSION_UNLOCK {")
        .expect("unlock arm");
    let arm = &src[unlock..unlock + 900];
    assert!(arm.contains("shell_shortcuts_ex::release_stuck_modifiers()"));
    assert!(arm.contains("register_global_hotkeys(hwnd, &state.settings)"));
    assert!(arm.contains("resync_foreground_after_session()"));
}

#[test]
fn auto_width_mode_does_not_clamp_dock_to_min_surface_width() {
    let settings = DockSettings::default();
    let eff = EffectiveMetrics::for_monitor(&settings, 1920.0, 1.0);
    assert!(
        eff.width_dips.is_none(),
        "Auto width mode must let the dock size to its icons/widgets"
    );
    assert!(
        eff.height_dips.is_none(),
        "Auto height mode must use the profile shelf height"
    );
    let (win_w, _) = compute_window_dips_with(&settings, 8, 1920.0, &eff);
    let natural = content_min_pill_width(&settings, 8, 1920.0);
    assert!(
        win_w >= natural,
        "window width ({win_w}) must cover natural content width ({natural}) without false scrollbars"
    );
}

#[test]
fn app_icons_are_vertically_centered_and_dots_stay_inside_pill() {
    for (pill_h, icon_size) in [(48.0_f32, 28.0_f32), (58.0, 34.0), (66.0, 38.0)] {
        let pill_top = 100.0;
        let (top, bottom, dot_top) = app_icon_vertical_metrics(pill_top, pill_h, icon_size);
        let top_margin = top - pill_top;
        let bottom_margin = (pill_top + pill_h) - bottom;
        assert!(
            top_margin >= 4.0 && bottom_margin >= 8.0,
            "icon ({icon_size}px in {pill_h}px pill) must sit centered with clean margins: top={top_margin}, bottom={bottom_margin}"
        );
        assert!(
            dot_top >= bottom + 2.0 && dot_top <= pill_top + pill_h - 5.0,
            "indicator dot ({dot_top}) must remain visible inside pill ({pill_top}..{})",
            pill_top + pill_h
        );
    }
}

#[test]
fn fisheye_max_scale_exceeds_one_for_all_intensities() {
    use opentaskbar_core::settings::FisheyeIntensity;
    for (intensity, expected_min) in [
        (FisheyeIntensity::Low, 1.19),
        (FisheyeIntensity::Normal, 1.40),
        (FisheyeIntensity::Strong, 1.49),
    ] {
        let settings = DockSettings {
            fisheye_intensity: intensity,
            ..DockSettings::default()
        };
        let max_scale = profile_max_scale(&settings);
        assert!(
            max_scale >= expected_min && max_scale <= MAX_FISHEYE_SCALE,
            "fisheye {intensity:?} must magnify above 1.0, got {max_scale}"
        );
        let center_target = layout::compute_target_scale(0.0, 120.0, max_scale);
        assert!(
            (center_target - max_scale).abs() < 0.001,
            "center icon target scale must reach {max_scale}, got {center_target}"
        );
    }
}

/// P0-4: the resting pill built by the live geometry helpers must hold its
/// whole content strip, so no bogus 2 DIP overflow / right chevron appears.
#[test]
fn resting_pill_never_overflows_its_own_viewport() {
    for (slots, widgets) in [(0usize, false), (1, false), (6, true), (14, true)] {
        let mut settings = DockSettings::default();
        if widgets {
            settings.set_widget_enabled("clock", true);
            settings.set_widget_enabled("audio", true);
        }
        settings.show_tray_button = true;
        settings.show_recycle_bin = true;
        let base = layout::size_profile(&settings).cell;
        let shell_w = shell_lead_width(&settings);
        let apps_w = section_width(base, slot_gap(&settings), slots);
        let widgets_w = widgets_strip_width(&settings, slots > 0);
        let trail_w = base_trail_width(&settings);
        // Same composition as `rest_content_width_at` / `pill_geometry_impl`.
        let pill_w = pill_width_for_content(content_strip_width(
            shell_w,
            apps_w,
            widgets_w + trail_w,
            0.0,
        ));
        let (win_w, _) =
            compute_window_dips_with(&settings, slots, 1920.0, &EffectiveMetrics::default());
        let pill_left = (win_w - pill_w) * 0.5;
        let (vp_left, vp_right) = pill_viewport(pill_left, pill_w);
        // Same split as `scroll_metrics_impl`.
        let sm = compute_scroll_metrics(
            vp_left,
            vp_right,
            apps_w + widgets_w,
            trail_w,
            shell_w,
            0.0,
            settings.content_alignment,
        );
        assert_eq!(sm.max_scroll, 0.0, "{slots} slots: bogus overflow at rest");
        assert!(!sm.can_scroll_right && !sm.can_scroll_left);
        assert!(
            win_w >= pill_w,
            "window ({win_w}) must hold the pill ({pill_w})"
        );
    }
}

#[test]
fn fixed_width_magnification_reserves_no_width_and_expanding_reserves_an_arch() {
    let slots = 8;
    let eff = EffectiveMetrics::default();
    let fixed = DockSettings {
        magnification_enabled: true,
        magnification_expands_dock: false,
        ..DockSettings::default()
    };
    let expanding = DockSettings {
        magnification_expands_dock: true,
        ..fixed.clone()
    };
    let rest = resting_pill_width(&fixed, slots, 1920.0);
    let (fixed_w, _) = compute_window_dips_with(&fixed, slots, 1920.0, &eff);
    assert_eq!(
        fixed_w,
        (rest + 24.0).ceil(),
        "fixed-width: in-place magnification"
    );

    let (expanding_w, _) = compute_window_dips_with(&expanding, slots, 1920.0, &eff);
    let stride = layout::size_profile(&expanding).cell + slot_gap(&expanding);
    let arch = layout::fisheye_expansion_reserve_dips(stride, profile_peak(&expanding));
    assert!(
        expanding_w >= resting_pill_width(&expanding, slots, 1920.0) + 24.0 + arch,
        "expanding: window ({expanding_w}) must reserve a full arch ({arch})"
    );

    // Focus Mode disables the fisheye: no reserve even when expanding.
    let focus = DockSettings {
        focus_mode: true,
        ..expanding.clone()
    };
    let (focus_w, _) = compute_window_dips_with(&focus, slots, 1920.0, &eff);
    assert!(focus_w < expanding_w);

    // Fixed-width growth budget is always zero, so the peak scale is clamped to
    // the no-overlap scale.
    assert_eq!(
        layout::fisheye_growth_budget(false, true, 2000.0, 500.0),
        0.0
    );
    let profile = layout::size_profile(&fixed);
    let budget = capture_expansion_budget(stride, profile.icon, 1.5, 0.0, 0.0, 0.0, 1.5);
    assert!(budget.effective_max_scale <= 1.5);
    assert!(
        (budget.effective_max_scale
            - layout::compute_no_overlap_max_scale(stride, profile.icon, 1.5))
        .abs()
            < 1e-4
    );
}

#[test]
fn live_widget_widths_widen_the_window() {
    let settings = DockSettings::default();
    let mut eff = EffectiveMetrics::default();
    let (static_w, _) = compute_window_dips_with(&settings, 4, 1920.0, &eff);
    eff.live_rest_content_dips = Some(static_w + 100.0);
    let (live_w, _) = compute_window_dips_with(&settings, 4, 1920.0, &eff);
    assert!(live_w >= static_w + 100.0);
    // Never past the monitor.
    eff.live_rest_content_dips = Some(10_000.0);
    let (capped, _) = compute_window_dips_with(&settings, 4, 1920.0, &eff);
    assert!(capped <= 1920.0);
}

#[test]
fn folder_stacks_are_counted_in_the_app_strip() {
    let mut settings = DockSettings {
        show_tray_button: true,
        show_recycle_bin: true,
        ..DockSettings::default()
    };
    let base = layout::size_profile(&settings).cell;
    let without = app_strip_width(&settings, 0);
    let trailing_without = base_trail_width(&settings);
    settings.stack_folders = vec![
        r"C:\Users\Public\Downloads".to_owned(),
        "   ".to_owned(),
        r"C:\Projects".to_owned(),
    ];
    assert_eq!(
        stack_folder_count(&settings),
        2,
        "blank entries are skipped"
    );
    let with = app_strip_width(&settings, 0);
    assert!((with - without - 2.0 * base - widget_gap(&settings)).abs() < 1e-4);
    assert_eq!(base_trail_width(&settings), trailing_without);
    // Stacks alone occupy the app strip without creating a trailing group.
    let stacks_only = DockSettings {
        show_tray_button: false,
        show_recycle_bin: false,
        stack_folders: vec![r"C:\Projects".to_owned()],
        ..DockSettings::default()
    };
    assert_eq!(app_strip_width(&stacks_only, 0), base);
    assert_eq!(base_trail_width(&stacks_only), 0.0);
    assert_eq!(base_trail_width_for(&stacks_only), 0.0);
}

#[test]
fn profile_widget_ids_match_canonically() {
    let (clock, stats) = profile_widget_flags(&["Clock".to_owned(), "stats".to_owned()]);
    assert!(clock && stats);
    let (clock, stats) = profile_widget_flags(&["CLOCK".to_owned()]);
    assert!(clock && !stats);
    let (clock, stats) = profile_widget_flags(&["SystemStats".to_owned()]);
    assert!(!clock && stats);
    assert_eq!(profile_widget_flags(&[]), (false, false));
}

/// Production sources for the source-level contract checks below. Each file is
/// stripped individually: a `#[cfg(test)] mod tests;` added to any submodule
/// must not truncate every file that follows it in the concatenation.
fn dock_production_sources() -> String {
    [
        include_str!("app_volume.rs"),
        include_str!("badge_motion.rs"),
        include_str!("personalize.rs"),
        include_str!("widget_overflow.rs"),
        include_str!("alt_tab_3d/cache.rs"),
        include_str!("alt_tab_3d/accessible.rs"),
        include_str!("alt_tab_3d/capture.rs"),
        include_str!("alt_tab_3d/layout.rs"),
        include_str!("alt_tab_3d/mod.rs"),
        include_str!("alt_tab_3d/scene.rs"),
        include_str!("metrics.rs"),
        include_str!("stacks.rs"),
        include_str!("monitors.rs"),
        include_str!("shell_buttons.rs"),
        include_str!("state.rs"),
        include_str!("slots.rs"),
        include_str!("visual.rs"),
        include_str!("autohide.rs"),
        include_str!("drag_physics.rs"),
        include_str!("reflow.rs"),
        include_str!("edit_mode.rs"),
        include_str!("external_drop.rs"),
        include_str!("drag_hover.rs"),
        include_str!("edit_mode/chrome.rs"),
        include_str!("effects.rs"),
        include_str!("sync.rs"),
        include_str!("sync/frame.rs"),
        include_str!("sync/geometry.rs"),
        include_str!("sync/helpers.rs"),
        include_str!("sync/icon_styles.rs"),
        include_str!("sync/icons.rs"),
        include_str!("sync/settings.rs"),
        include_str!("sync/visuals.rs"),
        include_str!("vsync.rs"),
        include_str!("wake_scheduler.rs"),
        include_str!("flyouts.rs"),
        include_str!("messages.rs"),
        include_str!("messages/helpers.rs"),
        include_str!("messages/hooks.rs"),
        include_str!("messages/input.rs"),
        include_str!("messages/session.rs"),
        include_str!("messages/wndproc.rs"),
        include_str!("run.rs"),
        include_str!("dcomp.rs"),
        include_str!("dcomp/recovery.rs"),
        include_str!("dcomp/live_card.rs"),
        include_str!("dcomp/system_paint.rs"),
        include_str!("dcomp/ink.rs"),
        include_str!("dcomp/card_paint.rs"),
        include_str!("dynamic_island/card_kit.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere_motif.rs"),
        include_str!("dcomp/chips/geometry.rs"),
        include_str!("dcomp/chips/helpers.rs"),
        include_str!("dcomp/chips/paint.rs"),
        include_str!("dcomp/chips/clock_styles.rs"),
        include_str!("dcomp/chips/media_styles.rs"),
        include_str!("dcomp/chips/net_speed.rs"),
        include_str!("dcomp/chips/chip_marks.rs"),
        include_str!("dcomp/chips/opencode.rs"),
        include_str!("dcomp/chips/power_mode_styles.rs"),
        include_str!("dcomp/chips/resources.rs"),
        include_str!("dcomp/chips/screen_time.rs"),
        include_str!("dcomp/chips/squeeze.rs"),
        include_str!("dcomp/chips/weather.rs"),
        include_str!("dcomp/chips/wireless_battery.rs"),
        include_str!("dcomp/chips/text.rs"),
        include_str!("dcomp/chips/productivity.rs"),
        include_str!("dynamic_island.rs"),
        include_str!("dynamic_island/input/actions.rs"),
        include_str!("dynamic_island/input/helpers.rs"),
        include_str!("dynamic_island/input/keyboard.rs"),
        include_str!("dynamic_island/input/pointer.rs"),
        include_str!("dynamic_island/input/system.rs"),
        include_str!("dynamic_island/tooltip.rs"),
        include_str!("layout.rs"),
        include_str!("layout/geometry.rs"),
        include_str!("layout/helpers.rs"),
        include_str!("layout/policy.rs"),
        include_str!("layout/sizing.rs"),
        include_str!("preview.rs"),
        include_str!("show_desktop.rs"),
        include_str!("tray.rs"),
        include_str!("dcomp/chips.rs"),
        include_str!("dcomp/glass.rs"),
        include_str!("dcomp/model.rs"),
        include_str!("dcomp/surfaces.rs"),
        include_str!("dcomp/text.rs"),
        include_str!("dynamic_island/atmosphere.rs"),
        include_str!("../../../opentaskbar-ui/src/atmosphere.rs"),
        include_str!("dynamic_island/geometry.rs"),
        include_str!("dynamic_island/input.rs"),
        include_str!("dynamic_island/model.rs"),
        include_str!("dynamic_island/render.rs"),
        include_str!("dynamic_island/strip.rs"),
        include_str!("dynamic_island/suspension.rs"),
        include_str!("mod.rs"),
    ]
    .into_iter()
    .map(|file| file.split("#[cfg(test)]").next().unwrap_or(file))
    .collect()
}

#[test]
fn audio_wheel_is_never_gated_and_menus_use_the_dock_anchor() {
    let code = dock_production_sources();
    let wheel = code.find("fn handle_mouse_wheel(").expect("wheel handler");
    let body = &code[wheel..];
    let wheel_body = &body[..body.find("\n    fn ").unwrap_or(body.len())];
    assert!(
        wheel_body.contains("Some(\"audio\")"),
        "audio chip must handle wheel volume"
    );
    assert!(
        !wheel_body.contains("Some(\"audio\" | \"media\")"),
        "media widget must not adjust volume on wheel scroll"
    );
    assert_eq!(
        wheel_body.matches("self.apply_volume_wheel(delta)").count(),
        1,
        "volume wheel must only trigger over the Audio widget, never over app icons or dock background"
    );
    assert!(code.contains(
        "adjust_volume_wheel(i32::from(delta), widgets::volume_wheel_step(&self.settings))"
    ));
    // Both wheel paths are de-duplicated.
    assert!(code.contains("layout::WheelSource::Window"));
    assert!(code.contains("layout::WheelSource::Hook"));
    // Every dock context menu wrapper receives the visible-pill anchor.
    assert_eq!(
        code.matches("self.dock_menu_anchor(),").count(),
        8,
        "pinned tray, bin, widget, start, taskview, app, dock, stack"
    );
    assert!(!code.contains(&["show_dock_context", "_menu(self.hwnd"].concat()));
    assert!(code.contains("open_widget_flyout_on_edge("));
    assert!(code.contains("handle_middle_click(&wid, &self.settings)"));
    // Dock behavior uses widget enablement; there is no `show_media` mirror/gate.
    assert!(!code.contains("self.settings.show_media"));
}

/// QA `01_dock_rest`: a pill wider than its content must not open a gap
/// between the last widget and the trail divider (and a second one right
/// of the Recycle Bin). The whole strip moves as one contiguous run.
#[test]
fn wide_pill_keeps_widgets_flush_against_the_trail_group() {
    let (shell_w, apps_w, widgets_w, trail_w) = (120.0, 300.0, 420.0, 160.0);
    let content = content_strip_width(shell_w, apps_w + widgets_w, trail_w, 0.0);
    let slack = 300.0;
    let (vp_left, vp_right) = (100.0, 100.0 + content + slack);
    for alignment in [
        DockContentAlignment::Left,
        DockContentAlignment::Center,
        DockContentAlignment::Right,
    ] {
        let sm = compute_scroll_metrics(
            vp_left,
            vp_right,
            apps_w + widgets_w,
            trail_w,
            shell_w,
            0.0,
            alignment,
        );
        assert_eq!(sm.max_scroll, 0.0);
        let widgets_end = sm.apps_start_x + apps_w + widgets_w;
        let trail_start = sm.right_anchor_x - trail_w;
        assert!(
            (trail_start - widgets_end).abs() < 0.01,
            "{alignment:?}: bogus gap {} between widgets and trail",
            trail_start - widgets_end
        );
        let left_gap = sm.shell_start_x - vp_left;
        let right_gap = vp_right - sm.right_anchor_x;
        assert!((left_gap + right_gap - (slack + 2.0 * CONTENT_EDGE_PAD_DIPS)).abs() < 0.01);
        match alignment {
            DockContentAlignment::Left => {
                assert!((left_gap - CONTENT_EDGE_PAD_DIPS).abs() < 0.01);
            }
            DockContentAlignment::Center | DockContentAlignment::Unknown => {
                assert!((left_gap - right_gap).abs() < 1.0);
            }
            DockContentAlignment::Right => {
                assert!((right_gap - CONTENT_EDGE_PAD_DIPS).abs() < 0.01);
            }
            DockContentAlignment::Split => unreachable!("covered below"),
        }
    }
    // `Split` (Windows taskbar layout): apps hug the start edge, the widgets
    // and trail group hug the end edge, and the slack sits between them.
    let split = compute_scroll_metrics(
        vp_left,
        vp_right,
        apps_w + widgets_w,
        trail_w,
        shell_w,
        0.0,
        DockContentAlignment::Split,
    );
    assert_eq!(split.shell_start_x, vp_left + CONTENT_EDGE_PAD_DIPS);
    assert_eq!(split.right_anchor_x, vp_right - CONTENT_EDGE_PAD_DIPS);
    assert_eq!(split.widgets_shift, slack);
    // A content-fitted pill has no slack: Start stays at the inner edge.
    let fitted = compute_scroll_metrics(
        vp_left,
        vp_left + content,
        apps_w + widgets_w,
        trail_w,
        shell_w,
        0.0,
        DockContentAlignment::Center,
    );
    assert_eq!(fitted.shell_start_x, vp_left + CONTENT_EDGE_PAD_DIPS);
    assert_eq!(
        fitted.right_anchor_x,
        vp_left + content - CONTENT_EDGE_PAD_DIPS
    );
}

/// QA `09_widgets_batch_a_and_folders`: an Auto dock grows to hold a large
/// live strip (many widgets + folder stacks) up to the monitor, instead of
/// staying at the width measured for the previous widget set.
#[test]
fn auto_width_grows_with_live_widgets_up_to_the_monitor() {
    let mut settings = DockSettings::default();
    for id in ["clock", "audio", "weather", "stats", "storage"] {
        settings.set_widget_enabled(id, true);
    }
    settings.stack_folders = vec![r"C:\Users\Public\Downloads".to_owned()];
    let mut eff = EffectiveMetrics::for_monitor(&settings, 1920.0, 1.0);
    assert!(eff.width_dips.is_none());
    let live_content = 1500.0;
    eff.live_rest_content_dips = Some(live_content);
    let (win_w, _) = compute_window_dips_with(&settings, 6, 1920.0, &eff);
    assert!(
        win_w >= live_content + 24.0,
        "window ({win_w}) must hold the live strip ({live_content}) without scrolling"
    );
    eff.live_rest_content_dips = Some(5000.0);
    let (capped, _) = compute_window_dips_with(&settings, 6, 1920.0, &eff);
    assert!((1920.0 - 16.0..=1920.0).contains(&capped));
}

/// Settings reload must size the window from the *new* widget/stack set,
/// and a widget-set change at runtime must re-size it too.
#[test]
fn settings_reload_syncs_widget_and_stack_visuals_before_sizing() {
    let code = dock_production_sources();
    let reload = code
        .find("fn apply_settings_snapshot(")
        .expect("reload handler");
    let body = &code[reload..];
    let body = &body[..body.find("\n    fn ").unwrap_or(body.len())];
    let widgets = body
        .find("self.sync_widget_visuals()")
        .expect("widget sync");
    let stacks = body.find("self.stack_visuals_stale()").expect("stack sync");
    let bounds = body.find("self.sync_window_bounds()").expect("bounds");
    assert!(widgets < bounds && stacks < bounds);
    for reset in [
        "let preserved_scroll = self.scroll_target.max(0.0);",
        "let clamped_scroll = preserved_scroll.clamp(0.0, max_scroll);",
        "self.hovered_widget = None",
        "self.hovered_stack = None",
        "self.hovered_idx = None",
        "self.tooltip_cache = None",
        "self.tooltip_node.hide()",
    ] {
        assert!(body.contains(reset), "reload must keep `{reset}`");
    }
    assert!(
        !body.contains("self.scroll_offset = 0.0"),
        "reload must preserve & clamp scroll position instead of snapping back to 0"
    );
    let refresh = code.find("fn refresh_widgets_inner(").expect("refresh");
    let refresh_body = &code[refresh..];
    let refresh_body =
        &refresh_body[..refresh_body.find("\n    fn ").unwrap_or(refresh_body.len())];
    assert!(refresh_body.contains("let ordering = self.content_order_drag.is_some()"));
    let sync = refresh_body
        .find("let structure_changed = !ordering && self.sync_widget_visuals()")
        .expect("widget structure is reconciled outside an active drag");
    let resize = refresh_body
        .find("if width_changed || structure_changed")
        .expect("size or structure changes resize the dock");
    let bounds = refresh_body
        .find("self.sync_window_bounds()")
        .expect("bounds");
    assert!(sync < resize && resize < bounds);
}

#[test]
fn chip_reuse_follows_ids_through_removal_reorder_and_addition() {
    let chips = |ids: &[&str]| -> Vec<(String, usize)> {
        ids.iter()
            .enumerate()
            .map(|(index, id)| ((*id).to_owned(), index))
            .collect()
    };
    let reuse = |previous: Vec<(String, usize)>, next: &[&str]| -> Vec<Option<usize>> {
        visual::reuse_by_id(previous, next, |chip| chip.0.as_str())
            .into_iter()
            .map(|chip| chip.map(|(_, index)| index))
            .collect()
    };
    let previous = ["clock", "weather", "stats"];
    assert_eq!(
        reuse(chips(&previous), &["clock", "stats"]),
        [Some(0), Some(2)]
    );
    assert_eq!(
        reuse(chips(&previous), &["stats", "notes", "clock"]),
        [Some(2), None, Some(0)]
    );
    // One item never serves two places.
    assert_eq!(
        reuse(chips(&previous), &["clock", "clock"]),
        [Some(0), None]
    );
    assert_eq!(reuse(chips(&previous), &[]), []);
}

/// Repaints are refused while the menu guard is held, so the handler has to
/// finish them after the guard is gone.
#[test]
fn menu_commands_repaint_the_chips_once_the_menu_guard_is_released() {
    let code = dock_production_sources();
    let handler = code
        .find("fn handle_rbutton_up(&mut self, mx: f32, my: f32)")
        .expect("right-click handler");
    let body = &code[handler..];
    let body = &body[..body.find("\n    fn ").expect("next function")];
    let guarded = body
        .find("this.handle_rbutton_up_at(mx, my);\n        });")
        .expect("the guarded menu ends here");
    let repaint = body
        .find("self.refresh_widgets_interaction()")
        .expect("pending chips repaint");
    let commit = body.find("self.update_visuals()").expect("commit");
    assert!(guarded < repaint && repaint < commit);
}

/// WIDGET-02/ALLOC-06: one refresh builds each widget's chip spec once and
/// hands it to both the measured-width and the paint pass.
#[test]
fn widget_refresh_builds_each_chip_spec_once() {
    let code = dock_production_sources();
    let refresh = code.find("fn refresh_widgets_inner(").expect("refresh");
    let body = &code[refresh..];
    let body = &body[..body.find("\n    fn ").unwrap_or(body.len())];
    let pass = body
        .find("let specs = self.chip_spec_pass();")
        .expect("the refresh builds one spec pass");
    let widths = body
        .find("self.measured_widget_widths_with(Some(&specs))")
        .expect("the width pass reuses the specs");
    let paint = body
        .find("self.paint_dock_widget_chip_with_spec(index, spec)")
        .expect("the paint pass reuses the specs");
    assert!(pass < widths && widths < paint);
    assert_eq!(
        body.matches("self.chip_spec_pass()").count(),
        1,
        "a refresh must not build a second spec pass"
    );
    assert!(
        !body[pass..].contains("self.measured_widget_widths()"),
        "the main refresh path must not measure through a second spec build"
    );
}

/// WIDGET-02/ALLOC-06: the pass materializes every widget exactly once, and a
/// later pass reflects a changed telemetry input instead of replaying a cache.
#[test]
fn chip_spec_pass_materializes_each_widget_once_and_tracks_inputs() {
    let runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    let ids = ["clock", "weather", "stats"];
    let mut built = Vec::new();
    let first = visual::chip_specs_for_pass(ids, |id| {
        built.push(id);
        runtime.chip_spec(id, &settings, true)
    });
    assert_eq!(built, ids, "each widget is materialized exactly once");
    assert_eq!(first.len(), ids.len());

    runtime.weather.lock().expect("weather cache").temp_c = "42".to_owned();
    let second =
        visual::chip_specs_for_pass(["weather"], |id| runtime.chip_spec(id, &settings, true));
    assert_ne!(
        format!("{:?}", first[1]),
        format!("{:?}", second[0]),
        "a changed input must reach the next pass, not a stale cached spec"
    );
}

#[test]
fn scroll_chevrons_inset_the_content_clip_only_while_shown() {
    assert_eq!(scroll_chevron_insets(false, false), (0.0, 0.0));
    assert_eq!(
        scroll_chevron_insets(true, false),
        (SCROLL_EDGE_W_DIPS, 0.0)
    );
    assert_eq!(
        scroll_chevron_insets(false, true),
        (0.0, SCROLL_EDGE_W_DIPS)
    );
    assert_eq!(
        scroll_chevron_insets(true, true),
        (SCROLL_EDGE_W_DIPS, SCROLL_EDGE_W_DIPS)
    );
}

#[test]
fn stack_flyout_titles_drop_shortcut_extensions() {
    assert_eq!(
        stack_entry_display_name("T3 Code (Beta).lnk"),
        "T3 Code (Beta)"
    );
    assert_eq!(
        stack_entry_display_name("GitHub Copilot.LNK"),
        "GitHub Copilot"
    );
    assert_eq!(stack_entry_display_name("Speedtest.lnk"), "Speedtest");
    assert_eq!(stack_entry_display_name("Docs.Url"), "Docs");
    assert_eq!(
        stack_entry_display_name("Türkçe Kısayol.lnk"),
        "Türkçe Kısayol"
    );
    // Other files and degenerate names are untouched.
    assert_eq!(stack_entry_display_name("report.pdf"), "report.pdf");
    assert_eq!(stack_entry_display_name("notes.lnk.txt"), "notes.lnk.txt");
    assert_eq!(stack_entry_display_name(".lnk"), ".lnk");
    assert_eq!(stack_entry_display_name("Sub"), "Sub");
}

#[test]
fn oled_auto_triggers_switch_the_dock_to_true_black() {
    let mut settings = DockSettings {
        dock_background: SurfaceBackground::Glass,
        ..DockSettings::default()
    };
    // Triggers off: inputs are ignored.
    assert_eq!(
        effective_dock_background(&settings, true, true),
        SurfaceBackground::Glass
    );
    settings.oled_auto_trigger_enabled = true;
    assert_eq!(
        effective_dock_background(&settings, true, false),
        SurfaceBackground::TrueBlack
    );
    assert_eq!(
        effective_dock_background(&settings, false, true),
        SurfaceBackground::Glass
    );
    settings.oled_auto_trigger_enabled = false;
    settings.oled_auto_on_night_light = true;
    assert_eq!(
        effective_dock_background(&settings, false, true),
        SurfaceBackground::TrueBlack
    );
    assert_eq!(
        effective_dock_background(&settings, false, false),
        SurfaceBackground::Glass
    );
}

#[test]
fn oled_low_battery_trigger_requires_enabled_threshold_and_battery() {
    use crate::dock::visual::oled_low_battery_trigger;

    assert!(!oled_low_battery_trigger(false, 20, true, false, 10));
    assert!(!oled_low_battery_trigger(true, 0, true, false, 10));
    assert!(!oled_low_battery_trigger(true, 20, false, false, 10));
    assert!(!oled_low_battery_trigger(true, 20, true, true, 10));
    assert!(!oled_low_battery_trigger(true, 20, true, false, 21));
    assert!(oled_low_battery_trigger(true, 20, true, false, 20));
    assert!(oled_low_battery_trigger(true, 20, true, false, 0));
}

#[test]
fn oled_night_light_trigger_needs_enabled_and_known_on() {
    use crate::dock::visual::oled_night_light_trigger;

    assert!(!oled_night_light_trigger(false, Some(true)));
    assert!(!oled_night_light_trigger(true, None));
    assert!(!oled_night_light_trigger(true, Some(false)));
    assert!(oled_night_light_trigger(true, Some(true)));
}

#[test]
fn theme_frame_action_only_rebuilds_a_new_settled_generation() {
    use crate::dock::visual::{ThemeFrameAction, theme_frame_action};

    assert_eq!(
        theme_frame_action(false, true, Some(7), 7),
        ThemeFrameAction::None,
        "an unchanged generation must not rebuild"
    );
    assert_eq!(
        theme_frame_action(false, true, None, 7),
        ThemeFrameAction::Rebuild,
        "a dock that never painted the generation rebuilds once"
    );
    assert_eq!(
        theme_frame_action(false, true, Some(6), 7),
        ThemeFrameAction::Rebuild,
        "a palette change (new generation) rebuilds"
    );
    assert_eq!(
        theme_frame_action(true, true, Some(7), 7),
        ThemeFrameAction::Repaint,
        "a running transition repaints even on the same generation"
    );
    assert_eq!(
        theme_frame_action(true, true, None, 7),
        ThemeFrameAction::Repaint
    );
    assert_eq!(
        theme_frame_action(false, false, None, 7),
        ThemeFrameAction::None,
        "a hidden dock defers its final rebuild"
    );
    assert_eq!(
        theme_frame_action(true, false, None, 7),
        ThemeFrameAction::None
    );
}

#[test]
fn effective_pill_height_matches_the_live_decision() {
    let settings = DockSettings::default();
    assert_eq!(
        effective_pill_height_for(&settings, &EffectiveMetrics::default()),
        pill_height_dips(&settings),
        "without a height override the constructor and live path agree"
    );
    let effective = EffectiveMetrics {
        height_dips: Some(72.0),
        ..EffectiveMetrics::default()
    };
    assert_eq!(effective_pill_height_for(&settings, &effective), 72.0);
}

#[test]
fn icon_bubble_radius_follows_corner_style() {
    use opentaskbar_core::settings::DockCornerStyle;

    let mut settings = DockSettings {
        dock_corner_style: DockCornerStyle::Capsule,
        ..DockSettings::default()
    };
    assert_eq!(icon_bubble_radius(&settings, 40, 1.0), 20.0);
    settings.active_shell_preset = Some("os26_liquid_glass".to_owned());
    assert_eq!(icon_bubble_radius(&settings, 40, 1.0), 15.0);
    settings.active_shell_preset = None;
    settings.dock_corner_style = DockCornerStyle::Subtle;
    assert_eq!(icon_bubble_radius(&settings, 40, 2.0), 14.0);
}

#[test]
fn compute_target_fps_respects_animation_fps_cap() {
    let mut settings = DockSettings {
        animations_enabled: true,
        focus_mode: false,
        animation_fps: None,
        animation_fps_cap: 0,
        ..DockSettings::default()
    };
    // Unlimited: follow the native refresh (DwmFlush pacing).
    assert_eq!(target_fps_for_hz(&settings, 144), 0);
    settings.animation_fps_cap = 60;
    assert_eq!(target_fps_for_hz(&settings, 144), 60);
    settings.animation_fps_cap = 120;
    assert_eq!(target_fps_for_hz(&settings, 60), 0, "cap above refresh");
    settings.animation_fps_cap = 30;
    settings.animation_fps = Some(90);
    assert_eq!(target_fps_for_hz(&settings, 144), 30, "lower limit wins");
    // The real entry point (an unknown device reports 60 Hz) honours the cap too.
    assert_eq!(DockState::compute_target_fps(&settings, ""), 30);
    settings.animations_enabled = false;
    assert_eq!(DockState::compute_target_fps(&settings, ""), 0);
    assert_eq!(apply_fps_cap(240, &DockSettings::default()), 240);
}

#[test]
fn burn_in_shift_cycles_one_pixel_steps_only_when_enabled() {
    let mut settings = DockSettings::default();
    assert_eq!(burn_in_shift_px(&settings, 999), (0, 0));
    settings.burn_in_shift_enabled = true;
    settings.burn_in_shift_minutes = 30;
    assert_eq!(burn_in_shift_px(&settings, 0), (0, 0));
    assert_eq!(burn_in_shift_px(&settings, 30), (1, 0));
    assert_eq!(burn_in_shift_px(&settings, 65), (1, 1));
    assert_eq!(burn_in_shift_px(&settings, 30 * 8), (0, 0), "cycle wraps");
    for minutes in 0..600 {
        let (dx, dy) = burn_in_shift_px(&settings, minutes);
        assert!(dx.abs() <= 1 && dy.abs() <= 1);
    }
}

#[test]
fn shrink_priority_compacts_lowest_priority_widgets_first() {
    let widths = [("clock", 120.0), ("media", 314.0), ("weather", 168.0)];
    assert_eq!(widget_shrink_factors(&widths, 0.0, 0, 1.0, 0.0).len(), 0);
    assert_eq!(
        widget_shrink_factors(&widths, f32::NAN, 0, 1.0, 0.0).len(),
        0
    );
    // A small overflow compacts only Media (priority 10) at the 0.84 scale.
    let small = widget_shrink_factors(&widths, 20.0, 0, 1.0, 0.0);
    assert_eq!(small.len(), 1);
    assert!((small["media"] - 0.84).abs() < 0.001);
    // A larger overflow continues with Weather (15) before Clock (80).
    let large = widget_shrink_factors(&widths, 70.0, 0, 1.0, 0.0);
    assert!(large.contains_key("media") && large.contains_key("weather"));
    assert!(!large.contains_key("clock"));
    // Positive bias compacts harder; negative bias is gentler and protects Clock.
    let hard = widget_shrink_factors(&widths, 20.0, 5, 1.0, 0.0);
    assert!(hard["media"] < 0.84);
    let gentle = widget_shrink_factors(&widths, 10_000.0, -3, 1.0, 0.0);
    assert!(gentle.values().all(|scale| *scale > 0.84));
    assert!(!gentle.contains_key("clock"), "priority 80 > ceiling 76");
}

#[test]
fn full_density_widgets_are_excluded_from_automatic_overflow_shrinking() {
    use opentaskbar_core::settings::WidgetDensityMode;

    let widths = [("clock", 120.0), ("media", 314.0), ("weather", 168.0)];
    let mut settings = DockSettings {
        global_widget_density: WidgetDensityMode::Full,
        ..DockSettings::default()
    };
    settings
        .widget_density_overrides
        .insert("Media".to_owned(), WidgetDensityMode::Compact);

    let candidates = widget_shrink_candidates(&settings, &widths);
    assert_eq!(candidates, [("media", 314.0)]);
    let factors = widget_shrink_factors(&candidates, 40.0, 0, 1.0, 0.0);
    assert!(factors.contains_key("media"));
    assert!(!factors.contains_key("clock"));
    assert!(!factors.contains_key("weather"));
}

#[test]
fn audio_overflow_keeps_the_percentage_label_readable() {
    let scales = widget_shrink_factors(&[("audio", 84.0)], 10_000.0, 0, 1.0, 0.0);
    assert_eq!(scales.get("audio"), Some(&0.90));
}

#[test]
fn aumid_first_grouping_separates_hosted_uwp_apps_and_upgrades_identity() {
    let settings_aumid =
        "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
    let calc_aumid = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";
    let host_exe = r"C:\Windows\System32\ApplicationFrameHost.exe";

    let settings_win = RunningWindow {
        hwnd: 501,
        pid: 1001,
        title: "Settings".into(),
        exe_path: host_exe.into(),
        aumid: settings_aumid.into(),
        is_foreground: true,
    };
    let calc_win = RunningWindow {
        hwnd: 502,
        pid: 1002,
        title: "Calculator".into(),
        exe_path: host_exe.into(),
        aumid: calc_aumid.into(),
        is_foreground: false,
    };

    // Even with AggregateByExecutablePath enabled, distinct UWP AUMIDs on
    // ApplicationFrameHost.exe must NEVER collapse into one slot.
    assert_ne!(
        running_group_key(&settings_win, false),
        running_group_key(&calc_win, false)
    );
    assert_ne!(
        running_group_key(&settings_win, true),
        running_group_key(&calc_win, true)
    );

    let settings_pin = PinnedApp {
        name: "Settings".into(),
        launch_path: format!(r"shell:AppsFolder\{settings_aumid}"),
        target_exe: None,
        aumid: Some(settings_aumid.into()),
        icon_source: format!(r"shell:AppsFolder\{settings_aumid}"),
    };

    let slots = build_slots_for(
        &[settings_pin],
        &[settings_win, calc_win.clone()],
        &[],
        &DockSettings::default(),
    );
    assert_eq!(slots.len(), 2, "Settings pin + separate Calculator slot");
    assert!(slots[0].pinned);
    assert_eq!(slots[0].windows.len(), 1);
    assert_eq!(slots[0].windows[0].hwnd, 501);
    assert_eq!(
        slots[0].icon_source,
        format!(r"shell:AppsFolder\{settings_aumid}")
    );
    assert_eq!(slots[0].rep_hwnd, Some(501));

    assert!(!slots[1].pinned);
    assert_eq!(slots[1].windows.len(), 1);
    assert_eq!(slots[1].windows[0].hwnd, 502);
    assert_eq!(slots[1].label, "Calculator");
    assert_eq!(
        slots[1].icon_source,
        format!(r"shell:AppsFolder\{calc_aumid}")
    );
    assert_eq!(
        slot_pin_target(&slots[1], |_, _, _, _| None),
        Some(format!(r"shell:AppsFolder\{calc_aumid}"))
    );

    // Identity upgrade: an unattached ApplicationFrameHost window starts with empty AUMID,
    // then attaches its CoreWindow and acquires its real AUMID on the next poll.
    let unattached = RunningWindow {
        hwnd: 777,
        pid: 2001,
        title: "Calculator".into(),
        exe_path: host_exe.into(),
        aumid: "".into(),
        is_foreground: false,
    };
    let initial = build_slots_for(&[], &[unattached], &[], &DockSettings::default());
    assert_eq!(initial.len(), 1);
    assert!(initial[0].aumid.is_none());

    let attached = RunningWindow {
        hwnd: 777,
        pid: 2001,
        title: "Calculator".into(),
        exe_path: host_exe.into(),
        aumid: calc_aumid.into(),
        is_foreground: true,
    };
    let upgraded = build_slots_for(&[], &[attached], &initial, &DockSettings::default());
    assert_eq!(upgraded.len(), 1);
    assert_eq!(upgraded[0].aumid.as_deref(), Some(calc_aumid));
    assert_eq!(
        upgraded[0].icon_source,
        format!(r"shell:AppsFolder\{calc_aumid}")
    );
    assert_eq!(
        upgraded[0].icon_candidates,
        vec![format!(r"shell:AppsFolder\{calc_aumid}")]
    );
}

#[test]
fn slot_icon_representative_is_stable_when_foreground_window_changes() {
    // Regression: with multiple windows, the dock icon must not follow the
    // foreground (secondary) window's icon; the representative window stays
    // the earliest-created one while it exists.
    let main = RunningWindow {
        hwnd: 501,
        pid: 1001,
        title: "Main".into(),
        exe_path: r"C:\Apps\Main.exe".into(),
        aumid: "".into(),
        is_foreground: false,
    };
    let mut secondary = main.clone();
    secondary.hwnd = 502;
    secondary.title = "Secondary".into();
    secondary.is_foreground = true;

    let slots = build_slots_for(
        &[],
        &[secondary.clone(), main.clone()],
        &[],
        &DockSettings::default(),
    );
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].rep_hwnd, Some(501));
    let icon_key = slot_icon_key(&slots[0]).unwrap();
    assert!(icon_key.starts_with("hwnd:501:"));

    // Foreground flips to the main window; representative must not move.
    let mut flipped = vec![main, secondary];
    flipped[0].is_foreground = true;
    flipped[1].is_foreground = false;
    let rebuilt = build_slots_for(&[], &flipped, &slots, &DockSettings::default());
    assert_eq!(rebuilt.len(), 1);
    assert_eq!(rebuilt[0].rep_hwnd, Some(501));
    assert_eq!(slot_icon_key(&rebuilt[0]).unwrap(), icon_key);
}

#[test]
fn icon_retry_backoff_caps_attempts_and_resets_when_candidates_improve() {
    let t0 = Instant::now();
    let initial_sig = vec![r"C:\Windows\System32\ApplicationFrameHost.exe".to_owned()];

    assert!(IconRetryState::should_attempt(None, &initial_sig, t0));

    // Failure 1 -> wait 1.5s.
    let r1 = IconRetryState::record_failure(None, initial_sig.clone(), t0);
    assert_eq!(r1.attempts, 1);
    assert!(!IconRetryState::should_attempt(
        Some(&r1),
        &initial_sig,
        t0 + Duration::from_millis(1_499)
    ));
    assert!(IconRetryState::should_attempt(
        Some(&r1),
        &initial_sig,
        t0 + Duration::from_millis(1_500)
    ));

    // Failure 2 -> wait 5s, Failure 3 -> wait 15s, Failure 4 -> wait 45s.
    let t1 = t0 + Duration::from_millis(1_500);
    let r2 = IconRetryState::record_failure(Some(&r1), initial_sig.clone(), t1);
    assert_eq!(r2.attempts, 2);
    assert!(!IconRetryState::should_attempt(
        Some(&r2),
        &initial_sig,
        t1 + Duration::from_millis(4_999)
    ));
    assert!(IconRetryState::should_attempt(
        Some(&r2),
        &initial_sig,
        t1 + Duration::from_millis(5_000)
    ));

    let t2 = t1 + Duration::from_millis(5_000);
    let r3 = IconRetryState::record_failure(Some(&r2), initial_sig.clone(), t2);
    assert_eq!(r3.attempts, 3);
    assert!(IconRetryState::should_attempt(
        Some(&r3),
        &initial_sig,
        t2 + Duration::from_millis(15_000)
    ));

    let t3 = t2 + Duration::from_millis(15_000);
    let r4 = IconRetryState::record_failure(Some(&r3), initial_sig.clone(), t3);
    assert_eq!(r4.attempts, 4);
    assert!(!IconRetryState::should_attempt(
        Some(&r4),
        &initial_sig,
        t3 + Duration::from_millis(44_999)
    ));
    assert!(IconRetryState::should_attempt(
        Some(&r4),
        &initial_sig,
        t3 + Duration::from_millis(45_000)
    ));

    // Failure 5 (after the 4th retry) exceeds the retry cap and stops retrying.
    let t4 = t3 + Duration::from_millis(45_000);
    let r5 = IconRetryState::record_failure(Some(&r4), initial_sig.clone(), t4);
    assert_eq!(r5.attempts, 5);
    assert!(!IconRetryState::should_attempt(
        Some(&r5),
        &initial_sig,
        t4 + Duration::from_secs(3600)
    ));

    // Only a slot without any icon keeps asking, and then rarely.
    assert!(!r5.blank_retry_due(r5.next_retry + ICON_BLANK_RETRY_INTERVAL / 2));
    assert!(r5.blank_retry_due(r5.next_retry + ICON_BLANK_RETRY_INTERVAL));
    let r6 = IconRetryState::record_failure(
        Some(&r5),
        initial_sig.clone(),
        r5.next_retry + ICON_BLANK_RETRY_INTERVAL,
    );
    assert!(!r6.blank_retry_due(r6.next_retry + ICON_BLANK_RETRY_INTERVAL / 2));

    // As soon as the slot's candidates improve, retry eligibility resets immediately.
    let improved_sig =
        vec![r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_owned()];
    assert!(IconRetryState::should_attempt(Some(&r5), &improved_sig, t4));
    let reset = IconRetryState::record_failure(Some(&r5), improved_sig, t4);
    assert_eq!(reset.attempts, 1);
}

#[test]
fn icon_failures_survive_polls_until_the_identity_changes() {
    let list = |specs: &[&str]| specs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let failed = |specs: &[&str]| IconRetryState::record_failure(None, list(specs), Instant::now());
    // An icon without candidates loads from its bare source; that failure used to be
    // forgotten on every poll, which restarted the load without end.
    assert!(failed(&["app.exe"]).applies_to(&[], "app.exe"));
    assert!(!failed(&["old.exe"]).applies_to(&[], "app.exe"));
    let candidates = list(&["shell", "app.exe"]);
    assert!(failed(&["shell"]).applies_to(&candidates, "shell"));
    assert!(failed(&["shell", "app.exe"]).applies_to(&candidates, "shell"));
    assert!(!failed(&["app.exe"]).applies_to(&candidates, "shell"));
}

#[test]
fn stack_row_ids_stay_stable_when_async_refresh_inserts_new_items() {
    let mut ids = StackRowIds::new();
    let a_id = ids.id_for(r"C:\Downloads\alpha.pdf");
    let b_id = ids.id_for(r"C:\Downloads\beta.zip");
    // Async refresh prepends a new file at index 0; existing paths keep their IDs.
    let new_id = ids.id_for(r"C:\Downloads\newest.png");
    assert_ne!(new_id, a_id);
    assert_ne!(new_id, b_id);
    assert_eq!(ids.id_for(r"c:\downloads\alpha.pdf"), a_id);
    assert_eq!(ids.id_for(r"C:\Downloads\beta.zip"), b_id);
    assert_eq!(
        ids.path_for(a_id),
        Some(Path::new(r"C:\Downloads\alpha.pdf"))
    );
    assert_eq!(
        ids.path_for(b_id),
        Some(Path::new(r"C:\Downloads\beta.zip"))
    );
    assert_eq!(
        ids.path_for(new_id),
        Some(Path::new(r"C:\Downloads\newest.png"))
    );
}

#[test]
fn folder_snapshot_cache_caches_failures_and_drops_stale_generations() {
    let mut cache = FolderSnapshotCache::default();
    let path = r"C:\Missing\Unmounted";
    let key = canonical_folder_key(path);
    let t0 = Instant::now();

    let gen0 = cache.mark_in_flight(path).expect("cold scan starts");
    assert_eq!(cache.mark_in_flight(path), None, "dedupes in-flight scan");

    // Failed/unreadable scan records a fresh failure timestamp so hover does not loop.
    assert!(cache.complete(FolderSnapshotResult {
        key: key.clone(),
        generation: gen0,
        entries: None,
        total_count: 0,
        refreshed_at: t0,
    }));
    let snap = cache.get(path).expect("failed scan is cached");
    assert!(snap.entries.is_none());
    assert_eq!(snap.total_count, None);
    assert!(snap.is_fresh(t0));
    assert!(!snap.in_flight);

    // Start a refresh, then invalidate (e.g. file drop) and start a newer generation.
    let gen_old = cache.mark_in_flight(path).expect("refresh starts");
    cache.invalidate(path);
    let gen_new = cache
        .mark_in_flight(path)
        .expect("post-invalidation scan starts");
    assert_ne!(gen_old, gen_new);

    let fresh_entry = layout::StackEntry {
        path: r"C:\Missing\Unmounted\dropped.txt".into(),
        name: "dropped.txt".into(),
        is_dir: false,
        modified_secs: 100,
    };
    assert!(cache.complete(FolderSnapshotResult {
        key: key.clone(),
        generation: gen_new,
        entries: Some(vec![fresh_entry]),
        total_count: 1,
        refreshed_at: t0 + Duration::from_millis(50),
    }));

    // Late completion from the invalidated generation must be ignored.
    assert!(!cache.complete(FolderSnapshotResult {
        key,
        generation: gen_old,
        entries: Some(Vec::new()),
        total_count: 0,
        refreshed_at: t0 + Duration::from_millis(100),
    }));
    let current = cache.get(path).expect("fresh snapshot preserved");
    assert_eq!(current.total_count, Some(1));
    assert_eq!(current.entries.as_ref().map(Vec::len), Some(1));
}

#[test]
fn chrome_profiles_and_web_apps_keep_distinct_slots_with_default_settings() {
    let exe = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
    let default_window = RunningWindow {
        hwnd: 101,
        pid: 4001,
        title: "Default profile".into(),
        exe_path: exe.into(),
        aumid: "Chrome".into(),
        is_foreground: false,
    };
    let profile_window = RunningWindow {
        hwnd: 102,
        aumid: "Chrome.UserData.Profile6".into(),
        is_foreground: true,
        ..default_window.clone()
    };
    let second_profile_window = RunningWindow {
        hwnd: 103,
        is_foreground: false,
        ..profile_window.clone()
    };
    let web_app_window = RunningWindow {
        hwnd: 104,
        aumid: "Chrome._crx_example.UserData.Profile6".into(),
        ..default_window.clone()
    };
    let windows = vec![
        default_window,
        profile_window,
        second_profile_window,
        web_app_window,
    ];
    let settings = DockSettings::default();
    let slots = build_slots_for(&[], &windows, &[], &settings);
    assert_eq!(slots.len(), 3);
    assert_eq!(slots[0].hwnds(), vec![101]);
    assert_eq!(slots[1].hwnds(), vec![102, 103]);
    assert!(slots[1].is_foreground);
    assert_eq!(slots[2].hwnds(), vec![104]);
    let profile_target = r"C:\Users\Test\Profile 6 - Chrome.lnk";
    assert_eq!(
        slot_pin_target(&slots[1], |path, id, hwnd, pid| {
            assert_eq!(path, exe);
            assert_eq!(id, "Chrome.UserData.Profile6");
            assert_eq!((hwnd, pid), (102, 4001));
            Some(profile_target.to_owned())
        })
        .as_deref(),
        Some(profile_target)
    );
    assert_eq!(slot_pin_target(&slots[1], |_, _, _, _| None), None);
    assert_eq!(
        slot_pin_target(&slots[0], |_, _, _, _| None).as_deref(),
        Some(slots[0].launch_path.as_str())
    );
    assert_eq!(
        slot_pin_target(&slots[2], |_, id, _, _| {
            assert_eq!(id, "Chrome._crx_example.UserData.Profile6");
            Some(r"C:\Users\Test\Chrome app.lnk".to_owned())
        })
        .as_deref(),
        Some(r"C:\Users\Test\Chrome app.lnk")
    );
    let icon_keys: Vec<_> = slots
        .iter()
        .map(|slot| slot_icon_key(slot).unwrap())
        .collect();
    assert_eq!(icon_keys[0], "hwnd:101:chrome");
    assert_eq!(icon_keys[1], "hwnd:102:chrome.userdata.profile6");
    assert_eq!(
        icon_keys[2],
        "hwnd:104:chrome._crx_example.userdata.profile6:Default profile"
    );

    // The runtime avatar overlay must cover the avatar already embedded in
    // each live profile icon, even when the artwork is scaled or animated.
    let icon_rect = (20.0, 40.0, 60.0, 48.0);
    for slot in &slots {
        assert_eq!(
            chrome_profile_overlay_rect(slot, icon_rect, true),
            Some((50.0, 40.0, 30.0, 24.0))
        );
        assert_eq!(
            chrome_profile_overlay_rect(slot, icon_rect, false),
            Some((50.0, 64.0, 30.0, 24.0))
        );
    }
    let mut other_app = slots[0].clone();
    other_app.icon_candidates = vec![r"C:\Apps\other.exe".into()];
    assert_eq!(
        chrome_profile_overlay_rect(&other_app, icon_rect, true),
        None
    );
    let mut grouped = slots[0].clone();
    grouped.group_index = Some(0);
    assert_eq!(chrome_profile_overlay_rect(&grouped, icon_rect, true), None);

    let mut switched = windows.clone();
    switched[0].is_foreground = true;
    switched[1].is_foreground = false;
    switched.reverse();
    let rebuilt = build_slots_for(&[], &switched, &slots, &settings);
    assert!(rebuilt[0].is_foreground);
    assert!(!rebuilt[1].is_foreground);
    assert_eq!(
        rebuilt
            .iter()
            .map(|slot| slot_icon_key(slot).unwrap())
            .collect::<Vec<_>>(),
        icon_keys
    );

    let default_pin = PinnedApp {
        name: "Google Chrome".into(),
        launch_path: exe.into(),
        target_exe: Some(exe.into()),
        aumid: None,
        icon_source: exe.into(),
    };
    let profile_pin = PinnedApp {
        name: "Profile 6".into(),
        launch_path: r"C:\Users\Test\Profile 6 - Chrome.lnk".into(),
        aumid: Some("Chrome.UserData.Profile6".into()),
        ..default_pin.clone()
    };
    let slots = build_slots_for(
        &[default_pin.clone(), profile_pin.clone()],
        &windows,
        &[],
        &settings,
    );
    assert_eq!(slots.len(), 3);
    assert_eq!(slots[0].hwnds(), vec![101]);
    assert_eq!(slots[1].hwnds(), vec![102, 103]);
    assert_eq!(slots[2].hwnds(), vec![104]);
    assert!(!slots[2].pinned);

    // The profile pin must stay idle when only the other identities are running.
    let slots = build_slots_for(
        &[profile_pin],
        &[windows[0].clone(), windows[3].clone()],
        &[],
        &settings,
    );
    assert_eq!(slots.len(), 3);
    assert!(slots[0].pinned);
    assert_eq!(slots[0].windows.len(), 0);
    assert_eq!(slots[1].hwnds(), vec![101]);
    assert_eq!(slots[2].hwnds(), vec![104]);

    // A legacy executable-only pin must not claim a different profile or PWA.
    let slots = build_slots_for(&[default_pin], &windows[1..], &[], &settings);
    assert_eq!(slots.len(), 3);
    assert_eq!(slots[0].windows.len(), 0);
    assert_eq!(slots[1].hwnds(), vec![102, 103]);
    assert_eq!(slots[2].hwnds(), vec![104]);
}

#[test]
fn deterministic_pin_matching_chrome_and_pwa_never_swap() {
    let chrome_exe = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
    let pwa_aumid = "Chrome._crx_pwadeterministic123";

    let chrome_pin = PinnedApp {
        name: "Google Chrome".into(),
        launch_path: r"C:\Users\Test\Chrome.lnk".into(),
        target_exe: Some(chrome_exe.into()),
        aumid: None,
        icon_source: chrome_exe.into(),
    };
    let pwa_pin = PinnedApp {
        name: "Docs PWA".into(),
        launch_path: r"C:\Users\Test\DocsPWA.lnk".into(),
        target_exe: Some(chrome_exe.into()),
        aumid: Some(pwa_aumid.into()),
        icon_source: r"C:\Users\Test\DocsPWA.lnk".into(),
    };

    let chrome_win_with_aumid = RunningWindow {
        hwnd: 101,
        pid: 4001,
        title: "New Tab - Google Chrome".into(),
        exe_path: chrome_exe.into(),
        aumid: "Chrome".into(),
        is_foreground: true,
    };
    let chrome_win_no_aumid = RunningWindow {
        hwnd: 102,
        pid: 4001,
        title: "DevTools - Google Chrome".into(),
        exe_path: chrome_exe.into(),
        aumid: "".into(),
        is_foreground: false,
    };
    let pwa_win = RunningWindow {
        hwnd: 103,
        pid: 4002,
        title: "Docs".into(),
        exe_path: chrome_exe.into(),
        aumid: pwa_aumid.into(),
        is_foreground: false,
    };

    // Test both pin orders to prove determinism and zero swapping.
    for pins in [
        vec![chrome_pin.clone(), pwa_pin.clone()],
        vec![pwa_pin.clone(), chrome_pin.clone()],
    ] {
        let slots = build_slots_for(
            &pins,
            &[
                pwa_win.clone(),
                chrome_win_with_aumid.clone(),
                chrome_win_no_aumid.clone(),
            ],
            &[],
            &{
                let mut settings = DockSettings::default();
                // Explicitly keep AUMID-first behavior for this pin-identity
                // test; normal docks aggregate same-exe windows by default.
                settings
                    .extra
                    .insert("AggregateByExecutablePath".into(), serde_json::json!(false));
                settings
            },
        );
        assert_eq!(slots.len(), 2, "no orphan duplicate Chrome icon");
        let chrome_slot = slots
            .iter()
            .find(|s| s.label == "Google Chrome")
            .expect("Chrome pin slot");
        let pwa_slot = slots
            .iter()
            .find(|s| s.label == "Docs PWA")
            .expect("PWA pin slot");
        assert_eq!(chrome_slot.hwnds(), vec![101, 102]);
        assert_eq!(pwa_slot.hwnds(), vec![103]);
    }
}

#[test]
fn chromium_icon_keys_only_rekey_titles_for_unpinned_pwas() {
    let chrome_exe = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
    let pwa_aumid = "Chrome._crx_example.UserData.Profile6";
    let browser_win = RunningWindow {
        hwnd: 301,
        pid: 4100,
        title: "Tab One - Google Chrome".into(),
        exe_path: chrome_exe.into(),
        aumid: "Chrome".into(),
        is_foreground: false,
    };
    let mut browser_win_tab_two = browser_win.clone();
    browser_win_tab_two.title = "Tab Two - Google Chrome".into();

    let pwa_win = RunningWindow {
        hwnd: 302,
        pid: 4101,
        title: "about:blank".into(),
        exe_path: chrome_exe.into(),
        aumid: pwa_aumid.into(),
        is_foreground: false,
    };
    let mut pwa_win_titled = pwa_win.clone();
    pwa_win_titled.title = "Docs".into();
    let mut pwa_win_empty = pwa_win.clone();
    pwa_win_empty.title = "".into();

    let pwa_pin = PinnedApp {
        name: "Docs PWA".into(),
        launch_path: r"C:\Users\Test\DocsPWA.lnk".into(),
        target_exe: Some(chrome_exe.into()),
        aumid: Some(pwa_aumid.into()),
        icon_source: r"C:\Users\Test\DocsPWA.ico".into(),
    };

    let settings = DockSettings::default();
    let unpinned_one = build_slots_for(&[], &[browser_win, pwa_win], &[], &settings);
    let unpinned_two = build_slots_for(&[], &[browser_win_tab_two, pwa_win_titled], &[], &settings);
    let unpinned_empty = build_slots_for(&[], &[pwa_win_empty], &[], &settings);

    assert_eq!(unpinned_one.len(), 2);
    assert_eq!(unpinned_two.len(), 2);
    // Ordinary browser tab title switches must keep the exact same icon key.
    assert_eq!(
        compute_slot_icon_key(&unpinned_one[0]).as_deref(),
        Some("hwnd:301:chrome")
    );
    assert_eq!(
        compute_slot_icon_key(&unpinned_two[0]).as_deref(),
        Some("hwnd:301:chrome")
    );
    // Unpinned PWA windows re-key when their title updates and omit empty titles.
    assert_eq!(
        compute_slot_icon_key(&unpinned_one[1]).as_deref(),
        Some("hwnd:302:chrome._crx_example.userdata.profile6:about:blank")
    );
    assert_eq!(
        compute_slot_icon_key(&unpinned_two[1]).as_deref(),
        Some("hwnd:302:chrome._crx_example.userdata.profile6:Docs")
    );
    assert_eq!(
        compute_slot_icon_key(&unpinned_empty[0]).as_deref(),
        Some("hwnd:302:chrome._crx_example.userdata.profile6")
    );

    // A pinned PWA keeps its pin artwork instead of switching to the window HWND icon.
    let pinned = build_slots_for(
        &[pwa_pin],
        &[RunningWindow {
            hwnd: 303,
            pid: 4102,
            title: "Docs".into(),
            exe_path: chrome_exe.into(),
            aumid: pwa_aumid.into(),
            is_foreground: false,
        }],
        &[],
        &settings,
    );
    assert_eq!(pinned.len(), 1);
    let expected_pin_source = pinned[0].icon_source.as_str();
    assert_ne!(expected_pin_source, "");
    assert!(!expected_pin_source.starts_with("hwnd:"));
    assert_eq!(
        compute_slot_icon_key(&pinned[0]).as_deref(),
        Some(expected_pin_source)
    );

    // Group members mirror the same pinned-PWA and browser-profile rules.
    let pwa_member = GroupMemberIcon {
        launch_path: pinned[0].launch_path.clone(),
        aumid: Some(pwa_aumid.into()),
        icon_source: r"C:\Users\Test\DocsPWA.ico".into(),
        icon_candidates: vec![r"C:\Users\Test\DocsPWA.ico".into(), chrome_exe.into()],
        rep_hwnd: Some(303),
        label: "Docs PWA".into(),
    };
    assert_eq!(
        group_member_icon_key(&pwa_member).as_deref(),
        Some(r"C:\Users\Test\DocsPWA.ico")
    );
    let browser_member = GroupMemberIcon {
        launch_path: chrome_exe.into(),
        aumid: Some("Chrome.UserData.Profile6".into()),
        icon_source: chrome_exe.into(),
        icon_candidates: vec![chrome_exe.into()],
        rep_hwnd: Some(301),
        label: "Chrome".into(),
    };
    assert_eq!(
        group_member_icon_key(&browser_member).as_deref(),
        Some("hwnd:301:chrome.userdata.profile6")
    );
}

#[test]
fn win32_pin_with_different_shortcut_aumid_matches_running_window_by_non_host_exe() {
    let code_exe = r"C:\Users\Test\AppData\Local\Programs\Microsoft VS Code\Code.exe";
    let vscode_pin = PinnedApp {
        name: "Visual Studio Code".into(),
        launch_path: r"C:\Users\Test\VSCode.lnk".into(),
        target_exe: Some(code_exe.into()),
        aumid: Some("Shortcut.VSCode.Custom".into()),
        icon_source: code_exe.into(),
    };
    let vscode_win = RunningWindow {
        hwnd: 201,
        pid: 5001,
        title: "mod.rs - OpenTaskbar".into(),
        exe_path: code_exe.into(),
        aumid: "Microsoft.VisualStudioCode".into(),
        is_foreground: true,
    };

    let slots = build_slots_for(&[vscode_pin], &[vscode_win], &[], &DockSettings::default());
    assert_eq!(
        slots.len(),
        1,
        "mismatched shortcut AUMID must not split into dead pin + duplicate"
    );
    assert!(slots[0].pinned);
    assert_eq!(slots[0].hwnds(), vec![201]);
}

#[test]
fn executable_path_normalization_preserves_extended_path_semantics() {
    assert_eq!(
        normalized_exe_path(r"C:\Apps\Contoso.exe"),
        normalized_exe_path(r"\\?\C:\Apps\Contoso.exe")
    );
    assert_eq!(
        normalized_exe_path(r"\\?\UNC\server\share\Contoso.exe"),
        normalized_exe_path(r"\\server\share\Contoso.exe")
    );
    assert_ne!(
        normalized_exe_path(r"C:\Apps.\Contoso.exe"),
        normalized_exe_path(r"\\?\C:\Apps.\Contoso.exe")
    );
}

#[test]
fn executable_path_normalization_matches_string_building_reference() {
    // The previous always-allocating implementation, kept as the reference.
    fn reference(path: &str) -> String {
        let trimmed = path.trim();
        let path = if trimmed.is_ascii() {
            trimmed.to_ascii_lowercase()
        } else {
            trimmed.to_lowercase()
        };
        let extended_unc = path
            .strip_prefix(r"\\?\unc\")
            .or_else(|| path.strip_prefix(r"\??\unc\"));
        if let Some(rest) = extended_unc {
            return if extended_path_segments_are_normalizable(rest) {
                format!(r"\\{rest}")
            } else {
                path
            };
        }
        if let Some(rest) = path
            .strip_prefix(r"\\?\")
            .or_else(|| path.strip_prefix(r"\??\"))
        {
            let is_drive_path =
                rest.as_bytes().get(1) == Some(&b':') && rest.as_bytes().get(2) == Some(&b'\\');
            return if is_drive_path && extended_path_segments_are_normalizable(rest) {
                rest.trim_end_matches('\\').to_owned()
            } else {
                path
            };
        }
        path.replace('/', "\\").trim_end_matches('\\').to_owned()
    }

    for case in [
        r"C:\Apps\Contoso.exe",
        r"\\?\C:\Apps\Contoso.exe",
        r"\??\C:\Apps\Contoso.exe",
        r"\\?\UNC\server\share\Contoso.exe",
        r"\??\UNC\server\share\Contoso.exe",
        r"\\server\share\Contoso.exe",
        r"C:\Apps.\Contoso.exe",
        r"\\?\C:\Apps.\Contoso.exe",
        r"C:/Apps/Contoso.exe",
        r"C:\Apps\Contoso.exe\\",
        r"  C:\Apps\Contoso.exe  ",
        r"C:\Games\Ðrαҡønÿεɭ.exe",
        r"C:\Apps\İstanbul.exe",
        "",
        "   ",
    ] {
        assert_eq!(
            normalized_exe_path(case).as_ref(),
            reference(case).as_str(),
            "case {case:?}"
        );
    }
    // The already-normal form is borrowed instead of copied.
    assert!(matches!(
        normalized_exe_path(r"c:\apps\contoso.exe"),
        std::borrow::Cow::Borrowed(r"c:\apps\contoso.exe")
    ));
}

#[test]
fn pinned_app_with_path_prefix_and_aumid_differences_stays_on_one_icon() {
    let app_exe = r"C:\Program Files\Contoso\App.exe";
    let app_pin = PinnedApp {
        name: "Contoso App".into(),
        launch_path: r"C:\Users\Test\Contoso App.lnk".into(),
        target_exe: Some(app_exe.into()),
        aumid: Some("Shortcut.Contoso".into()),
        icon_source: app_exe.into(),
    };
    let first_window = RunningWindow {
        hwnd: 211,
        pid: 5011,
        title: "Contoso document".into(),
        exe_path: r"\\?\C:\Program Files\Contoso\App.exe".into(),
        aumid: "Contoso.App".into(),
        is_foreground: true,
    };
    let second_window = RunningWindow {
        hwnd: 212,
        pid: 5011,
        title: "Contoso settings".into(),
        exe_path: app_exe.into(),
        aumid: "Contoso.App.Window".into(),
        is_foreground: false,
    };

    assert_ne!(
        running_group_key(&first_window, false),
        running_group_key(&second_window, false)
    );

    let slots = build_slots_for(
        &[app_pin],
        &[first_window, second_window],
        &[],
        &DockSettings::default(),
    );
    assert_eq!(
        slots.len(),
        1,
        "running windows must attach to the pinned app despite path and AUMID differences"
    );
    assert!(slots[0].pinned);
    assert_eq!(slots[0].hwnds(), vec![211, 212]);
}

#[test]
fn hosted_uwp_apps_under_application_frame_host_stay_strictly_separated_by_aumid() {
    let host_exe = r"C:\Windows\System32\ApplicationFrameHost.exe";
    let settings_aumid =
        "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
    let calc_aumid = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";

    let settings_pin = PinnedApp {
        name: "Settings".into(),
        launch_path: format!(r"shell:AppsFolder\{settings_aumid}"),
        target_exe: Some(host_exe.into()),
        aumid: Some(settings_aumid.into()),
        icon_source: format!(r"shell:AppsFolder\{settings_aumid}"),
    };
    let calc_pin = PinnedApp {
        name: "Calculator".into(),
        launch_path: format!(r"shell:AppsFolder\{calc_aumid}"),
        target_exe: Some(host_exe.into()),
        aumid: Some(calc_aumid.into()),
        icon_source: format!(r"shell:AppsFolder\{calc_aumid}"),
    };
    let settings_win = RunningWindow {
        hwnd: 301,
        pid: 6001,
        title: "Settings".into(),
        exe_path: host_exe.into(),
        aumid: settings_aumid.into(),
        is_foreground: false,
    };
    let calc_win = RunningWindow {
        hwnd: 302,
        pid: 6002,
        title: "Calculator".into(),
        exe_path: host_exe.into(),
        aumid: calc_aumid.into(),
        is_foreground: true,
    };

    // Both running: each attaches strictly to its own AUMID pin.
    let both = build_slots_for(
        &[settings_pin.clone(), calc_pin],
        &[settings_win, calc_win.clone()],
        &[],
        &DockSettings::default(),
    );
    assert_eq!(both.len(), 2);
    assert_eq!(both[0].hwnds(), vec![301]);
    assert_eq!(both[1].hwnds(), vec![302]);

    // Only Settings pinned while only Calculator runs: Settings must NEVER claim Calculator.
    let sep = build_slots_for(&[settings_pin], &[calc_win], &[], &DockSettings::default());
    assert_eq!(sep.len(), 2);
    assert!(sep[0].pinned && sep[0].windows.is_empty());
    assert!(!sep[1].pinned && sep[1].hwnds() == vec![302]);
}

#[test]
fn empty_exe_and_aumid_windows_isolate_by_hwnd_and_keep_hwnd_icon_key() {
    let taskmgr = RunningWindow {
        hwnd: 901,
        pid: 7001,
        title: "Task Manager".into(),
        exe_path: "".into(),
        aumid: "".into(),
        is_foreground: true,
    };
    let regedit = RunningWindow {
        hwnd: 902,
        pid: 7002,
        title: "Registry Editor".into(),
        exe_path: "".into(),
        aumid: "".into(),
        is_foreground: false,
    };

    assert_eq!(running_group_key(&taskmgr, false), "hwnd:901");
    assert_eq!(running_group_key(&taskmgr, true), "hwnd:901");
    assert_ne!(
        running_group_key(&taskmgr, false),
        running_group_key(&regedit, false)
    );

    let slots = build_slots_for(&[], &[taskmgr, regedit], &[], &DockSettings::default());
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0].icon_source, "");
    assert_eq!(slot_icon_key(&slots[0]).as_deref(), Some("hwnd:901"));
    assert_eq!(slot_icon_key(&slots[1]).as_deref(), Some("hwnd:902"));
}

#[test]
fn end_task_and_drop_target_resolve_real_non_host_exe_for_packaged_apps() {
    let aumid = "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App";
    let real_exe = r"C:\Program Files\WindowsApps\5319275A.WhatsAppDesktop_2.0_x64__cv1g1gvanyjgm\WhatsApp.Root.exe";
    let host_exe = r"C:\Windows\System32\ApplicationFrameHost.exe";

    let packaged_win = RunningWindow {
        hwnd: 401,
        pid: 8001,
        title: "WhatsApp".into(),
        exe_path: real_exe.into(),
        aumid: aumid.into(),
        is_foreground: true,
    };
    let packaged_pin = PinnedApp {
        name: "WhatsApp".into(),
        launch_path: format!(r"shell:AppsFolder\{aumid}"),
        target_exe: Some(real_exe.into()),
        aumid: Some(aumid.into()),
        icon_source: format!(r"shell:AppsFolder\{aumid}"),
    };
    let slots = build_slots_for(
        std::slice::from_ref(&packaged_pin),
        std::slice::from_ref(&packaged_win),
        &[],
        &DockSettings::default(),
    );
    let slot = &slots[0];
    let first = &slot.windows[0];

    assert_eq!(
        resolve_terminate_exe(slot, first, std::slice::from_ref(&packaged_win)),
        Some(real_exe)
    );
    assert_eq!(
        drop_launch_target(
            slot,
            std::slice::from_ref(&packaged_pin),
            std::slice::from_ref(&packaged_win)
        ),
        real_exe
    );

    // A File Explorer window belongs to the process that owns the desktop and
    // the native taskbar: "End task" must never reach it, pinned or not.
    let explorer_exe = r"C:\Windows\explorer.exe";
    let explorer_win = RunningWindow {
        hwnd: 403,
        pid: 8003,
        title: "Documents".into(),
        exe_path: explorer_exe.into(),
        aumid: "Microsoft.Windows.Explorer".into(),
        is_foreground: false,
    };
    let explorer_pin = PinnedApp {
        name: "File Explorer".into(),
        launch_path: explorer_exe.into(),
        target_exe: Some(explorer_exe.into()),
        aumid: Some("Microsoft.Windows.Explorer".into()),
        icon_source: explorer_exe.into(),
    };
    for pins in [&[][..], std::slice::from_ref(&explorer_pin)] {
        let slots = build_slots_for(
            pins,
            std::slice::from_ref(&explorer_win),
            &[],
            &DockSettings::default(),
        );
        let slot = slots
            .iter()
            .find(|slot| !slot.windows.is_empty())
            .expect("a slot shows the File Explorer window");
        assert_eq!(
            resolve_terminate_exe(slot, &slot.windows[0], std::slice::from_ref(&explorer_win)),
            None
        );
        // The snapshot may already have dropped the window.
        assert_eq!(resolve_terminate_exe(slot, &slot.windows[0], &[]), None);
    }

    // Hosted UWP under ApplicationFrameHost.exe: never terminate host, fall back to AppsFolder on drop.
    let calc_aumid = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";
    let calc_win = RunningWindow {
        hwnd: 402,
        pid: 8002,
        title: "Calculator".into(),
        exe_path: host_exe.into(),
        aumid: calc_aumid.into(),
        is_foreground: false,
    };
    let calc_slots = build_slots_for(
        &[],
        std::slice::from_ref(&calc_win),
        &[],
        &DockSettings::default(),
    );
    assert_eq!(
        resolve_terminate_exe(
            &calc_slots[0],
            &calc_slots[0].windows[0],
            std::slice::from_ref(&calc_win)
        ),
        None
    );
    assert_eq!(
        drop_launch_target(&calc_slots[0], &[], &[calc_win]),
        format!(r"shell:AppsFolder\{calc_aumid}")
    );

    // Group matching matches packaged windows by shell:AppsFolder\<AUMID> and legacy exe_path.
    assert!(group_member_matches_window(
        &format!(r"shell:AppsFolder\{aumid}"),
        &packaged_win
    ));
    assert!(group_member_matches_window(real_exe, &packaged_win));
    assert!(group_member_matches_slot(
        real_exe,
        slot,
        &[packaged_pin],
        &[packaged_win]
    ));
}

#[test]
fn group_member_matches_slot_falls_back_to_cross_form_pin_specs() {
    // Model-only pin: a shortcut (`launch_path`) whose resolved target is the exe.
    // Neither path exists on disk; matching must not need the filesystem.
    let lnk = r"C:\Apps\App.lnk";
    let exe = r"C:\Apps\App.exe";
    let pin = PinnedApp {
        name: "App".into(),
        launch_path: lnk.into(),
        target_exe: Some(exe.into()),
        aumid: None,
        icon_source: lnk.into(),
    };
    let mut slots = build_slots_for(
        std::slice::from_ref(&pin),
        &[],
        &[],
        &DockSettings::default(),
    );
    assert_eq!(slots.len(), 1);
    // The same app reaches the dock persisted under its resolved-exe form.
    let slot = &mut slots[0];
    slot.launch_path = exe.into();

    // Fast path control: identical exe forms match directly.
    assert!(group_member_matches_slot(
        exe,
        slot,
        std::slice::from_ref(&pin),
        &[]
    ));
    // Fallback: the `.lnk` member spec matches the exe slot through the pin model.
    assert!(
        group_member_matches_slot(lnk, slot, std::slice::from_ref(&pin), &[]),
        ".lnk member must match the exe slot via the pin-spec fallback"
    );
    // An unrelated spec still does not match.
    assert!(!group_member_matches_slot(
        r"C:\Apps\Other.exe",
        slot,
        &[pin],
        &[]
    ));
}

#[test]
fn group_mosaic_cells_adapt_to_member_count_and_cap_at_four() {
    assert_eq!(group_mosaic_cells(0).len(), 0);
    let one = group_mosaic_cells(1);
    assert_eq!(one.len(), 1);
    assert_eq!(
        (one[0].center_x, one[0].center_y, one[0].size),
        (0.5, 0.5, 1.0)
    );

    let two = group_mosaic_cells(2);
    assert_eq!(two.len(), 2);
    assert!(two.iter().all(|c| (c.center_y - 0.5).abs() < f32::EPSILON));
    assert!(two[0].center_x < two[1].center_x);

    let three = group_mosaic_cells(3);
    assert_eq!(three.len(), 3);
    assert!(
        (three[0].center_x - 0.5).abs() < f32::EPSILON,
        "3rd layout: one on top"
    );
    assert!(
        three[0].center_y < three[1].center_y,
        "top cell sits above the pair"
    );
    assert!((three[1].center_y - three[2].center_y).abs() < f32::EPSILON);

    for count in [4usize, 5, 9] {
        let cells = group_mosaic_cells(count);
        assert_eq!(cells.len(), 4, "count {count} caps at the 2x2 grid");
        let centers: Vec<(i32, i32)> = cells
            .iter()
            .map(|c| ((c.center_x * 100.0) as i32, (c.center_y * 100.0) as i32))
            .collect();
        assert_eq!(centers, vec![(26, 26), (74, 26), (26, 74), (74, 74)]);
    }

    // Every cell stays inside the slot rect with a positive gap to spare.
    for count in 1..=6 {
        for cell in group_mosaic_cells(count) {
            assert!(
                cell.center_x - cell.size * 0.5 >= 0.0,
                "count {count} overflows left"
            );
            assert!(
                cell.center_x + cell.size * 0.5 <= 1.0,
                "count {count} overflows right"
            );
            assert!(
                cell.center_y - cell.size * 0.5 >= 0.0,
                "count {count} overflows top"
            );
            assert!(
                cell.center_y + cell.size * 0.5 <= 1.0,
                "count {count} overflows bottom"
            );
        }
    }
}

#[test]
fn group_flyout_columns_keep_small_groups_compact_and_bound_large_groups() {
    assert_eq!(group_flyout_columns(0), 1);
    assert_eq!(group_flyout_columns(1), 1);
    assert_eq!(group_flyout_columns(2), 2);
    assert_eq!(group_flyout_columns(3), 3);
    assert_eq!(group_flyout_columns(4), 2);
    assert_eq!(group_flyout_columns(25), 5);
    assert_eq!(group_flyout_columns(100), 5);
}

#[test]
fn collapse_records_member_icons_in_group_order_for_the_mosaic() {
    let mk_pin = |name: &str, exe: &str| PinnedApp {
        name: name.into(),
        launch_path: exe.into(),
        target_exe: Some(exe.into()),
        aumid: None,
        icon_source: exe.into(),
    };
    let pins = [
        mk_pin("A", r"C:\Apps\a.exe"),
        mk_pin("B", r"C:\Apps\b.exe"),
        mk_pin("C", r"C:\Apps\c.exe"),
        mk_pin("D", r"C:\Apps\d.exe"),
        mk_pin("E", r"C:\Apps\e.exe"),
    ];
    let settings = DockSettings {
        app_groups: vec![opentaskbar_core::settings::DockAppGroup {
            id: "tools".to_owned(),
            name: "Tools".to_owned(),
            executable_paths: [
                r"C:\Apps\b.exe".to_string(),
                r"C:\Apps\a.exe".to_string(),
                r"C:\Apps\c.exe".to_string(),
                r"C:\Apps\d.exe".to_string(),
                r"C:\Apps\e.exe".to_string(),
            ]
            .to_vec(),
        }],
        ..DockSettings::default()
    };
    let slots = build_slots_for(&pins, &[], &[], &settings);
    assert_eq!(slots.len(), 1);
    let labels: Vec<&str> = slots[0]
        .group_members
        .iter()
        .map(|m| m.icon_source.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            r"C:\Apps\b.exe",
            r"C:\Apps\a.exe",
            r"C:\Apps\c.exe",
            r"C:\Apps\d.exe",
            r"C:\Apps\e.exe"
        ],
        "mosaic order follows the persisted group order, not dock order"
    );
    let keys: Vec<String> = slots[0]
        .group_members
        .iter()
        .take(4)
        .filter_map(|m| group_member_icon_key(m).map(Cow::into_owned))
        .collect();
    assert_eq!(
        keys.len(),
        4,
        "only the first four members get mosaic icons"
    );
}

#[test]
fn renaming_a_group_leaves_member_titles_unchanged() {
    let members = [
        (r"C:\Apps\app-a.exe", None, "Assistant"),
        (r"C:\Apps\app-b.exe", None, "Editor"),
    ];
    assert_group_rename_keeps_member_titles("plain", &members);
}

#[test]
fn renaming_a_group_leaves_aumid_member_titles_unchanged() {
    let members = [
        (
            r"shell:AppsFolder\Sample.Video_1234!App",
            Some("Sample.Video_1234!App"),
            "動画",
        ),
        (r"C:\Apps\app-b.exe", None, "Editor"),
    ];
    assert_group_rename_keeps_member_titles("aumid", &members);
}

fn assert_group_rename_keeps_member_titles(tag: &str, members: &[(&str, Option<&str>, &str)]) {
    let pins: Vec<PinnedApp> = members
        .iter()
        .map(|&(path, aumid, name)| PinnedApp {
            name: name.into(),
            launch_path: path.into(),
            target_exe: aumid.is_none().then(|| path.to_owned()),
            aumid: aumid.map(str::to_owned),
            icon_source: path.into(),
        })
        .collect();
    let paths: Vec<String> = members.iter().map(|m| m.0.to_owned()).collect();
    let mut settings = DockSettings {
        app_groups: vec![opentaskbar_core::settings::DockAppGroup {
            id: "folder".to_owned(),
            name: "Folder".to_owned(),
            executable_paths: paths.clone(),
        }],
        ..DockSettings::default()
    };
    let path = std::env::temp_dir().join(format!(
        "otb-group-rename-{tag}-{}.json",
        std::process::id()
    ));
    let mut slots = build_slots_for(&pins, &[], &[], &settings);
    for name in ["AI", "エンターテインメント"] {
        opentaskbar_core::settings::upsert_group(
            &mut settings,
            &opentaskbar_core::settings::AppGroupDraft {
                group_id: Some("folder".to_owned()),
                name: name.to_owned(),
                members: paths.clone(),
            },
        )
        .unwrap();
        opentaskbar_core::settings::save_to(&path, &settings).unwrap();
        settings = opentaskbar_core::settings::try_load_from(&path).unwrap();
        // Both a live refresh over the previous slots and a cold start.
        for rebuilt in [
            build_slots_for(&pins, &[], &slots, &settings),
            build_slots_for(&pins, &[], &[], &settings),
        ] {
            assert_eq!(rebuilt.len(), 1);
            assert_eq!(rebuilt[0].label, name);
            for &(member, _, title) in members {
                assert_eq!(group_member_title(member, &rebuilt), title);
            }
            slots = rebuilt;
        }
    }
    let _ = std::fs::remove_file(path);
}

#[test]
fn collapse_sets_stable_group_id_on_the_group_slot() {
    let pin_a = PinnedApp {
        name: "A".into(),
        launch_path: r"C:\Apps\a.exe".into(),
        target_exe: Some(r"C:\Apps\a.exe".into()),
        aumid: None,
        icon_source: r"C:\Apps\a.exe".into(),
    };
    let pin_b = PinnedApp {
        name: "B".into(),
        launch_path: r"C:\Apps\b.exe".into(),
        target_exe: Some(r"C:\Apps\b.exe".into()),
        aumid: None,
        icon_source: r"C:\Apps\b.exe".into(),
    };
    let settings = DockSettings {
        app_groups: vec![opentaskbar_core::settings::DockAppGroup {
            id: "tools".to_owned(),
            name: "Tools".to_owned(),
            executable_paths: vec![r"C:\Apps\a.exe".to_owned(), r"C:\Apps\b.exe".to_owned()],
        }],
        ..DockSettings::default()
    };
    let slots = build_slots_for(&[pin_a, pin_b], &[], &[], &settings);
    assert_eq!(slots.len(), 1, "both pinned members collapse into one slot");
    assert_eq!(slots[0].key, "group:tools");
    assert_eq!(slots[0].group_index, Some(0));
    assert_eq!(slots[0].group_id, "tools");
}

#[test]
fn one_member_group_renders_as_a_single_icon_group_tile() {
    let pin_a = PinnedApp {
        name: "A".into(),
        launch_path: r"C:\Apps\a.exe".into(),
        target_exe: Some(r"C:\Apps\a.exe".into()),
        aumid: None,
        icon_source: r"C:\Apps\a.exe".into(),
    };
    let settings = DockSettings {
        app_groups: vec![opentaskbar_core::settings::DockAppGroup {
            id: "solo".to_owned(),
            name: "Solo".to_owned(),
            executable_paths: vec![r"C:\Apps\a.exe".to_owned()],
        }],
        ..DockSettings::default()
    };
    let slots = build_slots_for(&[pin_a], &[], &[], &settings);
    assert_eq!(slots.len(), 1, "the single member becomes one group tile");
    assert_eq!(slots[0].group_index, Some(0));
    assert_eq!(slots[0].group_id, "solo");
    assert_eq!(slots[0].group_members.len(), 1);
    // One member means no secondary mosaic icon; the primary icon stays the
    // centered one drawn at full tile size.
    assert_eq!(slots[0].secondary_icon_source, None);
    assert_eq!(group_mosaic_cells(1).len(), 1);
}

#[test]
fn one_member_group_without_a_pin_still_collapses() {
    let settings = DockSettings {
        app_groups: vec![opentaskbar_core::settings::DockAppGroup {
            id: "solo".to_owned(),
            name: "Solo".to_owned(),
            executable_paths: vec![r"C:\Apps\a.exe".to_owned()],
        }],
        ..DockSettings::default()
    };
    let slots = build_slots_for(&[], &[], &[], &settings);
    assert_eq!(
        slots.len(),
        1,
        "the unpinned member still produces the group tile"
    );
    assert_eq!(slots[0].group_members.len(), 1);
    assert_eq!(slots[0].secondary_icon_source, None);
}

#[test]
fn icon_cache_probe_distinguishes_primary_hit_from_fallback_upgrade() {
    let candidates = vec![
        r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".to_owned(),
        r"C:\Program Files\WindowsApps\Terminal\WindowsTerminal.exe".to_owned(),
    ];
    assert_eq!(
        probe_cached_icon_candidates(&candidates, |cand| {
            cand.ends_with(".exe").then_some("exe-fallback")
        }),
        IconCacheProbe::FallbackHit {
            surface: "exe-fallback",
            upgrade_prefix_len: 1,
        }
    );
    assert_eq!(
        probe_cached_icon_candidates(&candidates, |cand| {
            cand.starts_with("shell:").then_some("appsfolder-primary")
        }),
        IconCacheProbe::PrimaryHit("appsfolder-primary")
    );
    assert_eq!(
        probe_cached_icon_candidates::<&str>(&candidates, |_| None),
        IconCacheProbe::Miss
    );
}

#[test]
fn merge_user_pins_deduplicates_legacy_packaged_exe_by_aumid() {
    let aumid = "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App";
    let apps_folder = format!(r"shell:AppsFolder\{aumid}");
    let legacy_exe = r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.20_x64__8wekyb3d8bbwe\WindowsTerminal.exe";

    let mut items = vec![PinnedApp {
        name: "Terminal".into(),
        launch_path: apps_folder.clone(),
        target_exe: None,
        aumid: Some(aumid.into()),
        icon_source: apps_folder.clone(),
    }];
    let settings = DockSettings {
        user_pinned_apps: vec![legacy_exe.into()],
        ..DockSettings::default()
    };

    merge_user_pins(&mut items, &settings, |raw| {
        if raw.eq_ignore_ascii_case(legacy_exe) {
            Some(PinnedApp {
                name: "Terminal".into(),
                launch_path: apps_folder.clone(),
                target_exe: Some(legacy_exe.into()),
                aumid: Some(aumid.into()),
                icon_source: apps_folder.clone(),
            })
        } else {
            None
        }
    });
    assert_eq!(
        items.len(),
        1,
        "legacy packaged exe pin must not duplicate existing AUMID pin"
    );
}

#[test]
fn merge_user_pins_pinned_exe_wins_over_stale_unpinned_lnk() {
    // Regression: pinning a running app stores the exe path, while the
    // unpinned list still holds the native taskbar `.lnk` for the same app.
    // The user pin must survive the merge instead of deduplicating against
    // the native pin and then being removed with it.
    let exe = r"C:\Program Files\LibreWolf\librewolf.exe";
    let lnk = r"C:\Users\u\AppData\Roaming\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\LibreWolf.lnk";
    let mut items = vec![PinnedApp {
        name: "LibreWolf".into(),
        launch_path: lnk.to_owned(),
        target_exe: Some(exe.into()),
        // Native taskbar shortcuts commonly carry an AUMID; with one present
        // the exe pin deduplicates against the `.lnk` pin by target exe.
        aumid: Some("LibreWolf".into()),
        icon_source: exe.into(),
    }];
    let settings = DockSettings {
        user_pinned_apps: vec![exe.into()],
        user_unpinned_apps: vec![lnk.into()],
        ..DockSettings::default()
    };

    merge_user_pins(&mut items, &settings, |raw| {
        (raw == exe).then(|| PinnedApp {
            name: "LibreWolf".into(),
            launch_path: exe.into(),
            target_exe: Some(exe.into()),
            aumid: None,
            icon_source: exe.into(),
        })
    });
    assert_eq!(
        items.len(),
        1,
        "user pin in exe form must win over stale unpinned `.lnk` entry"
    );
    assert_eq!(items[0].launch_path, exe);
}

#[test]
fn merge_user_pins_unpinned_lnk_still_removes_native_pin_without_user_pin() {
    let exe = r"C:\Program Files\Microsoft VS Code\Code.exe";
    let lnk = r"C:\Users\u\AppData\Roaming\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\Code.lnk";
    let mut items = vec![PinnedApp {
        name: "Code".into(),
        launch_path: lnk.to_owned(),
        target_exe: Some(exe.into()),
        aumid: None,
        icon_source: exe.into(),
    }];
    let settings = DockSettings {
        user_unpinned_apps: vec![lnk.into()],
        ..DockSettings::default()
    };

    merge_user_pins(&mut items, &settings, |_| None);
    assert!(
        items.is_empty(),
        "unpinned `.lnk` entry must still hide the native pin when no user pin exists"
    );
}

#[test]
fn unread_badge_title_parser_handles_counts_dots_and_merge() {
    assert_eq!(parse_unread_badge_from_title("(3) Discord"), 3);
    assert_eq!(parse_unread_badge_from_title("[12] WhatsApp"), 12);
    assert_eq!(parse_unread_badge_from_title("(12) WhatsApp"), 12);
    assert_eq!(parse_unread_badge_from_title("(1) Slack"), 1);
    assert_eq!(parse_unread_badge_from_title("(99+) Slack"), 99);
    assert_eq!(parse_unread_badge_from_title("(99+) Telegram"), 99);
    assert_eq!(parse_unread_badge_from_title("[5] Teams"), 5);
    assert_eq!(
        parse_unread_badge_from_title("\u{2022} Discord"),
        UNREAD_DOT_BADGE
    );
    // Reject VS Code dirty-file dot, bare 4-digit years, and non-space-delimited prefixes.
    assert_eq!(
        parse_unread_badge_from_title("\u{25CF} main.rs - Visual Studio Code"),
        0
    );
    assert_eq!(parse_unread_badge_from_title("\u{25CF} Slack"), 0);
    assert_eq!(parse_unread_badge_from_title("\u{2022}Discord"), 0);
    assert_eq!(parse_unread_badge_from_title("[2026] Budget.xlsx"), 0);
    assert_eq!(parse_unread_badge_from_title("(2025) Notes"), 0);
    assert_eq!(parse_unread_badge_from_title("(1)file.txt"), 0);
    assert_eq!(parse_unread_badge_from_title("Discord"), 0);
    assert_eq!(parse_unread_badge_from_title("(0) Empty"), 0);
    assert_eq!(merge_slot_badge(3, 1), 3);
    assert_eq!(merge_slot_badge(UNREAD_DOT_BADGE, 0), UNREAD_DOT_BADGE);
    assert_eq!(merge_slot_badge(0, 2), 2);
    assert_eq!(merge_slot_badge(0, 0), 0);
}

#[test]
fn drag_merge_zone_target_uses_center_40_percent_for_any_app_slot() {
    let spans = [(0.0, 40.0), (50.0, 40.0), (100.0, 40.0)];
    // Left 30% of slot 1 (50..62) -> reorder zone (None).
    assert_eq!(drag_merge_zone_target(&spans, 0, 55.0), None);
    // Center 40% of slot 1 (62..78) -> merge zone (Some(1)).
    assert_eq!(drag_merge_zone_target(&spans, 0, 70.0), Some(1));
    // Right 30% of slot 1 (78..90) -> reorder zone (None).
    assert_eq!(drag_merge_zone_target(&spans, 0, 85.0), None);
    // Center of slot 2 (112..128) -> merge zone, pinned or not.
    assert_eq!(drag_merge_zone_target(&spans, 0, 120.0), Some(2));
    // A slot that is itself a merge target can also be dragged onto another.
    assert_eq!(drag_merge_zone_target(&spans, 2, 70.0), Some(1));
    // Non-app spans (zero width) neither merge nor get merged into.
    let sparse = [(0.0, 40.0), (50.0, 0.0), (100.0, 40.0)];
    assert_eq!(drag_merge_zone_target(&sparse, 0, 70.0), None);
    assert_eq!(drag_merge_zone_target(&sparse, 1, 120.0), None);
}

#[test]
fn attention_hop_pulses_within_window_and_stops_cleanly_at_zero_fps() {
    let stock = IconAnimationSettings::default();
    let t0 = Instant::now();
    let lift = |ms| {
        slot_attention_pose(&stock, Some(t0), t0 + Duration::from_millis(ms)).map(|pose| pose.lift)
    };
    assert_eq!(lift(0), Some(0.0));
    assert!(lift(275).expect("first hop") > 5.0);
    assert_eq!(lift(900), Some(0.0));
    assert!(lift(1775).expect("second hop") > 5.0);
    // Over: no pose, so no more frames are requested.
    assert_eq!(lift(4500), None);
}

#[test]
fn bounded_folder_scan_counts_all_entries_and_cache_prunes_inactive() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let dir =
        std::env::temp_dir().join(format!("otb-bounded-stack-{}-{stamp}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    for i in 0..45 {
        std::fs::write(dir.join(format!("file_{i:02}.txt")), b"x").expect("write file");
    }
    let path = dir.to_string_lossy().into_owned();
    let (top, total) =
        read_stack_entries_bounded(&path, layout::STACK_FLYOUT_MAX_ITEMS).expect("bounded scan");
    assert_eq!(total, 45);
    assert_eq!(top.len(), layout::STACK_FLYOUT_MAX_ITEMS);
    let _ = std::fs::remove_dir_all(&dir);

    let mut cache = FolderSnapshotCache::default();
    let now = Instant::now();
    let active = vec![r"C:\ActivePin".to_owned()];
    for i in 0..15 {
        let p = if i == 0 {
            r"C:\ActivePin".to_owned()
        } else {
            format!(r"C:\OldFolder{i}")
        };
        let req_gen = cache.mark_in_flight(&p).expect("monotonic id");
        assert!(cache.complete(FolderSnapshotResult {
            key: canonical_folder_key(&p),
            generation: req_gen,
            entries: Some(Vec::new()),
            total_count: i,
            refreshed_at: now,
        }));
    }
    cache.prune(&active);
    assert!(cache.get(r"C:\ActivePin").is_some());
    assert_eq!(cache.entries.len(), 1 + FOLDER_SNAPSHOT_RECENT_CAP);
}

fn test_monitor(handle: usize, device_name: &str, left: i32, is_primary: bool) -> MonitorInfo {
    MonitorInfo {
        handle,
        device_name: device_name.to_owned(),
        stable_id: None,
        left,
        top: 0,
        right: left + 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary,
    }
}

#[test]
fn monitor_bindings_survive_gdi_renumbering_and_disconnect() {
    use crate::dock::dynamic_island::{
        is_widget_visible_on_dock, resolve_effective_dynamic_island_displays,
    };

    let mut main = test_monitor(1, r"\\.\DISPLAY1", 0, true);
    let mut secondary = test_monitor(2, r"\\.\DISPLAY2", 1920, false);
    let main_id = format!("monitor-{}", "ab".repeat(40));
    let secondary_id = format!("monitor-{}", "cd".repeat(40));
    main.stable_id = Some(main_id.clone());
    secondary.stable_id = Some(secondary_id.clone());

    let mut settings = DockSettings {
        target_display: Some(main.device_name.clone()),
        dynamic_island_enable: true,
        ..Default::default()
    };
    settings.set_widget_enabled("clock", true);
    settings.set_widget_enabled("systemstats", true);
    settings
        .dynamic_island_placements
        .insert("Clock".to_owned(), main.device_name.clone());
    settings.dynamic_island_placements.insert(
        "SystemStats".to_owned(),
        format!("dock:{}", main.device_name),
    );
    settings
        .dynamic_island_widget_orders
        .insert(main.device_name.clone(), vec!["Clock".to_owned()]);
    settings.set_dynamic_island_display_enabled(&secondary.device_name, false);
    settings.set_dynamic_island_horizontal_ratio(&main.device_name, &main.device_name, 0.75);
    settings.set_display_dock_scale(&main.device_name, 1.25);
    assert!(monitors::migrate_monitor_bindings(
        &mut settings,
        &[main.clone(), secondary.clone()]
    ));
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
    assert_eq!(settings.target_display.as_deref(), Some(main_id.as_str()));
    assert_eq!(
        settings.dynamic_island_placements["SystemStats"],
        format!("dock:{main_id}")
    );
    assert_eq!(
        settings.dynamic_island_widget_orders[&main_id],
        vec!["Clock"]
    );
    assert_eq!(
        settings.dynamic_island_display_override(&secondary_id),
        Some(false)
    );
    assert_eq!(
        settings.dynamic_island_horizontal_ratio(&main_id),
        Some(0.75)
    );

    // Simulate reboot: both GDI aliases and handles changed, even the primary flag.
    std::mem::swap(&mut main.device_name, &mut secondary.device_name);
    main.handle = 10;
    secondary.handle = 11;
    main.is_primary = false;
    secondary.is_primary = true;
    let monitors = [secondary.clone(), main.clone()];
    let persisted = serde_json::to_string(&settings).unwrap();
    let mut settings: DockSettings = serde_json::from_str(&persisted).unwrap();
    assert!(!crate::dock::monitors::migrate_monitor_bindings(
        &mut settings,
        &monitors
    ));
    assert_eq!(
        crate::dock::monitors::main_dock_monitor_index(&monitors, &settings),
        Some(1)
    );
    assert_eq!(
        crate::dock::monitors::display_dock_dpi_scale(&main, &settings),
        1.25
    );
    let islands =
        resolve_effective_dynamic_island_displays(&monitors, &settings, &["clock".to_owned()]);
    assert_eq!(islands.len(), 1);
    assert_eq!(islands[0].1.handle, main.handle);
    assert_eq!(islands[0].0, main_id);
    assert!(is_widget_visible_on_dock(
        &settings,
        "systemstats",
        &monitors,
        &main.device_name
    ));
    assert!(!is_widget_visible_on_dock(
        &settings,
        "systemstats",
        &monitors,
        &secondary.device_name
    ));

    let disconnected = [secondary];
    assert_eq!(
        crate::dock::monitors::main_dock_monitor_index(&disconnected, &settings),
        Some(0)
    );
    assert!(is_widget_visible_on_dock(
        &settings,
        "systemstats",
        &disconnected,
        &disconnected[0].device_name
    ));
    assert!(!crate::dock::monitors::migrate_monitor_bindings(
        &mut settings,
        &disconnected
    ));
    assert_eq!(settings.target_display.as_deref(), Some(main_id.as_str()));
}

#[test]
fn reload_migrates_only_resolvable_legacy_monitor_bindings() -> std::io::Result<()> {
    use opentaskbar_core::settings::{save_to, try_load_from};

    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-monitor-reload-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let path = dir.join("settings.json");
    let mut monitor = test_monitor(1, r"\\.\DISPLAY1", 0, true);
    monitor.stable_id = Some("monitor-aabb".to_owned());
    let monitors = [monitor];

    // Repeated live slider reloads with stable references must not touch the
    // settings write lock. Unresolved legacy targets must not trigger it either.
    let mut loaded = DockSettings {
        target_display: Some("monitor-aabb".to_owned()),
        ..Default::default()
    };
    loaded
        .dynamic_island_placements
        .insert("Clock".to_owned(), r"dock:\\.\DISPLAY2".to_owned());
    for step in 0..20 {
        loaded.dock_scale = 1.0 + f64::from(step) / 100.0;
        assert!(!monitors::migrate_reloaded_monitor_bindings(
            &path,
            &mut loaded,
            &monitors
        ));
    }
    assert!(!dir.exists(), "no-op reloads must not open a write lock");

    // A newly introduced connected legacy reference still migrates, using the
    // current file rather than the previously loaded snapshot.
    loaded.target_display = Some(monitors[0].device_name.clone());
    let mut latest = loaded.clone();
    latest.weather_city = "New city".to_owned();
    save_to(&path, &latest)?;
    assert!(monitors::migrate_reloaded_monitor_bindings(
        &path,
        &mut loaded,
        &monitors
    ));
    let mut saved = try_load_from(&path)?;
    assert_eq!(saved.target_display.as_deref(), Some("monitor-aabb"));
    assert_eq!(saved.weather_city, "New city");
    assert_eq!(
        saved.dynamic_island_placements["Clock"],
        r"dock:\\.\DISPLAY2"
    );
    assert!(!monitors::migrate_reloaded_monitor_bindings(
        &path, &mut saved, &monitors
    ));
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn resolve_dock_monitors_handles_primary_default_and_all_monitors() {
    let m1 = test_monitor(1, r"\\.\DISPLAY1", 0, true);
    let m2 = test_monitor(2, r"\\.\DISPLAY2", 1920, false);
    let monitors = vec![m1.clone(), m2.clone()];

    let single = DockSettings {
        target_display: None,
        show_on_all_monitors: false,
        mirror_main_dock: false,
        ..DockSettings::default()
    };
    assert_eq!(
        resolve_dock_monitors(&monitors, &single),
        vec![(m1.clone(), true)]
    );

    let all = DockSettings {
        target_display: None,
        show_on_all_monitors: true,
        mirror_main_dock: false,
        ..DockSettings::default()
    };
    assert_eq!(
        resolve_dock_monitors(&monitors, &all),
        vec![(m1.clone(), true), (m2.clone(), false)]
    );

    // Turning off "Show on all displays" must keep the dock only on the main monitor
    // even when a saved `mirror_main_dock` preference remains true.
    let mirror_only = DockSettings {
        target_display: None,
        show_on_all_monitors: false,
        mirror_main_dock: true,
        ..DockSettings::default()
    };
    assert_eq!(
        resolve_dock_monitors(&monitors, &mirror_only),
        vec![(m1.clone(), true)]
    );

    let all_mirrored = DockSettings {
        target_display: None,
        show_on_all_monitors: true,
        mirror_main_dock: true,
        ..DockSettings::default()
    };
    assert_eq!(
        resolve_dock_monitors(&monitors, &all_mirrored),
        vec![(m1, true), (m2, false)]
    );
    assert_eq!(
        resolve_dock_monitors(&[], &all),
        [] as [(crate::platform::win32::MonitorInfo, bool); 0]
    );
}

#[test]
fn resolve_dock_monitors_matches_target_display_with_or_without_prefix() {
    let m1 = test_monitor(1, r"\\.\DISPLAY1", 0, true);
    let m2 = test_monitor(2, r"\\.\DISPLAY2", 1920, false);
    let monitors = vec![m1, m2.clone()];

    for target in [r"\\.\DISPLAY2", "DISPLAY2", "display2", r"\\.\display2"] {
        let settings = DockSettings {
            target_display: Some(target.to_owned()),
            show_on_all_monitors: false,
            mirror_main_dock: false,
            ..DockSettings::default()
        };
        assert_eq!(
            resolve_dock_monitors(&monitors, &settings),
            vec![(m2.clone(), true)],
            "target {target:?} must select Monitor 2 as main"
        );
    }
}

#[test]
fn resolve_dock_monitors_places_chosen_main_monitor_first_with_all_monitors() {
    let m1 = test_monitor(1, r"\\.\DISPLAY1", 0, true);
    let m2 = test_monitor(2, r"\\.\DISPLAY2", 1920, false);
    let m3 = test_monitor(3, r"\\.\DISPLAY3", 3840, false);
    let monitors = vec![m1.clone(), m2.clone(), m3.clone()];

    let settings = DockSettings {
        target_display: Some(r"\\.\DISPLAY2".to_owned()),
        show_on_all_monitors: true,
        mirror_main_dock: false,
        ..DockSettings::default()
    };
    assert_eq!(
        resolve_dock_monitors(&monitors, &settings),
        vec![(m2, true), (m1, false), (m3, false)]
    );
}

#[test]
fn resolve_dock_monitors_falls_back_to_primary_when_target_is_disconnected() {
    let m1 = test_monitor(1, r"\\.\DISPLAY1", 0, false);
    let m2 = test_monitor(2, r"\\.\DISPLAY2", 1920, true);
    let monitors = vec![m1.clone(), m2.clone()];

    let settings = DockSettings {
        target_display: Some(r"\\.\DISPLAY9".to_owned()),
        show_on_all_monitors: false,
        mirror_main_dock: false,
        ..DockSettings::default()
    };
    assert_eq!(
        resolve_dock_monitors(&monitors, &settings),
        vec![(m2, true)]
    );

    let no_primary = vec![m1.clone()];
    assert_eq!(
        resolve_dock_monitors(&no_primary, &settings),
        vec![(m1, true)]
    );
}

#[test]
fn monitor_topology_changed_tracks_display_layout_fields_only() {
    let base = DockSettings::default();
    assert!(!monitor_topology_changed(&base, &base));

    let mut other = base.clone();
    other.dock_scale = 1.25;
    assert!(!monitor_topology_changed(&base, &other));

    let mut target = base.clone();
    target.target_display = Some(r"\\.\DISPLAY2".to_owned());
    assert!(monitor_topology_changed(&base, &target));

    let mut all = base.clone();
    all.show_on_all_monitors = !base.show_on_all_monitors;
    assert!(monitor_topology_changed(&base, &all));

    let mut mirror = base.clone();
    mirror.mirror_main_dock = !base.mirror_main_dock;
    assert!(monitor_topology_changed(&base, &mirror));
}

#[test]
fn hidden_dock_is_transparent_even_at_the_bottom_edge() {
    use crate::dock::autohide::dock_input_transparent;
    // The target flag is the source of truth, not the slide animation: no
    // HTCLIENT band may survive at the screen edge while the dock is hidden.
    assert!(dock_input_transparent(true, false, false, false));
    assert!(!dock_input_transparent(false, false, false, false));
    // An interaction that started while the dock was visible keeps its grab.
    assert!(!dock_input_transparent(true, true, false, false));
    assert!(!dock_input_transparent(true, false, true, false));
    assert!(!dock_input_transparent(true, false, false, true));
}

#[test]
fn auto_hidden_dock_hides_native_hwnd_after_tuck_and_immediately_in_fullscreen() {
    use crate::dock::autohide::dock_native_window_should_hide;
    // Visible dock must never hide its HWND.
    assert!(!dock_native_window_should_hide(false, false, 0.0, false));
    assert!(!dock_native_window_should_hide(false, true, 1.0, false));
    // Fullscreen suppression hides immediately regardless of tuck progress or an
    // active drag/resize/pan (which is cancelled on hide so no grab can stick).
    assert!(dock_native_window_should_hide(true, true, 0.0, false));
    assert!(dock_native_window_should_hide(true, true, 0.0, true));
    assert!(dock_native_window_should_hide(true, true, 1.0, true));
    // Normal auto-hide stays visible during the tuck animation (WS_EX_TRANSPARENT
    // handles click-through), then hides the HWND once fully tucked.
    assert!(!dock_native_window_should_hide(true, false, 0.5, false));
    assert!(dock_native_window_should_hide(true, false, 0.99, false));
    assert!(dock_native_window_should_hide(true, false, 1.0, false));
    // Outside fullscreen, active drag/resize/pan keeps the HWND alive until done.
    assert!(!dock_native_window_should_hide(true, false, 1.0, true));
}

#[test]
fn edge_band_mouse_move_requests_reveal_only_while_hidden_outside_fullscreen() {
    use crate::dock::autohide::edge_reveal_requested;
    for fullscreen in [false, true] {
        assert_eq!(edge_reveal_requested(true, true, fullscreen), !fullscreen);
        assert!(!edge_reveal_requested(true, false, fullscreen));
        assert!(!edge_reveal_requested(false, true, fullscreen));
        assert!(!edge_reveal_requested(false, false, fullscreen));
    }
}

#[test]
fn hidden_hit_test_has_no_edge_band_fallback() {
    let src = include_str!("sync/geometry.rs");
    let start = src
        .find("pub(crate) fn hit_test_dips")
        .expect("hit_test_dips function");
    let end = src
        .find("pub(crate) fn hit_shell_button")
        .expect("next function boundary");
    let body = &src[start..end];
    assert!(
        body.contains("dock_input_transparent("),
        "hit testing must use the hidden-target policy helper"
    );
    assert!(
        !body.contains("hide_progress > 0.5"),
        "slide progress must not decide pointer transparency"
    );
    assert!(
        !body.contains("is_at_edge_trigger("),
        "a hidden dock must not keep an HTCLIENT bottom-edge band"
    );
}

#[test]
fn a_resized_chip_hit_tests_the_resting_pointer_again() {
    let src = include_str!("personalize.rs");
    let start = src.find("fn tick_chip_expand").expect("expansion tick");
    let end = src
        .find("fn rehit_resting_pointer")
        .expect("next function boundary");
    let tick = &src[start..end];
    let resized = tick
        .find("self.refresh_widgets_interaction()")
        .expect("the resize");
    let rehit = tick
        .find("self.rehit_resting_pointer()")
        .expect("the hit test");
    assert!(
        resized < rehit,
        "the pointer is only read against the dock that was laid out again"
    );
    let end = start
        + src[start..]
            .find("fn expansion_fits")
            .expect("next function");
    let body = &src[start..end];
    for guard in [
        "tracking_mouse",
        "keyboard_focus.is_some()",
        "interaction_locked()",
        "is_cursor_covered_by_other_window()",
    ] {
        assert!(body.contains(guard), "a resize must respect {guard}");
    }
}

#[test]
fn edge_reveal_hook_is_installed_and_posts_the_private_message() {
    let src = include_str!("run.rs");
    assert!(
        src.contains("SetWindowsHookExW(WH_MOUSE_LL, Some(edge_reveal_hook)"),
        "the WH_MOUSE_LL edge-reveal hook must be installed"
    );
    assert!(
        src.contains("UnhookWindowsHookEx(edge_hook)"),
        "the edge-reveal hook must be removed on teardown/rebuild"
    );
    assert!(
        src.contains("WM_APP_EDGE_REVEAL"),
        "edge motion must post the UI-thread reveal message"
    );
}

#[test]
fn native_visibility_sync_is_single_authoritative_and_never_inverted() {
    let autohide = include_str!("autohide.rs");
    let setter_start = autohide
        .find("pub(crate) fn set_target_hidden")
        .expect("set_target_hidden");
    let setter_end = autohide[setter_start..]
        .find("pub(crate) fn is_overlapped_by_window")
        .map(|off| setter_start + off)
        .expect("is_overlapped_by_window");
    let setter_body = &autohide[setter_start..setter_end];
    assert!(
        !setter_body.contains("sync_window_input_and_visibility("),
        "set_target_hidden must not duplicate the sync run by evaluate_auto_hide_inner"
    );
    assert!(
        !autohide.contains("if visible != hide_hwnd"),
        "inverted IsWindowVisible guard must never reappear"
    );

    let wndproc = include_str!("messages/wndproc.rs");
    let cap_start = wndproc
        .find("WM_CAPTURECHANGED |")
        .expect("WM_CAPTURECHANGED arm");
    let cap_end = wndproc[cap_start..]
        .find("WM_RBUTTONUP =>")
        .map(|off| cap_start + off)
        .expect("WM_RBUTTONUP arm");
    let cap_body = &wndproc[cap_start..cap_end];
    assert!(
        cap_body.contains("state.clear_pointer_press()")
            && include_str!("messages/input.rs")
                .split("fn clear_pointer_press")
                .nth(1)
                .and_then(|body| body.split("pub(crate) fn toggle_pin_for_slot").next())
                .is_some_and(|body| {
                    body.contains("resize_drag.take()") && body.contains("scroll_pan.take()")
                }),
        "unintentional capture loss must clear resize/scroll interaction locks"
    );

    let act_start = wndproc
        .find("WM_MOUSEACTIVATE =>")
        .expect("WM_MOUSEACTIVATE arm");
    let act_end = wndproc[act_start..]
        .find("WM_LBUTTONDOWN =>")
        .map(|off| act_start + off)
        .expect("WM_LBUTTONDOWN arm");
    let act_body = &wndproc[act_start..act_end];
    assert!(
        act_body.contains("dock_input_transparent("),
        "a passthrough dock must never activate on mouse down"
    );
}

#[test]
fn native_dock_visibility_and_corner_policies_cover_all_lifecycle_modes() {
    use crate::dock::autohide::{
        NativeDockVisibility, native_dock_visibility, show_desktop_corner_should_be_visible,
    };

    assert_eq!(
        native_dock_visibility(false, false, 0.0, false, false),
        NativeDockVisibility::Interactive
    );
    assert_eq!(
        native_dock_visibility(true, false, 0.0, false, false),
        NativeDockVisibility::Passthrough
    );
    assert_eq!(
        native_dock_visibility(true, false, 0.98, false, false),
        NativeDockVisibility::Passthrough
    );
    assert_eq!(
        native_dock_visibility(true, false, 0.99, false, false),
        NativeDockVisibility::Hidden
    );
    assert_eq!(
        native_dock_visibility(true, false, 1.0, true, false),
        NativeDockVisibility::Interactive
    );
    assert_eq!(
        native_dock_visibility(true, true, 0.0, true, false),
        NativeDockVisibility::Hidden
    );

    assert!(show_desktop_corner_should_be_visible(
        true,
        false,
        NativeDockVisibility::Interactive
    ));
    assert!(show_desktop_corner_should_be_visible(
        true,
        false,
        NativeDockVisibility::Passthrough
    ));
    assert!(!show_desktop_corner_should_be_visible(
        true,
        false,
        NativeDockVisibility::Hidden
    ));
    assert!(!show_desktop_corner_should_be_visible(
        true,
        true,
        NativeDockVisibility::Interactive
    ));
    assert!(!show_desktop_corner_should_be_visible(
        false,
        false,
        NativeDockVisibility::Interactive
    ));
}

#[test]
fn window_close_timer_backs_off_to_one_second_when_idle_and_runs_50ms_during_transitions() {
    let now = Instant::now();
    let want = |suspended, live, transition, fast_until| {
        desired_window_close_timer_ms(suspended, false, live, transition, fast_until, now)
    };
    assert_eq!(
        want(true, true, true, Some(now + WINDOW_CLOSE_FAST_HOLD)),
        None
    );
    assert_eq!(want(false, false, false, None), None);
    assert_eq!(want(false, true, false, None), Some(WINDOW_CLOSE_IDLE_MS));
    assert_eq!(want(false, true, true, None), Some(WINDOW_CLOSE_FAST_MS));
    assert_eq!(want(false, false, true, None), Some(WINDOW_CLOSE_FAST_MS));
    assert_eq!(
        want(false, true, false, Some(now + Duration::from_millis(100))),
        Some(WINDOW_CLOSE_FAST_MS)
    );
    assert_eq!(
        want(false, true, false, Some(now)),
        Some(WINDOW_CLOSE_IDLE_MS)
    );
}

#[test]
fn window_close_timer_stops_while_the_dock_is_fully_hidden() {
    let now = Instant::now();
    assert_eq!(
        desired_window_close_timer_ms(false, true, true, false, None, now),
        None
    );
    // A transition that is still running finishes first.
    assert_eq!(
        desired_window_close_timer_ms(false, true, true, true, None, now),
        Some(WINDOW_CLOSE_FAST_MS)
    );
}

#[test]
fn visible_widget_ticks_land_on_even_seconds_with_the_clock() {
    use super::visual::{clock_second_delay_ms, widgets_timer_delay_ms};
    for second in 0..60 {
        for ms in [0, 30, 499, 999] {
            let delay = widgets_timer_delay_ms(true, second, ms);
            let fires_at = second * 1000 + ms + delay;
            assert_eq!(fires_at % 2000, 30, "from {second}s {ms}ms");
            assert!((31..=2030).contains(&delay));
            if second % 2 == 1 {
                assert_eq!(delay, clock_second_delay_ms(ms));
            }
        }
    }
    assert_eq!(widgets_timer_delay_ms(false, 7, 512), 10_000);
}

#[test]
fn widget_timer_follows_the_earliest_poll_deadline_but_keeps_the_base_cadence() {
    use super::visual::{
        WIDGETS_HIDDEN_PERIOD_MS, widgets_timer_delay_ms, widgets_timer_next_delay_ms,
    };
    let base = widgets_timer_delay_ms(true, 0, 30);
    // No deadline, or one beyond the base cadence: the aligned 2 s tick is kept.
    assert_eq!(widgets_timer_next_delay_ms(true, 0, 30, None), base);
    assert_eq!(
        widgets_timer_next_delay_ms(true, 0, 30, Some(base + 5000)),
        base
    );
    // A nearer deadline pulls the wake-up in; a zero delay becomes 1 ms.
    assert_eq!(widgets_timer_next_delay_ms(true, 0, 30, Some(250)), 250);
    assert_eq!(widgets_timer_next_delay_ms(true, 0, 30, Some(0)), 1);
    // A deadline within the slack of the base cadence keeps the shared phase.
    assert_eq!(
        widgets_timer_next_delay_ms(true, 0, 30, Some(base - 50)),
        base
    );
    // A hidden dock keeps its 10 s period regardless of poll deadlines.
    assert_eq!(
        widgets_timer_next_delay_ms(false, 0, 30, Some(250)),
        WIDGETS_HIDDEN_PERIOD_MS
    );
}

#[test]
fn hidden_docks_keep_a_twenty_second_refresh() {
    use super::visual::hidden_refresh_due;
    let start = Instant::now();
    assert!(!hidden_refresh_due(start, start + Duration::from_secs(10)));
    assert!(hidden_refresh_due(
        start,
        start + Duration::from_millis(19_600)
    ));
    assert!(hidden_refresh_due(start, start + Duration::from_secs(30)));
}

#[test]
fn flyout_background_tick_repaints_only_second_level_chips() {
    use super::flyouts::background_chip_repaints;
    // Time-driven chips stay live while the flyout blocks the dock timer.
    assert!(background_chip_repaints("clock", Some("weather")));
    assert!(background_chip_repaints("media", None));
    // The open widget's own chip follows its flyout.
    assert!(background_chip_repaints("weather", Some("weather")));
    // Everything else waits for the next full dock tick.
    assert!(!background_chip_repaints("weather", Some("clock")));
    assert!(!background_chip_repaints("stats", None));
}

/// Distinct UI-thread wake-ups in one minute for a set of periodic timers
/// `(first deadline ms, period ms)`. Timers due in the same millisecond share one wake-up.
fn wakeups_per_minute(timers: &[(u32, u32)]) -> usize {
    let mut due = std::collections::BTreeSet::new();
    for &(first, period) in timers {
        let mut at = first;
        while at < 60_000 {
            due.insert(at);
            at += period;
        }
    }
    due.len()
}

#[test]
fn idle_minute_wakeup_budget() {
    use super::dynamic_island::VISIBILITY_INTERVAL_MS;
    use super::visual::{clock_second_delay_ms, widgets_timer_delay_ms};
    // Arbitrary arming offsets, as timers armed at startup have no common phase.
    let poll = (137, 800);
    let island = (271, VISIBILITY_INTERVAL_MS);
    let clock = (clock_second_delay_ms(0) - 1000, 1000);
    let widgets = (
        widgets_timer_delay_ms(true, 1, 0) - 1000,
        widgets_timer_delay_ms(true, 0, 30),
    );
    let close_ms = |fully_hidden| {
        desired_window_close_timer_ms(false, fully_hidden, true, false, None, Instant::now())
    };

    // Before: the same timers with a free-running 2 s widget timer and the close timer
    // armed whether or not the dock is on screen; the island ignored suspension.
    let free_widgets = (613, 2000);
    // Historical 4 Hz close watcher: the baseline this budget is measured
    // against, independent of the current (now 1 Hz) steady cadence.
    let close = (401, 250);
    let before_clock_only = wakeups_per_minute(&[(911, 1000), free_widgets]);
    let after_clock_only = wakeups_per_minute(&[clock, widgets]);
    let before_hidden = wakeups_per_minute(&[poll, free_widgets, close, island]);
    let hidden_close = close_ms(true).map(|period| (401, period));
    let mut hidden = vec![poll, (613, widgets_timer_delay_ms(false, 0, 0)), island];
    hidden.extend(hidden_close);
    let after_hidden = wakeups_per_minute(&hidden);

    assert_eq!(close_ms(false), Some(WINDOW_CLOSE_IDLE_MS));
    println!("seconds clock + widget timer: {before_clock_only} -> {after_clock_only}");
    println!("dock fully hidden, apps open: {before_hidden} -> {after_hidden}");
    assert_eq!((before_clock_only, after_clock_only), (90, 60));
    assert!(after_hidden * 2 < before_hidden);
}

#[test]
fn working_set_trim_is_throttled_to_one_per_interval() {
    let now = Instant::now();
    assert!(
        working_set_trim_due(None, now),
        "the first trim request is always due"
    );
    assert!(
        !working_set_trim_due(Some(now), now),
        "a request right after a trim is skipped"
    );
    assert!(
        !working_set_trim_due(Some(now - WORKING_SET_TRIM_INTERVAL / 2), now),
        "a request inside the interval is skipped"
    );
    assert!(
        working_set_trim_due(Some(now - WORKING_SET_TRIM_INTERVAL), now),
        "a request after the full interval is due again"
    );
    assert_eq!(WORKING_SET_TRIM_INTERVAL, Duration::from_secs(45));
}

#[test]
fn working_set_trim_stamps_first_and_runs_outside_the_lock() {
    let last = Mutex::new(None);
    let now = Instant::now();
    let mut trims = 0;
    let mut ran_unlocked = false;
    trim_working_set_throttled(&last, now, || {
        trims += 1;
        ran_unlocked = last.try_lock().is_ok();
    });
    assert_eq!(trims, 1);
    assert!(ran_unlocked, "the trim must not hold the throttle lock");
    // The stamp happened before the trim, so a request inside the interval is
    // coalesced even while the first trim is still running.
    trim_working_set_throttled(&last, now + WORKING_SET_TRIM_INTERVAL / 2, || trims += 1);
    assert_eq!(trims, 1);
    trim_working_set_throttled(&last, now + WORKING_SET_TRIM_INTERVAL, || trims += 1);
    assert_eq!(trims, 2);
}

#[test]
fn same_app_windows_group_under_one_slot_by_default() {
    use opentaskbar_core::settings::DockSettings;

    // Default docks aggregate one app's windows into a single icon; the window
    // picker handles switching between those windows.
    assert!(super::layout::aggregate_by_executable_path(
        &DockSettings::default()
    ));

    let mut settings = DockSettings::default();
    settings
        .extra
        .insert("AggregateByExecutablePath".into(), serde_json::json!(false));
    assert!(!super::layout::aggregate_by_executable_path(&settings));
}

#[test]
fn only_size_edits_take_the_live_resize_path() {
    let current = DockSettings::default();
    assert!(!is_sizing_only_change(&current, &current.clone()));

    let mut sized = current.clone();
    sized.size = opentaskbar_core::settings::DockSize::ExtraSmall;
    sized.dock_scale = 0.5;
    sized.dock_icon_scale = 1.1;
    sized.dock_icon_padding = 4;
    sized.dock_bottom_gap_pixels = 12;
    assert!(is_sizing_only_change(&current, &sized));

    // Anything else alongside a size edit needs the full reload.
    let mut mixed = sized.clone();
    mixed.show_recycle_bin = !mixed.show_recycle_bin;
    assert!(!is_sizing_only_change(&current, &mixed));
}

/// The settings file repeats some values under legacy alias keys. A stale alias
/// surviving a reload would make a slider step look like an unrelated change and
/// send every step of a drag through the full reload.
#[test]
fn saved_size_edits_still_take_the_live_resize_path_after_a_reload() {
    use opentaskbar_core::settings::{DockSize, load_from, save_to};

    let dir = std::env::temp_dir().join(format!("opentaskbar-live-size-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("settings.json");

    save_to(&path, &DockSettings::default()).expect("save");
    let mut current = load_from(&path);
    let edits: [fn(&mut DockSettings); 5] = [
        |s| s.dock_scale = 0.57,
        |s| s.dock_icon_scale = 0.83,
        |s| s.dock_icon_padding = -9,
        |s| s.dock_bottom_gap_pixels = 18,
        |s| s.size = DockSize::ExtraSmall,
    ];
    for (step, edit) in edits.into_iter().enumerate() {
        let mut edited = current.clone();
        edit(&mut edited);
        save_to(&path, &edited).expect("save");
        let next = load_from(&path);
        assert!(is_sizing_only_change(&current, &next), "edit {step}");
        assert_eq!(next, edited, "edit {step} must survive the round trip");
        current = next;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn event(effect: IconEffect, strength: i32) -> opentaskbar_core::settings::EventAnimation {
    let mut anim = opentaskbar_core::settings::EventAnimation::new(effect, 600, 1);
    anim.strength = strength;
    anim
}

#[test]
fn default_effects_reproduce_the_stock_motion() {
    let stock = IconAnimationSettings::default();
    let t0 = Instant::now();
    let click = |kind, ms| slot_click_pose(&stock, Some(t0), kind, t0 + Duration::from_millis(ms));
    // The two-arc launch bounce over 680 ms and the 3 DIP restore hop.
    for ms in [60, 200, 330, 500, 640] {
        let expected = layout::launch_bounce_dips(ms as f32 / 680.0);
        let lift = click(BounceKind::Launch, ms).expect("launching").lift;
        assert!((lift - expected).abs() < 0.01, "{ms}: {lift} != {expected}");
    }
    let hop = click(BounceKind::Restore, 130).expect("restoring").lift;
    assert!((hop - 3.0).abs() < 0.01, "{hop}");
    assert_eq!(click(BounceKind::Launch, 680), None);
    assert_eq!(click(BounceKind::Restore, 260), None);
    assert_eq!(stock.mouseover.effect, IconEffect::None);
    assert_eq!(appear_duration(&stock.appear), Duration::from_millis(220));
    assert_eq!(vanish_duration(&stock.vanish), CLOSE_DURATION);
    assert_eq!(press_scale_for(stock.press_depth), 0.86);
    let (squish, push) = tap_impulse(stock.press_depth);
    assert!((squish - 0.92).abs() < 0.001 && (push + 1.8).abs() < 0.001);

    // New icons grow from 45% and rise 8 DIP; closing ones shrink and sink.
    let first = appear_pose(&stock.appear, 0.0);
    assert!((first.scale_x - 0.45).abs() < 0.001 && first.lift == -8.0);
    assert_eq!(appear_pose(&stock.appear, 1.0), IconPose::REST);
    let half = vanish_pose(&stock.vanish, 0.5);
    assert_eq!((half.scale_x, half.sink, half.opacity), (0.5, 0.11, 0.75));
    let pinned = pinned_close_pose(&stock.vanish, 0.5);
    assert!((pinned.scale_x - 0.84).abs() < 0.001 && (pinned.sink - 0.08).abs() < 0.001);
}

#[test]
fn every_effect_starts_and_ends_at_rest() {
    for effect in IconEffect::ALL {
        let anim = event(effect, 100);
        for t in [0.0, 1.0, -1.0, 2.0, f32::NAN] {
            assert_eq!(
                effect_pose(&anim, 13.0, t),
                IconPose::REST,
                "{effect:?} {t}"
            );
        }
        // No visible jump into or out of the effect.
        for t in [0.0005, 0.9995] {
            let pose = effect_pose(&anim, 13.0, t);
            let turn = pose.angle_degrees.rem_euclid(360.0);
            assert!(turn.min(360.0 - turn) < 2.0, "{effect:?} {t}: {pose:?}");
            assert!(
                pose.lift.abs() < 0.1 && pose.shift.abs() < 0.2,
                "{effect:?}: {pose:?}"
            );
            assert!((pose.scale_x - 1.0).abs() < 0.02, "{effect:?}: {pose:?}");
            assert!((pose.opacity - 1.0).abs() < 0.02, "{effect:?}: {pose:?}");
        }
        let moves = (1..100).any(|i| effect_pose(&anim, 13.0, i as f32 / 100.0) != IconPose::REST);
        assert_eq!(moves, effect != IconEffect::None, "{effect:?}");
    }
}

#[test]
fn strength_and_repeat_scale_an_effect() {
    let peak = |strength| effect_pose(&event(IconEffect::Hop, strength), 10.0, 0.5).lift;
    assert_eq!((peak(50), peak(100), peak(200)), (5.0, 10.0, 20.0));
    // Spin strength counts whole turns.
    let turned = |strength| effect_pose(&event(IconEffect::Spin, strength), 0.0, 0.5).angle_degrees;
    assert_eq!((turned(100), turned(300)), (180.0, 540.0));

    let mut anim = event(IconEffect::Hop, 100);
    anim.repeat = 3;
    assert_eq!(
        event_total(&anim, Duration::ZERO),
        Duration::from_millis(1800)
    );
    let t0 = Instant::now();
    let at = |ms| {
        event_pose(
            &anim,
            10.0,
            Duration::ZERO,
            Some(t0),
            t0 + Duration::from_millis(ms),
        )
    };
    assert!(at(1500).is_some_and(|pose| pose.lift > 9.0));
    assert_eq!(at(1800), None);
    assert_eq!(
        event_total(&event(IconEffect::None, 100), Duration::ZERO),
        Duration::ZERO
    );
}

/// Height of `key`'s mouse-over effect, `None` when it is not playing.
fn hover_lift(
    effects: &[HoverEffect],
    key: &str,
    anim: &opentaskbar_core::settings::EventAnimation,
    now: Instant,
) -> Option<f32> {
    effects
        .iter()
        .find(|effect| effect.key == key)
        .and_then(|effect| effect.pose(anim, now))
        .map(|pose| pose.lift)
}

#[test]
fn mouse_over_effect_starts_once_per_visit() {
    let anim = event(IconEffect::Hop, 100);
    let t0 = Instant::now();
    let ms = |ms| t0 + Duration::from_millis(ms);
    let mut effects = Vec::new();
    assert!(advance_hover_effects(
        &mut effects,
        Some("a"),
        &anim,
        false,
        t0
    ));
    // Resting on the icon neither restarts nor, once played, replays it.
    assert!(!advance_hover_effects(
        &mut effects,
        Some("a"),
        &anim,
        false,
        ms(300)
    ));
    assert!(!advance_hover_effects(
        &mut effects,
        Some("a"),
        &anim,
        false,
        ms(900)
    ));
    assert_eq!(hover_lift(&effects, "a", &anim, ms(900)), None);
    // Leaving a finished effect forgets it, so returning plays it again.
    assert!(!advance_hover_effects(
        &mut effects,
        None,
        &anim,
        false,
        ms(1000)
    ));
    assert_eq!(effects.len(), 0);
    assert!(advance_hover_effects(
        &mut effects,
        Some("a"),
        &anim,
        false,
        ms(1100)
    ));
}

#[test]
fn moving_to_another_icon_never_cuts_an_effect_off() {
    let anim = event(IconEffect::Hop, 100);
    let t0 = Instant::now();
    let ms = |ms| t0 + Duration::from_millis(ms);
    // What `a` does when the pointer stays on it for the whole 600 ms play.
    let mut alone = Vec::new();
    advance_hover_effects(&mut alone, Some("a"), &anim, false, t0);

    let mut effects = Vec::new();
    advance_hover_effects(&mut effects, Some("a"), &anim, false, t0);
    assert!(advance_hover_effects(
        &mut effects,
        Some("b"),
        &anim,
        false,
        ms(100)
    ));
    assert!(advance_hover_effects(
        &mut effects,
        Some("c"),
        &anim,
        false,
        ms(200)
    ));
    advance_hover_effects(&mut effects, None, &anim, false, ms(250));
    for at in [260, 300, 450, 590] {
        assert_eq!(
            hover_lift(&effects, "a", &anim, ms(at)),
            hover_lift(&alone, "a", &anim, ms(at)),
            "{at} ms"
        );
    }
    // Every icon the pointer crossed is still mid-effect, each on its own clock.
    for key in ["a", "b", "c"] {
        assert!(
            hover_lift(&effects, key, &anim, ms(590)).is_some_and(|lift| lift > 0.0),
            "{key}"
        );
    }
    // Each is dropped only after its own play has finished.
    advance_hover_effects(&mut effects, None, &anim, false, ms(650));
    assert_eq!(effects.len(), 2);
    advance_hover_effects(&mut effects, None, &anim, false, ms(900));
    assert_eq!(effects.len(), 0);
}

#[test]
fn sweeping_back_does_not_restart_a_playing_effect() {
    let anim = event(IconEffect::Hop, 100);
    let t0 = Instant::now();
    let ms = |ms| t0 + Duration::from_millis(ms);
    let mut effects = Vec::new();
    advance_hover_effects(&mut effects, Some("a"), &anim, false, t0);
    advance_hover_effects(&mut effects, Some("b"), &anim, false, ms(150));
    let before = hover_lift(&effects, "a", &anim, ms(300));
    assert!(!advance_hover_effects(
        &mut effects,
        Some("a"),
        &anim,
        false,
        ms(300)
    ));
    assert_eq!(hover_lift(&effects, "a", &anim, ms(300)), before);
    assert_eq!(effects.len(), 2);
    assert_eq!(hover_lift(&effects, "a", &anim, ms(600)), None);
}

#[test]
fn every_repeat_plays_after_the_pointer_leaves() {
    let mut anim = event(IconEffect::Hop, 100);
    anim.repeat = 3;
    let t0 = Instant::now();
    let ms = |ms| t0 + Duration::from_millis(ms);
    let mut effects = Vec::new();
    advance_hover_effects(&mut effects, Some("a"), &anim, false, t0);
    advance_hover_effects(&mut effects, Some("b"), &anim, false, ms(100));
    // Middle of the third play.
    assert!(hover_lift(&effects, "a", &anim, ms(1500)).is_some_and(|lift| lift > 0.0));
    assert_eq!(hover_lift(&effects, "a", &anim, ms(1800)), None);
}

#[test]
fn looping_mouse_over_effect_finishes_its_play_after_the_pointer_leaves() {
    let mut anim = event(IconEffect::Hop, 100);
    anim.repeat = 4;
    let t0 = Instant::now();
    let ms = |ms| t0 + Duration::from_millis(ms);
    let mut effects = Vec::new();
    advance_hover_effects(&mut effects, Some("a"), &anim, true, t0);
    assert!(hover_lift(&effects, "a", &anim, ms(60_300)).is_some_and(|lift| lift > 0.0));
    // Leave for another icon 150 ms into a play: it continues, then ends.
    let before = hover_lift(&effects, "a", &anim, ms(6150)).expect("looping");
    advance_hover_effects(&mut effects, Some("b"), &anim, true, ms(6150));
    let after = hover_lift(&effects, "a", &anim, ms(6150)).expect("finishing");
    assert!((before - after).abs() < 0.01, "{before} -> {after}");
    assert!(hover_lift(&effects, "a", &anim, ms(6590)).is_some());
    assert_eq!(hover_lift(&effects, "a", &anim, ms(6600)), None);

    // Returning while a loop is finishing resumes it without a jump.
    advance_hover_effects(&mut effects, None, &anim, true, ms(6750));
    let leaving = hover_lift(&effects, "b", &anim, ms(6800)).expect("finishing");
    assert!(!advance_hover_effects(
        &mut effects,
        Some("b"),
        &anim,
        true,
        ms(6800)
    ));
    let resumed = hover_lift(&effects, "b", &anim, ms(6800)).expect("looping again");
    assert!((leaving - resumed).abs() < 0.01, "{leaving} -> {resumed}");
    assert!(hover_lift(&effects, "b", &anim, ms(30_300)).is_some());
}

#[test]
fn rotated_icon_matrix_keeps_its_centre_still() {
    use dcomp::rotated_matrix;
    assert_eq!(
        rotated_matrix(2.0, 3.0, 10.0, 20.0, 0.0, (5.0, 5.0)),
        [2.0, 0.0, 0.0, 3.0, 10.0, 20.0]
    );
    // A 64 px surface drawn at half size with its middle at (26, 36).
    let [m11, m12, m21, m22, m31, m32] = rotated_matrix(0.5, 0.5, 10.0, 20.0, 90.0, (26.0, 36.0));
    let map = |x: f32, y: f32| (x * m11 + y * m21 + m31, x * m12 + y * m22 + m32);
    let centre = map(32.0, 32.0);
    assert!((centre.0 - 26.0).abs() < 0.001 && (centre.1 - 36.0).abs() < 0.001);
    // A quarter turn clockwise moves the top-left corner to the top right.
    let corner = map(0.0, 0.0);
    assert!((corner.0 - 42.0).abs() < 0.001 && (corner.1 - 20.0).abs() < 0.001);
}

#[test]
fn custom_magnification_overrides_the_preset_and_may_exceed_it() {
    let mut settings = DockSettings::default();
    let stock = profile_max_scale(&settings);
    settings.fisheye_intensity = opentaskbar_core::settings::FisheyeIntensity::Strong;
    assert_eq!(
        profile_max_scale(&settings),
        1.5,
        "presets keep their ceiling"
    );
    settings.icon_animations.magnify_size = Some(185);
    assert!((profile_max_scale(&settings) - 1.85).abs() < 0.001);
    settings.icon_animations.magnify_size = Some(900);
    assert_eq!(profile_max_scale(&settings), 2.0);
    settings.icon_animations.magnify_size = None;
    settings.fisheye_intensity = opentaskbar_core::settings::FisheyeIntensity::default();
    assert_eq!(profile_max_scale(&settings), stock);
}

#[test]
fn extreme_magnify_size_values_stay_in_range() {
    let settings = DockSettings::default();
    for percent in [i32::MIN, -100, 0, 100, 101, 200, i32::MAX] {
        let animations = IconAnimationSettings {
            magnify_size: Some(percent),
            ..IconAnimationSettings::default()
        };
        let peak = profile_peak_with_animations(&settings, &animations);
        assert!(peak.is_finite(), "{percent} -> {peak}");
        assert!(
            (0.0..=(MAX_FISHEYE_SCALE - 1.0)).contains(&peak),
            "{percent} -> {peak}"
        );
    }
}

#[test]
fn animation_edits_apply_live_and_survive_the_settings_file() {
    use opentaskbar_core::settings::{VanishEffect, load_from, save_to};

    let dir = std::env::temp_dir().join(format!("opentaskbar-anim-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("settings.json");
    save_to(&path, &DockSettings::default()).expect("save");
    let current = load_from(&path);

    let mut edited = current.clone();
    edited.icon_animations.magnify_size = Some(170);
    edited.icon_animations.launch.set_effect(IconEffect::Spin);
    edited.icon_animations.vanish.effect = VanishEffect::Drop;
    edited.icon_animations.mouseover_loops = true;
    save_to(&path, &edited).expect("save");
    let next = load_from(&path);
    assert_eq!(next.icon_animations, edited.icon_animations);
    assert!(is_animation_only_change(&current, &next));
    assert!(!is_animation_only_change(&current, &current.clone()));
    let mut mixed = next.clone();
    mixed.dock_scale = 0.7;
    assert!(!is_animation_only_change(&current, &mixed));

    let mut micro = current.clone();
    assert!(!micro_animations_effective(&micro), "opt-in");
    micro.micro_animations = true;
    assert!(is_animation_only_change(&current, &micro));
    assert!(micro_animations_effective(&micro));
    micro.focus_mode = true;
    assert!(!micro_animations_effective(&micro));
    micro.focus_mode = false;
    micro.animations_enabled = false;
    assert!(!micro_animations_effective(&micro));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reserved_strip_ends_at_the_top_of_the_visible_bar() {
    let settings = DockSettings::default();
    let metrics = EffectiveMetrics {
        height_dips: Some(30.0),
        bottom_gap_dips: Some(6),
        ..EffectiveMetrics::default()
    };
    assert_eq!(metrics.reserved_strip_px(&settings, 1.0), 36);
    // Scaled displays round up so a maximized window never covers the bar.
    assert_eq!(metrics.reserved_strip_px(&settings, 1.25), 45);

    // Auto height follows the size profile, with no extra headroom.
    let auto = EffectiveMetrics {
        bottom_gap_dips: Some(0),
        ..EffectiveMetrics::default()
    };
    assert_eq!(
        auto.reserved_strip_px(&settings, 1.0),
        pill_height_dips(&settings).ceil() as i32
    );
}

#[test]
fn recycle_bin_visual_only_updates_for_a_change_or_missing_active_surface() {
    use crate::dock::state::recycle_bin_visual_is_current;

    for full in [false, true] {
        assert!(recycle_bin_visual_is_current(full, full, true));
        assert!(!recycle_bin_visual_is_current(full, full, false));
        assert!(!recycle_bin_visual_is_current(full, !full, true));
        assert!(!recycle_bin_visual_is_current(full, !full, false));
    }
}

#[test]
fn recycle_bin_surface_px_keeps_dcomp_downscale_in_alias_free_range() {
    use crate::dock::state::recycle_bin_surface_px;
    use crate::platform::icon_cache::{ICON_PX, RECYCLE_BIN_ICON_PX};

    for (icon_dips, dpi) in [(36.0_f32, 1.0_f32), (44.0, 1.0), (44.0, 1.5), (48.0, 2.0)] {
        let surf_px = recycle_bin_surface_px(icon_dips, dpi);
        assert!((ICON_PX..=RECYCLE_BIN_ICON_PX).contains(&surf_px));
        let resting_scale = (icon_dips * dpi) / surf_px as f32;
        assert!(
            (0.5..=1.0).contains(&resting_scale),
            "resting scale {resting_scale} out of alias-free range for ({icon_dips}, {dpi})"
        );
    }
    assert_eq!(recycle_bin_surface_px(0.0, 1.0), ICON_PX);
    assert_eq!(recycle_bin_surface_px(300.0, 2.0), RECYCLE_BIN_ICON_PX);
}

#[test]
fn dock_icon_surface_px_tracks_dpi_and_magnification_within_buckets() {
    use crate::dock::state::{DOCK_ICON_BUCKETS, dock_icon_surface_px};
    use crate::platform::icon_cache::{ICON_PX, RECYCLE_BIN_ICON_PX};

    // Resting 100% DPI dock stays at 64 px (no unnecessary VRAM growth).
    assert_eq!(dock_icon_surface_px(44.0, 1.0, 1.0), 64);
    assert_eq!(dock_icon_surface_px(48.0, 1.0, 1.0), 64);

    // 100% DPI magnified 48 DIP dock steps up to 96 px so magnification does not upscale.
    assert_eq!(dock_icon_surface_px(48.0, 1.0, 1.5), 96);

    // 150% DPI dock steps up to 96 px at rest and 128 px with magnification.
    assert_eq!(dock_icon_surface_px(48.0, 1.5, 1.0), 96);
    assert_eq!(dock_icon_surface_px(48.0, 1.5, 1.5), 128);

    // 200% DPI dock steps up to 192 / 256 px for large magnified icons.
    assert_eq!(dock_icon_surface_px(48.0, 2.0, 1.5), 192);
    assert_eq!(dock_icon_surface_px(64.0, 2.0, 2.0), 256);

    // Bounds and degenerate inputs clamp cleanly to a known bucket.
    assert_eq!(dock_icon_surface_px(0.0, 1.0, 1.0), ICON_PX);
    assert_eq!(dock_icon_surface_px(f32::NAN, f32::INFINITY, -2.0), ICON_PX);
    assert_eq!(dock_icon_surface_px(200.0, 2.0, 2.0), RECYCLE_BIN_ICON_PX);

    for (icon_dips, dpi, max_scale) in [
        (36.0_f32, 1.0_f32, 1.0_f32),
        (44.0, 1.25, 1.5),
        (48.0, 1.5, 1.5),
        (48.0, 2.0, 1.5),
        (64.0, 2.0, 1.8),
    ] {
        let px = dock_icon_surface_px(icon_dips, dpi, max_scale);
        assert!(DOCK_ICON_BUCKETS.contains(&px), "unexpected bucket {px}");
        let peak_px = (icon_dips * dpi * max_scale).ceil() as u32;
        assert!(
            px >= peak_px.min(RECYCLE_BIN_ICON_PX),
            "surface {px}px would upscale peak {peak_px}px for ({icon_dips}, {dpi}, {max_scale})"
        );
    }
}

#[test]
fn dock_icon_surface_px_stays_near_twice_the_resting_size() {
    use crate::dock::state::dock_icon_surface_px;

    // A strongly magnified small dock used to rest on a surface nearly three
    // times its size, where linear sampling skips source pixels.
    assert_eq!(dock_icon_surface_px(34.0, 1.0, 2.0), 80);
    assert_eq!(dock_icon_surface_px(34.0, 1.5, 2.0), 112);
    assert_eq!(dock_icon_surface_px(48.0, 1.5, 1.8), 160);

    for icon_dips in [28.0_f32, 34.0, 38.0, 44.0, 48.0, 64.0] {
        for dpi in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            for max_scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
                let resting = icon_dips * dpi;
                let px = dock_icon_surface_px(icon_dips, dpi, max_scale);
                let peak = (resting * max_scale).ceil().min((resting * 2.0).floor());
                assert!(
                    px as f32 >= peak.min(256.0),
                    "{px}px upscales the {peak}px peak of ({icon_dips}, {dpi}, {max_scale})"
                );
                assert!(
                    px == 64 || px as f32 <= resting * 2.5,
                    "{px}px skips pixels at {resting}px for ({icon_dips}, {dpi}, {max_scale})"
                );
            }
        }
    }
}

#[test]
fn resting_icons_cover_whole_pixels() {
    // A 60 px icon centred on a half pixel lands 1:1 on the grid.
    assert_eq!(
        flyouts::icon_rect_px((10.5, 7.25, 60.0, 60.0), true),
        (11.0, 7.0, 60.0, 60.0)
    );
    // A fractional size rounds about the same centre.
    let (x, y, w, h) = flyouts::icon_rect_px((100.3, 40.7, 42.5, 42.5), true);
    assert_eq!((w, h), (43.0, 43.0));
    for (start, size, centre) in [(x, w, 121.55_f32), (y, h, 61.95)] {
        assert_eq!(start.fract(), 0.0);
        assert!((start + size * 0.5 - centre).abs() <= 0.5);
    }
    // Moving icons keep the sub-pixel path; a vanished one never pops back to a pixel.
    let moving = (100.3, 40.7, 42.5, 42.5);
    assert_eq!(flyouts::icon_rect_px(moving, false), moving);
    let vanished = (100.3, 40.7, 0.0, 0.0);
    assert_eq!(flyouts::icon_rect_px(vanished, true), vanished);
}

#[test]
fn still_icons_stay_snapped_while_a_neighbour_moves() {
    let still = dcomp::NodeState::default();
    let moving = dcomp::NodeState::default();
    let rest = [10.5, 7.25, 60.0, 60.0];
    assert!(!still.holds_rect(rest), "the first frame has no history");
    moving.holds_rect(rest);
    for frame in 1..=3_u8 {
        assert!(still.holds_rect(rest));
        assert!(!moving.holds_rect([10.5 + f32::from(frame), 7.25, 60.0, 60.0]));
    }
    assert!(
        moving.holds_rect([13.5, 7.25, 60.0, 60.0]),
        "it came to rest"
    );
}

#[test]
fn only_time_driven_chips_join_the_animation_tick() {
    for id in ["media", "battery", "twitch", "kick"] {
        assert!(visual::chip_moves_with_time(id), "{id}");
    }
    for id in ["clock", "weather", "stats", "currency:EUR-TRY", "awake"] {
        assert!(!visual::chip_moves_with_time(id), "{id}");
    }
}

#[test]
fn animation_tick_reflows_by_the_full_refresh_tolerance() {
    assert!(!visual::chip_needs_reflow((120.0, 0.0), (120.4, 0.0)));
    assert!(visual::chip_needs_reflow((120.0, 0.0), (120.6, 0.0)));
    assert!(visual::chip_needs_reflow((120.0, 0.0), (119.4, 0.0)));
    // Details can open by as much as the chip itself shrinks.
    assert!(visual::chip_needs_reflow((120.0, 0.0), (120.0, 24.0)));
}

/// The full pass is the fallback, so the animation tick has to hand over before it
/// painted anything: a half-painted strip would lose the redraw request.
#[test]
fn animation_tick_decides_before_it_paints() {
    let src = include_str!("visual.rs");
    let body = src
        .split("fn repaint_time_driven_chips")
        .nth(1)
        .and_then(|rest| rest.split("\n    fn ").next())
        .expect("animation repaint exists");
    let paint = body
        .find("self.paint_dock_widget_chip_with_spec(")
        .expect("it paints with the measured spec");
    assert!(body.rfind("return None;").expect("fallback") < paint);
    assert!(body[..paint].contains("chip_needs_reflow("));
    assert!(body[..paint].contains("island.tick();"));
}

/// The frame is measured before the chips step their own width.
#[test]
fn chip_width_steps_discard_the_measured_frame() {
    let src = include_str!("sync/visuals.rs");
    let changed = src
        .split("if chip_width_changed {")
        .nth(1)
        .and_then(|rest| rest.split('}').next())
        .expect("width change branch exists");
    for reset in [
        "prepared = None;",
        "growth = None;",
        "layout_moving = true;",
    ] {
        assert!(changed.contains(reset), "missing `{reset}`");
    }
}

#[test]
fn recycle_bin_uses_shell_button_lift() {
    // The bin is a trailing shell button: hover lifts it to the same 1.07 as
    // Start/Search/Task View, rest sits at 1.0, no fisheye magnification, so
    // pointer proximity to the bin center is irrelevant.
    assert_eq!(bin_hover_target(true), 1.07);
    assert_eq!(bin_hover_target(false), 1.0);

    // The bin's hover spring shares the shell buttons' stock motion
    // (stiffness * 1.15, damping * 1.1, ceiling 1.10): stepping it from rest
    // must settle at the 1.07 target without overshooting the ceiling.
    let (k, c) = layout::fisheye_spring_params(true);
    let dt = 1.0 / 120.0;
    let (mut scale, mut vel) = (1.0_f32, 0.0_f32);
    let mut settled = false;
    for _ in 0..480 {
        let (next, next_vel, done) = layout::step_spring_with(
            scale,
            bin_hover_target(true),
            vel,
            dt,
            1.10,
            k * 1.15,
            c * 1.1,
        );
        scale = next;
        vel = next_vel;
        assert!(
            scale <= 1.10,
            "bin scale must not exceed the shell-spring ceiling, got {scale}"
        );
        settled = done;
        if done {
            break;
        }
    }
    assert!(settled, "bin hover spring must settle");
    assert!(
        (scale - 1.07).abs() < 0.005,
        "bin must settle at the 1.07 shell-button lift, got {scale}"
    );

    // Releasing hover returns the bin to rest.
    let mut settled = false;
    for _ in 0..480 {
        let (next, next_vel, done) = layout::step_spring_with(
            scale,
            bin_hover_target(false),
            vel,
            dt,
            1.10,
            k * 1.15,
            c * 1.1,
        );
        scale = next;
        vel = next_vel;
        settled = done;
        if done {
            break;
        }
    }
    assert!(settled, "bin release spring must settle");
    assert!(
        (scale - 1.0).abs() < 0.005,
        "bin must return to rest scale 1.0, got {scale}"
    );
}

#[test]
fn shell_button_colors_are_independent_and_fall_back_to_the_theme() {
    let settings = DockSettings {
        start_button_color: Some("#FF8800".to_owned()),
        search_button_color: Some("not a colour".to_owned()),
        ..DockSettings::default()
    };
    let start = shell_button_color(&settings, ShellButton::Start).map(|c| (c.r, c.g, c.b, c.a));
    assert_eq!(start, Some((0xff, 0x88, 0x00, 0xff)));
    assert!(shell_button_color(&settings, ShellButton::Search).is_none());
    assert!(shell_button_color(&settings, ShellButton::TaskView).is_none());
    assert!(shell_button_color(&settings, ShellButton::NotificationCenter).is_none());
}

#[test]
fn dock_surface_key_tracks_quarter_hours_and_visible_clock_seconds_independently() {
    use crate::dock::dynamic_island::SkyTime;
    let key = |minutes, time: &str, layout| {
        let spec = dcomp::WidgetChipSpec::Clock {
            layout,
            appearance: opentaskbar_core::settings::ClockAppearance::Original,
            sky_time: SkyTime::from_minutes(minutes),
            time: time.to_owned(),
            date: String::new(),
            weekday: String::new(),
            hour: 10,
            minute: 0,
            second: None,
            day: 22,
            month_short: "Dec".to_owned(),
            weekday_full: "Tuesday".to_owned(),
            year: 2026,
            tz_label: "UTC+0".to_owned(),
            numeric_date: false,
            font: None,
        };
        let mut key = String::new();
        spec.write_cache_key(&mut key);
        key
    };
    use opentaskbar_core::settings::ClockDateLayout::{Below, Beside, DateFirst};
    assert_eq!(key(600, "10:00", Beside), key(614, "10:00", Beside));
    assert_ne!(key(614, "10:00", Beside), key(615, "10:00", Beside));
    assert_ne!(key(600, "10:00:00", Beside), key(600, "10:00:01", Beside));
    assert_ne!(key(600, "10:00", Beside), key(600, "10:00", DateFirst));
    assert_ne!(key(600, "10:00", Beside), key(600, "10:00", Below));

    // Midnight rollover (23:59 Dec 22 -> 00:00 Dec 23) invalidates cache key for every appearance.
    for appearance in opentaskbar_core::settings::ClockAppearance::ALL {
        let before = dcomp::WidgetChipSpec::Clock {
            layout: Beside,
            appearance,
            sky_time: SkyTime::from_minutes(23 * 60 + 59),
            time: "23:59".to_owned(),
            date: "Tue 22 Dec".to_owned(),
            weekday: "Tue".to_owned(),
            hour: 23,
            minute: 59,
            second: None,
            day: 22,
            month_short: "Dec".to_owned(),
            weekday_full: "Tuesday".to_owned(),
            year: 2026,
            tz_label: "UTC+3".to_owned(),
            numeric_date: false,
            font: None,
        };
        let after = dcomp::WidgetChipSpec::Clock {
            layout: Beside,
            appearance,
            sky_time: SkyTime::from_minutes(0),
            time: "00:00".to_owned(),
            date: "Wed 23 Dec".to_owned(),
            weekday: "Wed".to_owned(),
            hour: 0,
            minute: 0,
            second: None,
            day: 23,
            month_short: "Dec".to_owned(),
            weekday_full: "Wednesday".to_owned(),
            year: 2026,
            tz_label: "UTC+3".to_owned(),
            numeric_date: false,
            font: None,
        };
        let mut k_before = String::new();
        let mut k_after = String::new();
        before.write_cache_key(&mut k_before);
        after.write_cache_key(&mut k_after);
        assert_ne!(k_before, k_after);
    }
}

#[test]
fn changing_a_display_dock_size_rebuilds_the_docks() {
    let prev = DockSettings::default();
    let mut next = prev.clone();
    assert!(!monitor_topology_changed(&prev, &next));
    next.set_display_dock_scale("DISPLAY2", 1.2);
    assert!(monitor_topology_changed(&prev, &next));
    next.set_display_dock_scale("DISPLAY2", 1.0);
    assert!(!monitor_topology_changed(&prev, &next));
}

#[test]
fn the_seconds_timer_aims_just_past_the_next_second() {
    use super::visual::clock_second_delay_ms;
    assert_eq!(clock_second_delay_ms(0), 1030);
    assert_eq!(clock_second_delay_ms(500), 530);
    // An early wake-up still in the old second re-arms for a few ms, not a second.
    assert_eq!(clock_second_delay_ms(995), 35);
}

#[test]
fn widget_animation_pauses_while_the_dock_is_hidden_covered_or_suspended() {
    // Visible dock: animate.
    assert!(visual::widget_anim_gate_open(false, false, 0.0, false));
    // A hide in progress still shows the chips until it has (nearly) finished.
    assert!(visual::widget_anim_gate_open(false, true, 0.5, false));
    assert!(!visual::widget_anim_gate_open(false, true, 0.98, false));
    assert!(!visual::widget_anim_gate_open(false, true, 1.0, false));
    // Revealing again re-opens the gate immediately, whatever the progress.
    assert!(visual::widget_anim_gate_open(false, false, 1.0, false));
    // Fullscreen app on this monitor, or a locked session / display off.
    assert!(!visual::widget_anim_gate_open(false, false, 0.0, true));
    assert!(!visual::widget_anim_gate_open(true, false, 0.0, false));
}

#[test]
fn only_widget_less_docks_skip_widget_telemetry_and_quota_alerts() {
    // Main dock always renders widgets.
    assert!(!visual::dock_renders_no_widgets(false, false, false));
    assert!(!visual::dock_renders_no_widgets(false, false, true));
    // Secondary dock follows the secondary widgets setting.
    assert!(!visual::dock_renders_no_widgets(false, true, true));
    assert!(visual::dock_renders_no_widgets(false, true, false));
    // A light strip never shows widgets.
    assert!(visual::dock_renders_no_widgets(true, true, true));
}

#[test]
fn settings_reload_resets_session_max_scale_to_uncapped() {
    // Regression (H4): the reload reset used 1.0 as a sentinel, but several
    // consumers apply session_max_scale as a plain `.min()` cap, pinning
    // magnification at the merge floor and keeping the spring awake. The
    // reset must restore the uncapped MAX_FISHEYE_SCALE like the other sites.
    let src = include_str!("sync/settings.rs");
    assert!(
        src.contains("self.session_max_scale = layout::MAX_FISHEYE_SCALE;"),
        "reload reset must restore the uncapped session maximum"
    );
    assert!(
        !src.contains("self.session_max_scale = 1.0;"),
        "1.0 is a hard cap for .min() consumers, not an uncapped reset"
    );
}

#[test]
fn widget_less_docks_gate_telemetry_ticks_and_quota_alerts() {
    let src = dock_production_sources();
    assert!(src.contains("if poll && self.polls_widget_telemetry() {"));
    assert!(src.contains("!self.renders_no_widgets() || self.overflow_runtime_settings.is_some()"));
    assert!(src.contains("self.widget_runtime.tick(settings);"));
    assert!(src.contains("!self.renders_no_widgets() && self.check_ai_quota_resets()"));
    assert!(src.contains("self.evict_expired_genie_snapshots(Instant::now());"));
    assert!(src.contains("self.release_genie_snapshots_if_disabled();"));
}

#[test]
fn interaction_widget_refresh_repaints_without_polling_telemetry() {
    // WIDGET-14: hover/click requests are coalesced by the 120 ms throttle, so
    // they must only rebuild chips and geometry; `TIMER_WIDGETS` keeps driving
    // the telemetry poll.
    let src = include_str!("visual.rs");
    let throttled = src
        .split("pub(crate) fn refresh_widgets_throttled")
        .nth(1)
        .expect("throttled refresh exists");
    assert!(throttled.contains("self.refresh_widgets_interaction()"));
    let interaction = src
        .split("pub(crate) fn refresh_widgets_interaction")
        .nth(1)
        .and_then(|rest| rest.split("fn refresh_widgets_inner").next())
        .expect("interaction refresh exists");
    assert!(interaction.contains("self.refresh_widgets_inner(false)"));
    let inner = src
        .split("fn refresh_widgets_inner")
        .nth(1)
        .expect("shared refresh exists");
    assert!(
        inner.contains("if poll && self.polls_widget_telemetry()"),
        "the telemetry poll must be conditional on the refresh origin"
    );
}

fn flicker_window(hwnd: usize, exe: &str) -> RunningWindow {
    RunningWindow {
        hwnd,
        pid: 42,
        title: "Window".into(),
        exe_path: exe.into(),
        is_foreground: false,
        aumid: "".into(),
    }
}

/// One grace-gated reconcile with scripted visibility, as `sync_slots` runs it.
fn flicker_reconcile(
    windows: &mut Vec<RunningWindow>,
    hidden_since: &mut HashMap<usize, Instant>,
    slots: &[DockSlot],
    hidden: Option<usize>,
    now: Instant,
) -> Vec<DockSlot> {
    let visible = |hwnd| Some(hwnd) != hidden;
    prune_hidden_windows(windows, hidden_since, now, |_| true, visible);
    let mut next = build_slots(&[], windows, slots);
    keep_closing_slots(slots, &mut next, now, visible);
    next
}

#[test]
fn hidden_window_grace_defers_prune_and_stops_flicker_churn() {
    assert_eq!(
        WINDOW_HIDDEN_GRACE,
        layout::PERIODIC_WINDOW_SNAPSHOT_RECONCILE
    );
    let start = Instant::now();
    let after = |ms| start + Duration::from_millis(ms);
    let leaves =
        |alive, visible, since, now| hidden_window_should_leave(alive, visible, since, now);
    assert!(leaves(false, true, None, start));
    assert!(!leaves(true, false, None, start));
    let grace_ms = WINDOW_HIDDEN_GRACE.as_millis() as u64;
    assert!(!leaves(true, false, Some(start), after(300)));
    assert!(!leaves(true, false, Some(start), after(grace_ms - 50)));
    assert!(leaves(true, false, Some(start), after(grace_ms)));
    assert!(!leaves(true, true, Some(start), after(900)));

    let mut windows = vec![flicker_window(1, r"C:\Apps\One.exe")];
    let mut hidden_since = HashMap::new();
    let visible = |_| true;
    let hidden = |_| false;
    assert!(!prune_hidden_windows(
        &mut windows,
        &mut hidden_since,
        start,
        |_| true,
        hidden
    ));
    assert!(hidden_since.contains_key(&1));
    assert!(!prune_hidden_windows(
        &mut windows,
        &mut hidden_since,
        after(300),
        |_| true,
        visible
    ));
    assert!(
        hidden_since.is_empty(),
        "showing again clears the grace entry"
    );
    assert!(prune_hidden_windows(
        &mut windows,
        &mut hidden_since,
        after(400),
        |_| false,
        visible
    ));
    assert!(windows.is_empty(), "destroyed windows leave at once");
}

#[test]
fn a_snapshot_taken_while_hidden_keeps_the_window_within_grace() {
    let start = Instant::now();
    let previous = vec![flicker_window(1, r"C:\Apps\One.exe")];
    let keep = |since: &HashMap<usize, Instant>, now, visible: bool| {
        keep_graced_windows(&previous, Vec::new(), since, now, |_| true, |_| visible).len()
    };
    let first_seen = HashMap::from([(1, start)]);
    assert_eq!(keep(&HashMap::new(), start, false), 1);
    assert_eq!(
        keep(&first_seen, start + Duration::from_millis(700), false),
        1
    );
    assert_eq!(
        keep(&first_seen, start + Duration::from_millis(700), true),
        1
    );
    assert_eq!(keep(&first_seen, start + WINDOW_HIDDEN_GRACE, false), 0);
    assert_eq!(
        keep(&HashMap::new(), start, true),
        0,
        "a visible absentee follows hysteresis"
    );
    let dead = keep_graced_windows(
        &previous,
        Vec::new(),
        &first_seen,
        start,
        |_| false,
        |_| false,
    );
    assert!(dead.is_empty());
}

#[test]
fn flickering_window_never_oscillates_slots() {
    let start = Instant::now();
    let mut windows = vec![
        flicker_window(1, r"C:\Apps\One.exe"),
        flicker_window(2, r"C:\Apps\Two.exe"),
    ];
    let mut hidden_since = HashMap::new();
    let first = build_slots(&[], &windows, &[]);
    let mut slots = first.clone();
    for (ms, hidden) in [(100, None), (200, Some(1)), (800, Some(1)), (900, None)] {
        let now = start + Duration::from_millis(ms);
        slots = flicker_reconcile(&mut windows, &mut hidden_since, &slots, hidden, now);
        assert_eq!(slots.len(), first.len());
        for (slot, original) in slots.iter().zip(&first) {
            assert_eq!(slot.key, original.key);
            assert_eq!(slot.open_started, original.open_started);
            assert_eq!(slot.bounce_started, original.bounce_started);
            assert_eq!(slot.close_started, None);
        }
    }
}

#[test]
fn genuinely_hidden_window_closes_once_after_grace() {
    let start = Instant::now();
    let mut windows = vec![flicker_window(1, r"C:\Apps\One.exe")];
    let mut hidden_since = HashMap::new();
    let mut slots = build_slots(&[], &windows, &[]);
    slots = flicker_reconcile(&mut windows, &mut hidden_since, &slots, Some(1), start);
    let gone = start + WINDOW_HIDDEN_GRACE;
    slots = flicker_reconcile(&mut windows, &mut hidden_since, &slots, Some(1), gone);
    assert_eq!(slots.len(), 1);
    assert!(slots[0].is_exiting());
    let expired = gone + slots[0].close_duration;
    for now in [expired, expired + Duration::from_secs(1)] {
        slots = flicker_reconcile(&mut windows, &mut hidden_since, &slots, Some(1), now);
        assert!(slots.is_empty());
    }
}

#[test]
fn reappearing_window_after_recent_close_restores_without_bounce() {
    assert_eq!(RECENTLY_CLOSED_TTL, Duration::from_secs(2));
    let settings = DockSettings {
        animations_enabled: true,
        ..Default::default()
    };
    let start = Instant::now();
    let window = flicker_window(1, r"C:\Apps\One.exe");
    let windows = std::slice::from_ref(&window);
    // A non-empty previous strip makes the newcomer a launch.
    let other = build_slots(&[], &[flicker_window(2, r"C:\Apps\Two.exe")], &[]);
    let born = build_slots_for(&[], windows, &other, &settings);
    assert!(born[0].open_started.is_some());

    let mut recent = Vec::new();
    record_recently_closed(&mut recent, [born[0].key.clone()], start);
    let mut restored = born.clone();
    restore_recently_closed(
        &other,
        &mut restored,
        &recent,
        start + Duration::from_secs(1),
    );
    assert_eq!(restored[0].open_started, None);
    assert_eq!(restored[0].indicator_presence, 1.0);

    let mut late = born.clone();
    restore_recently_closed(&other, &mut late, &recent, start + RECENTLY_CLOSED_TTL);
    assert!(late[0].open_started.is_some());

    record_recently_closed(
        &mut recent,
        (0..RECENTLY_CLOSED_CAPACITY * 2).map(|index| format!("exe:{index}")),
        start,
    );
    assert_eq!(recent.len(), RECENTLY_CLOSED_CAPACITY);
}

#[test]
fn exiting_slot_inserts_between_surviving_neighbors() {
    let slots = |names: &[&str]| {
        let windows: Vec<RunningWindow> = names
            .iter()
            .enumerate()
            .map(|(index, name)| flicker_window(index + 1, &format!(r"C:\Apps\{name}.exe")))
            .collect();
        build_slots(&[], &windows, &[])
    };
    let previous = slots(&["A", "B", "C"]);
    assert_eq!(exiting_insert_index(&previous, &slots(&["A", "C"]), 1), 1);
    assert_eq!(exiting_insert_index(&previous, &slots(&["C"]), 1), 0);
    assert_eq!(exiting_insert_index(&previous, &slots(&["A"]), 1), 1);
}

#[test]
fn unicode_pinned_shortcuts_keep_slot_stability_and_window_matching() {
    let settings = DockSettings {
        animations_enabled: true,
        ..Default::default()
    };
    let pins = vec![
        PinnedApp {
            name: "Ðrαҡønÿεɭ".into(),
            launch_path: r"C:\Users\Test\TaskBar\Ðrαҡønÿεɭ Shortcut.lnk".into(),
            target_exe: Some(r"C:\Games\Ðrαҡønÿεɭ.exe".into()),
            aumid: None,
            icon_source: r"C:\Games\Ðrαҡønÿεɭ.exe".into(),
        },
        PinnedApp {
            name: "İstanbul".into(),
            launch_path: r"C:\Users\Test\TaskBar\İstanbul Shortcut.lnk".into(),
            target_exe: Some(r"C:\Apps\İstanbul.exe".into()),
            aumid: None,
            icon_source: r"C:\Apps\İstanbul.exe".into(),
        },
        PinnedApp {
            name: "Şirket Ğün".into(),
            launch_path: r"C:\Users\Test\TaskBar\Şirket_Ğün.lnk".into(),
            target_exe: None,
            aumid: None,
            icon_source: r"C:\Users\Test\TaskBar\Şirket_Ğün.lnk".into(),
        },
    ];
    let running = vec![
        flicker_window(10, r"C:\Games\ðrαҡønÿεɭ.exe"),
        flicker_window(11, "C:\\Apps\\i\u{307}stanbul.exe"),
        // Matches the third pin via Priority 3 fallback filename stem.
        flicker_window(12, r"C:\Portable\şirket_ğün.exe"),
    ];

    let mut settled = build_slots_for(&pins, &running, &[], &settings);
    assert_eq!(settled.len(), pins.len());
    for slot in &mut settled {
        assert!(slot.pinned);
        assert_eq!(slot.windows.len(), 1);
        slot.open_started = None;
        slot.bounce_started = None;
        slot.scale = 1.25;
    }

    let mut current = settled.clone();
    for _ in 0..4 {
        current = build_slots_for(&pins, &running, &current, &settings);
        assert_eq!(current.len(), pins.len());
        for (slot, original) in current.iter().zip(settled.iter()) {
            assert_eq!(slot.key, original.key);
            assert_eq!(slot.open_started, None);
            assert_eq!(slot.bounce_started, None);
            assert_eq!(slot.close_started, None);
            assert!((slot.scale - 1.25).abs() < f32::EPSILON);
            assert_eq!(slot.windows.len(), 1);
        }
    }

    assert!(pins::spec_matches_pin(
        &pins[0].launch_path.to_lowercase(),
        &pins[0]
    ));
    assert!(pins::spec_matches_pin(&running[1].exe_path, &pins[1]));
    assert!(!pins::spec_matches_pin(r"C:\Apps\Istanbul.exe", &pins[1]));
    let mut lower_pin = pins[2].clone();
    lower_pin.launch_path = lower_pin.launch_path.to_lowercase();
    assert!(pins::pins_share_identity(&pins[2], &lower_pin));

    // Saved raw executable paths must still match Unicode-lowercased `exe:` tokens.
    assert!(layout::content_token_matches(
        &format!("exe:{}", normalized_exe_path(r"C:\Games\Ðrαҡønÿεɭ.exe")),
        r"C:\Games\Ðrαҡønÿεɭ.exe",
    ));
    assert!(layout::content_token_matches(
        &format!("exe:{}", normalized_exe_path(r"C:\Apps\İstanbul.exe")),
        r"C:\Apps\İstanbul.exe",
    ));
}

#[test]
fn frame_scratch_resets_missing_cells_and_retains_capacity() {
    let mut scratch = FrameScratch::default();
    scratch.reset(4, 10.0, 2);
    scratch.app_centers[0] = 50.0;
    scratch.stack_rects[0].0 = 12.0;
    scratch.widget_rects.push((0, DipRect::default()));
    let buffers = (
        scratch.app_centers.as_ptr(),
        scratch.stack_rects.as_ptr(),
        scratch.widget_rects.as_ptr(),
    );
    scratch.reset(0, 0.0, 0);
    scratch.reset(3, 20.0, 1);
    assert_eq!(scratch.app_centers, [20.0; 3]);
    assert_eq!(scratch.stack_rects, [DipRect::default()]);
    assert_eq!(scratch.widget_rects, [] as [(usize, DipRect); 0]);
    assert_eq!(
        buffers,
        (
            scratch.app_centers.as_ptr(),
            scratch.stack_rects.as_ptr(),
            scratch.widget_rects.as_ptr()
        )
    );
}

#[test]
fn mosaic_rebinds_only_for_source_availability_or_generation_changes() {
    let bound = ("icon", true, 5);
    assert!(!flyouts::mosaic_binding_changed(bound, bound));
    for changed in [("other", true, 5), ("icon", false, 5), ("icon", true, 6)] {
        assert!(flyouts::mosaic_binding_changed(bound, changed));
    }
    assert!(std::ptr::eq(group_mosaic_cells(4), group_mosaic_cells(8)));
}

#[test]
fn packed_coordinates_preserve_signed_halves() {
    assert_eq!(loword_i16(0x7fff_8000), -32768.0);
    assert_eq!(hiword_i16(0x7fff_8000), 32767.0);
    assert_eq!(hiword_i16(-1), -1.0);
}

#[test]
fn dock_horizontal_ratio_applies_in_window_rect_and_uses_live_reposition_path() {
    let monitor = MonitorInfo {
        handle: 1,
        device_name: r"\\.\DISPLAY1".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: true,
    };
    let base = DockSettings::default();
    let centered = compute_window_rect(&base, 4, monitor.clone());

    let mut moved = base.clone();
    moved.set_display_dock_horizontal_ratio(monitor.settings_id(), 0.20);
    let shifted = compute_window_rect(&moved, 4, monitor.clone());
    assert!(shifted.0 < centered.0);
    assert!(shifted.0 >= monitor.left && shifted.0 + shifted.2 <= monitor.right);
    assert!(
        is_sizing_only_change(&base, &moved),
        "horizontal dock drag must take the fast live reposition path"
    );

    let mut right_aligned = base.clone();
    right_aligned.set_display_dock_horizontal_ratio(monitor.settings_id(), 1.0);
    let rightmost = compute_window_rect(&right_aligned, 4, monitor.clone());
    assert!(rightmost.0 > centered.0);
    assert!(rightmost.0 >= monitor.left && rightmost.0 + rightmost.2 <= monitor.right);
}

#[test]
fn shell_glyph_surface_and_origin_stay_device_pixel_aligned_across_dpis() {
    let dpis = [1.0_f32, 1.25, 1.5, 2.0];
    for i in 0..layout::PROFILE_CELL_DIPS.len() {
        let cell = layout::PROFILE_CELL_DIPS[i];
        let shelf = layout::PROFILE_SHELF_DIPS[i];
        let mut prev_plain = 0_u32;
        let mut prev_bubble = 0_u32;
        for &dpi in &dpis {
            let plain_px = shell_glyph_surface_px(cell, shelf, dpi, false);
            let bubble_px = shell_glyph_surface_px(cell, shelf, dpi, true);
            assert!(plain_px > prev_plain, "plain surface must scale with DPI");
            assert!(
                bubble_px > prev_bubble,
                "bubble surface must scale with DPI"
            );
            assert!(
                bubble_px < plain_px,
                "bubble surface must bake in the container scale"
            );
            prev_plain = plain_px;
            prev_bubble = bubble_px;

            let box_sz_px = (cell * dpi).ceil();
            for surf_px in [plain_px, bubble_px] {
                let origin =
                    flyouts::shell_glyph_origin_px(12.0, box_sz_px, surf_px as f32, 0.0, 1.0);
                assert_eq!(
                    origin.fract(),
                    0.0,
                    "resting shell glyph must land on a whole device pixel (cell={cell}, dpi={dpi}, surf={surf_px})"
                );
            }
        }
    }

    // Half-pixel parity mismatch at rest snaps cleanly; active motion stays sub-pixel smooth.
    assert_eq!(
        flyouts::shell_glyph_origin_px(10.0, 48.0, 33.0, 0.0, 1.0),
        18.0
    );
    assert_eq!(
        flyouts::shell_glyph_origin_px(10.0, 55.0, 38.0, 0.0, 1.0),
        19.0
    );
    let animated = flyouts::shell_glyph_origin_px(10.0, 48.0, 33.0 * 1.05, -0.9, 1.05);
    assert!((animated.fract()).abs() > 0.0);
}

#[test]
fn genie_action_dropped_round_trip_and_reentrant_guard_handling() {
    let hwnd = 0x51A7_usize;
    assert!(!take_genie_action_dropped(hwnd));
    mark_genie_action_dropped(hwnd);
    // Duplicate marks for the same HWND must coalesce into a single pending flag.
    mark_genie_action_dropped(hwnd);
    assert!(take_genie_action_dropped(hwnd));
    assert!(!take_genie_action_dropped(hwnd));

    // While `DockWndProcGuard` is held for `hwnd`, a reentrant `try_enter` returns `None`,
    // and dropping the guard consumes the dropped-action flag.
    let guard = DockWndProcGuard::try_enter(hwnd).expect("initial guard entry");
    assert!(DockWndProcGuard::try_enter(hwnd).is_none());
    mark_genie_action_dropped(hwnd);
    drop(guard);
    assert!(
        !take_genie_action_dropped(hwnd),
        "DockWndProcGuard::drop must consume the dropped genie action flag"
    );

    let wndproc_src = include_str!("messages/wndproc.rs");
    assert!(
        wndproc_src.contains("if msg == WM_APP_GENIE_WINDOW_ACTION")
            && wndproc_src.contains("mark_genie_action_dropped(hwnd as usize)"),
        "reentrant dock_wnd_proc must dismiss popups and record dropped WM_APP_GENIE_WINDOW_ACTION"
    );
}

#[test]
fn group_slot_identity_is_deterministic_across_rebuilds() {
    let alpha = r"C:\Apps\Alpha.exe";
    let lnk = r"C:\Apps\Alpha.lnk";
    let calc = r"shell:AppsFolder\Example.Calculator_0a1b2c3d4e5f6!App";
    let pins = vec![
        PinnedApp {
            name: "Alpha".into(),
            launch_path: alpha.into(),
            target_exe: None,
            aumid: None,
            icon_source: alpha.into(),
        },
        PinnedApp {
            name: "Beta".into(),
            launch_path: r"C:\Apps\Beta.exe".into(),
            target_exe: None,
            aumid: None,
            icon_source: r"C:\Apps\Beta.exe".into(),
        },
    ];
    let win = |hwnd: usize, exe: &str| RunningWindow {
        hwnd,
        pid: 4000 + hwnd as u32,
        title: format!("Window {hwnd}").into(),
        exe_path: exe.into(),
        aumid: "".into(),
        is_foreground: false,
    };
    let running = vec![
        win(101, alpha),
        win(102, r"C:\Apps\Zeta.exe"),
        win(103, r"C:\Apps\Epsilon.exe"),
    ];
    let settings = DockSettings {
        app_groups: vec![opentaskbar_core::settings::DockAppGroup {
            id: "g1".into(),
            name: "Grp".into(),
            executable_paths: vec![lnk.into(), r"C:\Apps\Epsilon.exe".into(), calc.into()],
        }],
        ..DockSettings::default()
    };

    let first = build_slots_for(&pins, &running, &[], &settings);
    let second = build_slots_for(&pins, &running, &first, &settings);
    let third = build_slots_for(&pins, &running, &second, &settings);
    for (idx, (a, b)) in second.iter().zip(first.iter()).enumerate() {
        assert!(
            !slot_identity_changed(a, b),
            "slot {idx} churned between identical rebuilds: \
             key=({:?},{:?}) win=({},{}) open=({:?},{:?}) badge=({},{}) \
             icon=({:?},{:?}) aumid=({:?},{:?}) rep=({:?},{:?}) sec=({:?},{:?})",
            a.key,
            b.key,
            a.windows.len(),
            b.windows.len(),
            a.open_started,
            b.open_started,
            a.badge,
            b.badge,
            a.icon_source,
            b.icon_source,
            a.aumid,
            b.aumid,
            a.rep_hwnd,
            b.rep_hwnd,
            a.secondary_icon_source,
            b.secondary_icon_source
        );
    }
    assert!(
        !third
            .iter()
            .zip(second.iter())
            .any(|(a, b)| slot_identity_changed(a, b)),
        "third rebuild must be identical to the second"
    );

    // Z-order reversal must not restyle any slot (window picks are lowest-HWND).
    let mut reversed = running.clone();
    reversed.reverse();
    let fourth = build_slots_for(&pins, &reversed, &third, &settings);
    let group_of =
        |slots: &[DockSlot]| -> usize { slots.iter().filter(|s| s.group_index.is_some()).count() };
    assert_eq!(group_of(&third), 1);
    assert_eq!(group_of(&fourth), 1);
    let g3 = third.iter().find(|s| s.group_index.is_some()).unwrap();
    let g4 = fourth.iter().find(|s| s.group_index.is_some()).unwrap();
    assert_eq!(g3.group_members.len(), g4.group_members.len());
    for (x, y) in g3.group_members.iter().zip(g4.group_members.iter()) {
        assert_eq!(x.icon_source, y.icon_source);
        assert_eq!(x.rep_hwnd, y.rep_hwnd);
        assert_eq!(x.icon_candidates, y.icon_candidates);
    }
    assert!(
        !fourth
            .iter()
            .zip(third.iter())
            .any(|(a, b)| slot_identity_changed(a, b)),
        "z-order reversal must not report a structural change"
    );
}

/// Writes a real `.lnk` shortcut through the shell link COM object.
fn write_test_shortcut(path: &std::path::Path, target: &std::path::Path) {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};
    let _com = opentaskbar_platform::com::ComApartment::sta();
    // SAFETY: COM STA initialized above; all interfaces are released on scope exit.
    unsafe {
        let link = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .expect("shell link object");
        link.SetPath(&HSTRING::from(target.as_os_str()))
            .expect("shortcut target");
        let persist = link.cast::<IPersistFile>().expect("IPersistFile");
        persist
            .Save(&HSTRING::from(path.as_os_str()), true)
            .expect("shortcut save");
    }
}

#[test]
fn group_member_matching_is_equivalent_across_cold_and_warm_resolutions() {
    let root = std::env::temp_dir().join(format!("otb-match-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let app_exe = root.join("OtbApp.exe");
    std::fs::write(&app_exe, b"").unwrap();
    let app_lnk = root.join("OtbApp.lnk");
    write_test_shortcut(&app_lnk, &app_exe);
    // The shell link may store its target in 8.3 form; build every exe fixture
    // from the shortcut's resolved target so the forms agree.
    let exe = opentaskbar_platform::pins::pin_from_path(&app_lnk.to_string_lossy())
        .and_then(|pin| pin.target_exe)
        .filter(|target| !target.trim().is_empty())
        .unwrap_or_else(|| app_exe.to_string_lossy().into_owned());
    let lnk = app_lnk.to_string_lossy().into_owned();
    let other_exe = root.join("OtbOther.exe");
    std::fs::write(&other_exe, b"").unwrap();
    let other = other_exe.to_string_lossy().into_owned();

    // Synthetic packaged install: a real WindowsApps tree with a manifest.
    let package_root = root
        .join("WindowsApps")
        .join("OtbMatch.Test_1.0.0.0_x64__abcdefghjk1me");
    std::fs::create_dir_all(package_root.join("App")).unwrap();
    let packaged_exe = package_root.join("App").join("OtbMatch.exe");
    std::fs::write(&packaged_exe, b"").unwrap();
    std::fs::write(
        package_root.join("AppxManifest.xml"),
        r#"<?xml version="1.0" encoding="utf-8"?><Package><Applications><Application Id="App" Executable="App\OtbMatch.exe"/></Applications></Package>"#,
    )
    .unwrap();
    let packaged_exe_path = packaged_exe.to_string_lossy().into_owned();
    let packaged_spec = r"shell:AppsFolder\OtbMatch.Test_abcdefghjk1me!App".to_owned();
    let calc_spec = r"shell:AppsFolder\Example.Calculator_0a1b2c3d4e5f6!App".to_owned();

    let pin = |launch: &str| PinnedApp {
        name: "Pin".into(),
        launch_path: launch.to_owned(),
        target_exe: None,
        aumid: None,
        icon_source: launch.to_owned(),
    };
    let pins = vec![pin(&exe), pin(&calc_spec)];
    let win = |hwnd: usize, exe_path: &str, aumid: &str| RunningWindow {
        hwnd,
        pid: 5000 + hwnd as u32,
        title: "T".into(),
        exe_path: exe_path.into(),
        aumid: aumid.into(),
        is_foreground: false,
    };
    let running = vec![
        win(201, &exe, ""),
        win(202, &other, ""),
        win(203, &packaged_exe_path, ""),
    ];
    let settings = DockSettings {
        app_groups: vec![opentaskbar_core::settings::DockAppGroup {
            id: "eq".into(),
            name: "Eq".into(),
            executable_paths: vec![
                lnk.clone(),
                packaged_spec.clone(),
                r"C:\Apps\OtbUnrelated.exe".to_owned(),
            ],
        }],
        ..DockSettings::default()
    };

    // Cold pass: memo freshly invalidated, so the matrix exercises real
    // filesystem/COM-backed matching. Warm pass: identical inputs must give
    // identical verdicts with the identity memo already populated.
    let mut cold_results = Vec::new();
    let mut warm_results = Vec::new();
    for pass in 0..2 {
        if pass == 0 {
            pins::invalidate_identity_memos();
        }
        let slots = build_slots_for(&pins, &running, &[], &settings);
        let exe_slot = slots.iter().find(|s| s.launch_path == exe).unwrap();
        let calc_slot = slots.iter().find(|s| s.launch_path == calc_spec).unwrap();
        let other_slot = slots.iter().find(|s| s.launch_path == other).unwrap();
        let results = vec![
            group_member_matches_slot(&lnk, exe_slot, &pins, &running),
            group_member_matches_slot(&exe, exe_slot, &pins, &running),
            group_member_matches_slot(&calc_spec, calc_slot, &pins, &running),
            group_member_matches_slot(&other, other_slot, &pins, &running),
            group_member_matches_slot(&lnk, other_slot, &pins, &running),
            group_member_matches_slot(r"C:\Apps\OtbUnrelated.exe", other_slot, &pins, &running),
            group_member_matches_window(&packaged_spec, &running[2]),
            group_member_matches_window(&exe, &running[2]),
            pin_specs_match(&lnk, &exe),
            pin_specs_match(&exe, &lnk),
            pin_specs_match(&packaged_spec, &packaged_exe_path),
            pin_specs_match(&calc_spec, &calc_spec),
        ];
        if pass == 0 {
            cold_results = results;
        } else {
            warm_results = results;
        }
    }
    assert_eq!(cold_results.len(), warm_results.len());
    for (idx, (cold, warm)) in cold_results.iter().zip(warm_results.iter()).enumerate() {
        assert_eq!(
            cold, warm,
            "warm (memoized) matching diverged from cold matching at case {idx}"
        );
    }
    assert!(cold_results[0], ".lnk member must match its exe slot");
    assert!(cold_results[1], "exe member matches its own slot");
    assert!(cold_results[2], "AppsFolder member matches its pin slot");
    assert!(cold_results[3], "exe member matches its running slot");
    assert!(
        !cold_results[4],
        ".lnk member must not match an unrelated slot"
    );
    assert!(!cold_results[5], "unrelated member must not match any slot");
    assert!(
        cold_results[6],
        "AppsFolder member must match its WindowsApps window"
    );
    assert!(
        !cold_results[7],
        "classic exe member must not match a packaged window"
    );
    assert!(
        cold_results[8] && cold_results[9],
        ".lnk and exe forms must be equal"
    );
    assert!(
        cold_results[10],
        "AppsFolder spec must match its WindowsApps exe path"
    );
    assert!(cold_results[11], "identical AppsFolder specs must match");
    let _ = std::fs::remove_dir_all(&root);
}

/// Only layout and structure generations may evict the cached hit-test
/// frame; compositor property and surface paint changes are keyed elsewhere
/// (`VisualNode` state, `last_key`, `theme_painted_generation`).
#[test]
fn hit_test_key_tracks_layout_and_structure_only() {
    use crate::dock::state::{HitTestKey, Invalidation};

    fn key(invalidation: &Invalidation) -> HitTestKey {
        HitTestKey {
            layout: invalidation.layout(),
            structure: invalidation.structure(),
            slots: 3,
            stacks: 1,
            widgets: 2,
            scroll_offset: 0,
            scroll_target: 0,
        }
    }

    let invalidation = Invalidation::default();
    let resting = key(&invalidation);

    invalidation.invalidate_layout();
    let after_layout = key(&invalidation);
    assert_ne!(after_layout, resting, "layout changes must evict");
    assert_eq!(
        after_layout.structure, resting.structure,
        "layout does not invent a topology change"
    );

    invalidation.invalidate_structure();
    let after_structure = key(&invalidation);
    assert_ne!(after_structure, after_layout, "topology changes must evict");
    assert!(
        after_structure.layout > after_layout.layout,
        "a topology change is also a geometry change"
    );
}

#[test]
fn hidden_dock_polls_slower_and_reveal_reschedules_immediately() {
    assert_eq!(poll_interval(false), POLL_INTERVAL);
    assert_eq!(poll_interval(true), POLL_INTERVAL_HIDDEN);
    // The hidden cadence must actually save wakes, not just rename the interval.
    assert!(POLL_INTERVAL_HIDDEN >= POLL_INTERVAL * 2);

    // While hidden the poll sits far in the future; revealing pulls it to now
    // so the dock never shows stale shell or tray state.
    let now = Instant::now();
    let mut wakes = wake_scheduler::WakeScheduler::default();
    wakes.set_at(wake_scheduler::WakeSource::Poll, now + poll_interval(true));
    assert!(
        wakes
            .arm_plan(now, wake_scheduler::WakeBatch::all())
            .is_some_and(|plan| plan.delay_ms >= 1_000)
    );
    wakes.set_at(wake_scheduler::WakeSource::Poll, now);
    assert_eq!(
        wakes
            .arm_plan(now, wake_scheduler::WakeBatch::all())
            .map(|plan| plan.delay_ms),
        Some(1)
    );
}

/// A running theme transition paints every frame and never rebuilds; the
/// rebuild happens exactly once on the first presented frame after progress
/// reaches 1.0, guarded by the painted generation.
#[test]
fn theme_transition_paints_every_frame_and_rebuilds_once() {
    use crate::dock::visual::{ThemeFrameAction, theme_frame_action};

    let generation = 7;
    for painted in [None, Some(generation - 1)] {
        for _ in 0..30 {
            assert_eq!(
                theme_frame_action(true, true, painted, generation),
                ThemeFrameAction::Repaint,
                "an animated frame must paint existing surfaces, never rebuild"
            );
        }
    }
    assert_eq!(
        theme_frame_action(false, true, None, generation),
        ThemeFrameAction::Rebuild,
        "the settled snapshot needs one full rebuild"
    );
    assert_eq!(
        theme_frame_action(false, true, Some(generation), generation),
        ThemeFrameAction::None,
        "the painted generation suppresses a second rebuild"
    );
    assert_eq!(
        theme_frame_action(false, true, Some(generation), generation + 1),
        ThemeFrameAction::Rebuild,
        "a later theme change rebuilds once more"
    );
    for active in [true, false] {
        assert_eq!(
            theme_frame_action(active, false, None, generation),
            ThemeFrameAction::None,
            "a hidden dock defers paint and rebuild alike"
        );
    }
}

/// A transition frame only repaints: it must not detach edit chrome, reset
/// bindings or reconcile the visual tree, and it leaves artwork that cannot
/// change during the fade untouched. The settled frame does all of it.
#[test]
fn theme_transition_frames_do_not_touch_topology() {
    use crate::dock::visual::ThemeSyncMode;

    let frame = ThemeSyncMode::for_frame(true);
    assert_eq!(frame, ThemeSyncMode::TransitionFrame);
    assert!(
        !frame.rebuilds_tree(),
        "a fade must paint existing surfaces instead of reconciling the tree"
    );
    assert!(
        !frame.detaches_edit_chrome(),
        "edit chrome holds its own nodes and must survive a fade frame"
    );
    assert!(
        !frame.resets_bindings(),
        "cached slot/stack bindings stay valid across a fade"
    );
    assert!(
        !frame.repaints_static_artwork(),
        "artwork keyed off settled settings cannot change during a fade"
    );

    let settled = ThemeSyncMode::for_frame(false);
    assert_eq!(settled, ThemeSyncMode::FullRebuild);
    assert!(settled.rebuilds_tree());
    assert!(settled.detaches_edit_chrome());
    assert!(settled.resets_bindings());
    assert!(settled.repaints_static_artwork());
}

#[test]
fn icon_request_settled_matches_the_request_loop_skip_conditions() {
    // Reference: the skip conditions inside the request processing loop,
    // written out independently of the helper.
    fn loop_skips(
        loaded_px: Option<u32>,
        upgrade_prefix_len: usize,
        hwnd_keyed: bool,
        size_px: u32,
    ) -> bool {
        match loaded_px {
            Some(px) if px == size_px => {
                if hwnd_keyed {
                    // Window-keyed icons never take the upgrade path.
                    true
                } else {
                    // Other keys retry while an upgrade prefix remains.
                    upgrade_prefix_len == 0
                }
            }
            _ => false,
        }
    }

    for size_px in [16, 32] {
        for loaded_px in [None, Some(16), Some(32)] {
            for upgrade_prefix_len in [0, 1, 5] {
                for hwnd_keyed in [false, true] {
                    assert_eq!(
                        DockState::icon_request_settled(
                            loaded_px,
                            upgrade_prefix_len,
                            hwnd_keyed,
                            size_px
                        ),
                        loop_skips(loaded_px, upgrade_prefix_len, hwnd_keyed, size_px),
                        "loaded_px={loaded_px:?} upgrade={upgrade_prefix_len} hwnd={hwnd_keyed} size={size_px}"
                    );
                }
            }
        }
    }
}

/// Bursts of settings broadcasts coalesce into one idle reload: only the
/// first claim posts the message and only one take consumes the flag.
#[test]
fn deferred_reload_requests_coalesce_into_one_message() {
    let mut pending = false;
    assert!(layout::claim_deferred_reload(&mut pending));
    assert!(!layout::claim_deferred_reload(&mut pending));
    assert!(!layout::claim_deferred_reload(&mut pending));
    assert!(layout::take_deferred_reload(&mut pending));
    assert!(!layout::take_deferred_reload(&mut pending));
    assert!(layout::claim_deferred_reload(&mut pending));
}

#[test]
fn clear_glass_material_applies_to_the_dock_only_and_respects_accessibility() {
    use super::state::SystemAppearance;
    use opentaskbar_core::settings::{DockGlassMaterial, SurfaceBackground};

    let normal = SystemAppearance {
        is_dark: true,
        system_colors: None,
        transparency: true,
    };
    let original = DockSettings {
        dock_glass_material: DockGlassMaterial::Original,
        ..Default::default()
    };
    let config = |settings: &DockSettings, background, appearance| {
        super::visual::glass_config(settings, background, appearance)
    };
    let base = config(&original, SurfaceBackground::Glass, normal);
    assert!(base.enabled && base.optics.is_none());
    for material in [
        DockGlassMaterial::ThinClear,
        DockGlassMaterial::LensEdge,
        DockGlassMaterial::LightFrost,
    ] {
        let mut settings = original.clone();
        settings.dock_glass_material = material;
        assert!(
            config(&settings, SurfaceBackground::Glass, normal)
                .optics
                .is_some()
        );
        // Without the live backdrop the look stays clear but samples nothing.
        let opaque_system = SystemAppearance {
            transparency: false,
            ..normal
        };
        let still = config(&settings, SurfaceBackground::Glass, opaque_system);
        assert!(still.enabled);
        assert!(!still.optics.expect("clear look").refracts());
        assert_eq!((still.tint_alpha, still.blur_sigma), (0.0, 0.0));
        assert_ne!(opaque_system, normal, "the switch must trigger a rebuild");
        // High contrast and other backgrounds keep the original.
        for transparency in [true, false] {
            let contrast = SystemAppearance {
                system_colors: Some(((255, 255, 255), (0, 0, 0))),
                transparency,
                ..normal
            };
            assert_eq!(config(&settings, SurfaceBackground::Glass, contrast), base);
        }
        // Full opacity has nothing to fill; only zero hides the glass.
        settings.dock_opacity = 1.0;
        assert!(
            config(&settings, SurfaceBackground::Glass, normal)
                .optics
                .is_some()
        );
        settings.dock_opacity = 0.0;
        assert!(!config(&settings, SurfaceBackground::Glass, normal).enabled);
        for background in [SurfaceBackground::Solid, SurfaceBackground::TrueBlack] {
            assert!(!config(&settings, background, normal).enabled);
        }
        // Menus, flyouts and the island build their glass from the shared settings.
        assert!(
            crate::design::spatial_glass::SpatialGlassConfig::from_settings(
                &settings,
                SurfaceBackground::Glass,
                0.3,
                true,
                false,
            )
            .optics
            .is_none()
        );
    }
}

/// A clear dock must never paint a pill body, whatever the theme, the opacity
/// slider, the transparency switch or a failed glass host.
#[test]
fn a_clear_dock_paints_no_body_on_any_path() {
    use super::state::SystemAppearance;
    use opentaskbar_core::settings::{DockGlassMaterial, SurfaceBackground};

    let materials =
        crate::design::theme::ThemeManager::materials(crate::design::theme::SurfaceKind::Dock);
    for is_dark in [true, false] {
        for transparency in [true, false] {
            for dock_opacity in [0.1, 0.9, 1.0] {
                let settings = DockSettings {
                    dock_opacity,
                    dock_glass_material: DockGlassMaterial::ThinClear,
                    ..Default::default()
                };
                let paint = |system_colors, host| {
                    let appearance = SystemAppearance {
                        is_dark,
                        system_colors,
                        transparency,
                    };
                    let glass = super::visual::glass_config(
                        &settings,
                        SurfaceBackground::Glass,
                        appearance,
                    );
                    super::visual::DockRenderSnapshot::resolve(
                        &settings,
                        is_dark,
                        48.0,
                        &materials,
                        SurfaceBackground::Glass,
                    )
                    .paint(&settings, host, glass.optics.is_some())
                };
                let hosted = paint(None, true);
                assert_eq!((hosted.bg_alpha, hosted.bd_alpha), (0.0, 0.0));
                let bare = paint(None, false);
                assert_eq!(bare.bg_alpha, 0.0, "a missing host must not fill the pill");
                assert_eq!((bare.user_bd, bare.bd_alpha), ((255, 255, 255), 0.5));
                // High contrast keeps its readable body when the host is missing.
                let contrast = paint(Some(((255, 255, 255), (0, 0, 0))), false);
                assert!(contrast.bg_alpha > 0.0);
            }
        }
    }
}

#[test]
fn single_glass_control_edits_reach_dock_config_and_skip_sizing_and_animation_fast_paths() {
    use super::state::SystemAppearance;
    use opentaskbar_core::settings::{DockGlassMaterial, GlassRimStyle, SurfaceBackground};

    let normal = SystemAppearance {
        is_dark: true,
        system_colors: None,
        transparency: true,
    };
    let no_backdrop = SystemAppearance {
        transparency: false,
        ..normal
    };

    for material in [
        DockGlassMaterial::Original,
        DockGlassMaterial::ThinClear,
        DockGlassMaterial::LensEdge,
        DockGlassMaterial::LightFrost,
    ] {
        let base_settings = DockSettings {
            dock_background: SurfaceBackground::Glass,
            dock_glass_material: material,
            ..Default::default()
        };
        let base_cfg =
            super::visual::glass_config(&base_settings, SurfaceBackground::Glass, normal);

        // Each single-field glass edit must bypass the sizing/animation fast paths and
        // produce a distinct dock glass configuration.
        let mut edits: Vec<(&str, DockSettings)> = vec![
            (
                "blur",
                DockSettings {
                    glass_blur_sigma: 24.0,
                    ..base_settings.clone()
                },
            ),
            (
                "saturation",
                DockSettings {
                    glass_saturation: 1.80,
                    ..base_settings.clone()
                },
            ),
            (
                "edge_glow",
                DockSettings {
                    glass_edge_glow: 0.40,
                    ..base_settings.clone()
                },
            ),
            (
                "readability",
                DockSettings {
                    glass_readability: 0.90,
                    ..base_settings.clone()
                },
            ),
            (
                "grain",
                DockSettings {
                    glass_noise: 0.45,
                    ..base_settings.clone()
                },
            ),
            (
                "smart_glass",
                DockSettings {
                    smart_glass: true,
                    ..base_settings.clone()
                },
            ),
            (
                "opacity_low",
                DockSettings {
                    dock_opacity: 0.45,
                    ..base_settings.clone()
                },
            ),
            (
                "opacity_high",
                DockSettings {
                    dock_opacity: 1.0,
                    ..base_settings.clone()
                },
            ),
            (
                "rim_style",
                DockSettings {
                    glass_rim_style: GlassRimStyle::None,
                    ..base_settings.clone()
                },
            ),
        ];
        if material == DockGlassMaterial::Original {
            edits.push((
                "pointer_light",
                DockSettings {
                    glass_pointer_light: false,
                    ..base_settings.clone()
                },
            ));
        }

        for (label, next) in edits {
            assert!(
                !is_sizing_only_change(&base_settings, &next),
                "{material:?} {label} must not take sizing fast path"
            );
            assert!(
                !is_animation_only_change(&base_settings, &next),
                "{material:?} {label} must not take animation fast path"
            );
            let next_cfg = super::visual::glass_config(&next, SurfaceBackground::Glass, normal);
            assert_ne!(
                base_cfg, next_cfg,
                "{material:?} single control edit `{label}` must change dock glass_config"
            );
        }

        // With transparency off / energy saver on, clear looks never sample the backdrop
        // even when blur, saturation, readability or smart glass are non-default.
        if material != DockGlassMaterial::Original {
            let customized = DockSettings {
                glass_blur_sigma: 30.0,
                glass_saturation: 1.90,
                glass_readability: 1.0,
                smart_glass: true,
                dock_opacity: 0.95,
                ..base_settings
            };
            let still =
                super::visual::glass_config(&customized, SurfaceBackground::Glass, no_backdrop);
            assert!(still.enabled);
            assert_eq!(still.blur_sigma, 0.0);
            assert_eq!(still.saturation, 1.0);
            assert_eq!(still.readability, 0.0);
            assert!(!still.adaptive);
            assert!(still.tint_alpha > 0.0);
        }
    }
}

#[test]
fn clock_hand_motion_glides_consecutively_and_settles_within_step_budget() {
    let mut motion = ClockHandMotion::default();
    assert!(!motion.active());
    assert_eq!(motion.lag_degrees(), 0.0);

    // First paint snaps without animating.
    assert!(!motion.observe(Some(10), true));
    assert!(!motion.active());
    assert_eq!(motion.lag_degrees(), 0.0);

    // Consecutive second starts at step 1 with lag strictly below 6 degrees.
    assert!(motion.observe(Some(11), true));
    assert!(motion.active());
    assert_eq!(motion.step(), 1);
    let mut prev_lag = motion.lag_degrees();
    assert!(prev_lag > 0.0 && prev_lag < 6.0);

    // Repeated observe with the same second does not restart or alter the step.
    assert!(!motion.observe(Some(11), true));
    assert_eq!(motion.step(), 1);

    // Strictly decreasing lag down to exact 0.0 in bounded steps.
    let mut advances = 0u8;
    while motion.advance() {
        advances += 1;
        let lag = motion.lag_degrees();
        assert!(lag > 0.0 && lag < prev_lag);
        prev_lag = lag;
        assert!(advances < ClockHandMotion::STEPS);
    }
    // The final advance settled the motion.
    assert_eq!(advances + 1, ClockHandMotion::STEPS - 1);
    assert!(!motion.active());
    assert_eq!(motion.lag_degrees(), 0.0);
    // Advancing while finished is a no-op.
    assert!(!motion.advance());
    assert!(!motion.active());
    assert_eq!(motion.lag_degrees(), 0.0);
}

#[test]
fn clock_hand_motion_handles_wraparound_jumps_motion_off_and_reset() {
    let mut motion = ClockHandMotion::default();

    // 59 -> 0 animates forward.
    assert!(!motion.observe(Some(59), true));
    assert!(motion.observe(Some(0), true));
    assert!(motion.active());
    assert!(motion.lag_degrees() > 0.0 && motion.lag_degrees() < 6.0);

    // Motion turned off while running finishes immediately on the same second.
    assert!(!motion.observe(Some(0), false));
    assert!(!motion.active());
    assert_eq!(motion.lag_degrees(), 0.0);

    // Consecutive second with animate == false snaps.
    assert!(!motion.observe(Some(1), false));
    assert!(!motion.active());

    // Skipped second snaps.
    assert!(!motion.observe(Some(3), true));
    assert!(!motion.active());

    // Backwards clock snaps.
    assert!(!motion.observe(Some(2), true));
    assert!(!motion.active());

    // None resets everything so the next observation is treated as a first paint.
    assert!(motion.observe(Some(3), true));
    assert!(motion.active());
    assert!(!motion.observe(None, true));
    assert_eq!(motion, ClockHandMotion::default());
    assert!(!motion.observe(Some(4), true));
    assert!(!motion.active());
}

#[test]
fn recycle_bin_drop_warns_before_destroying_unrecyclable_files() {
    const FOF_NOERRORUI: u16 = 0x0400;
    assert_ne!(RECYCLE_DROP_FLAGS & FOF_ALLOWUNDO, 0);
    assert_ne!(RECYCLE_DROP_FLAGS & FOF_WANTNUKEWARNING, 0);
    assert_eq!(RECYCLE_DROP_FLAGS & FOF_NOERRORUI, 0);
}
