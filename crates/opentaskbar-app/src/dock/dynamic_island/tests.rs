use super::*;
// Tests exercise the same `policy::*` functions production calls, not copies.
use opentaskbar_core::settings::{DynamicIslandVisibilityMode, WidgetDensityMode};

#[test]
fn collapsed_details_stay_parked_during_every_morph_frame() {
    // A zero-scale parked node must never receive a live transform, not
    // even on the final frame where sx/sy/alpha are all 1.0.
    for (sx, sy, alpha) in [(1.10, 1.24, 0.72), (1.0, 1.0, 1.0), (0.88, 0.38, 0.55)] {
        assert_eq!(
            details_morph(false, sx, sy, alpha, 3.0, 4.0, 10.0, 20.0),
            DetailsMorph::Park
        );
    }
}

#[test]
fn expanded_details_follow_the_morph_with_resting_offset() {
    assert_eq!(
        details_morph(true, 0.9, 0.5, 0.7, 3.0, 4.0, 10.0, 8.0),
        DetailsMorph::Transform {
            sx: 0.9,
            sy: 0.5,
            tx: 12.0,
            ty: 8.0,
            alpha: 0.7,
        }
    );
}

#[test]
fn island_detail_layout_contains_all_rects_across_narrow_and_wide_widths() {
    for width in [180.0_f32, 220.0, 240.0, 300.0, 360.0, 430.0, 540.0, 960.0] {
        for rows in 0..=4 {
            for buttons in 0..=4 {
                let l = island_detail_layout(width, 50.0, 246.0, rows, buttons);
                let (pl, pt, pr, pb) = l.panel;
                assert!(pl < pr && pt < pb, "width={width}");
                for (bl, bt, br, bb) in &l.buttons {
                    assert!(
                        *bl >= pl && *br <= pr + 0.01 && *bt >= pt && *bb <= pb + 0.01,
                        "button out of panel at width={width} buttons={buttons}: ({bl},{bt},{br},{bb}) vs ({pl},{pt},{pr},{pb})"
                    );
                }
                for (rl, rt, rr, rb) in &l.rows {
                    assert!(
                        *rl >= pl && *rr <= pr + 0.01 && *rt >= pt && *rb <= pb + 0.01,
                        "row out of panel at width={width} rows={rows}"
                    );
                }
            }
        }
    }
}

#[test]
fn island_key_cycle_index_wraps_forward_and_backward() {
    assert_eq!(island_key_cycle_index(None, 0, false), None);
    assert_eq!(island_key_cycle_index(None, 3, false), Some(0));
    assert_eq!(island_key_cycle_index(None, 3, true), Some(2));
    assert_eq!(island_key_cycle_index(Some(2), 3, false), Some(0));
    assert_eq!(island_key_cycle_index(Some(0), 3, true), Some(2));
    assert_eq!(island_key_cycle_index(Some(3), 3, false), Some(0));
    assert_eq!(island_key_cycle_index(Some(3), 3, true), Some(2));
    assert_eq!(island_key_cycle_index(Some(usize::MAX), 3, false), Some(0));
    assert_eq!(island_key_cycle_index(Some(usize::MAX), 0, true), None);
}

#[test]
fn clock_day_navigation_respects_month_boundaries_and_direction() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_UP,
    };
    assert_eq!(clock_day_key(1, 29, VK_LEFT, false), Some(1));
    assert_eq!(clock_day_key(29, 29, VK_RIGHT, false), Some(29));
    assert_eq!(clock_day_key(10, 29, VK_LEFT, true), Some(11));
    assert_eq!(clock_day_key(10, 29, VK_RIGHT, true), Some(9));
    assert_eq!(clock_day_key(10, 29, VK_UP, false), Some(3));
    assert_eq!(clock_day_key(25, 29, VK_DOWN, false), Some(29));
    assert_eq!(clock_day_key(12, 29, VK_HOME, false), Some(1));
    assert_eq!(clock_day_key(12, 29, VK_END, false), Some(29));
    assert_eq!(clock_day_key(0, 29, VK_RIGHT, false), None);
    assert_eq!(clock_day_key(30, 29, VK_RIGHT, false), None);
    assert_eq!(clock_day_key(1, 29, 0, false), None);
}

#[test]
fn clock_day_accessible_rects_match_pointer_hit_testing() {
    let rect = (13.0, 27.0, 248.0, 173.0);
    for year in [2024, 2025, 2026] {
        for month in 1..=12 {
            for first in 0..7 {
                let grid = widgets::telemetry::CalendarGridInfo::new(year, month, first);
                for rtl in [false, true] {
                    assert!(clock_calendar_day_rect(rect, grid, 0, rtl).is_none());
                    assert!(
                        clock_calendar_day_rect(rect, grid, grid.days_in_month + 1, rtl).is_none()
                    );
                    for day in 1..=grid.days_in_month {
                        let (left, top, right, bottom) =
                            clock_calendar_day_rect(rect, grid, day, rtl).expect("valid day");
                        assert_eq!(
                            hit_clock_calendar_day(
                                rect,
                                grid,
                                rtl,
                                (left + right) / 2.0,
                                (top + bottom) / 2.0
                            ),
                            Some(day),
                            "{year}-{month}-{day}, first weekday {first}, RTL {rtl}"
                        );
                    }
                }
            }
        }
    }
}

fn pages() -> Vec<String> {
    ["clock", "focus", "media"].map(str::to_owned).to_vec()
}

#[test]
fn default_order_is_derived_from_the_registry_catalog() {
    let expected: Vec<&str> = registry::BUILTINS
        .iter()
        .filter(|widget| widget.catalog)
        .map(|widget| widget.id.as_ref())
        .collect();
    assert_eq!(DEFAULT_WIDGET_ORDER, expected.as_slice());
    assert_eq!(DEFAULT_WIDGET_ORDER.first(), Some(&"clock"));
    assert!(DEFAULT_WIDGET_ORDER.contains(&"focus"));
}

#[test]
fn reference_246_expand_is_vertical_and_width_is_content_driven() {
    assert_eq!(width_for_page("clock", false), 168.0);
    assert_eq!(width_for_page("clock", true), 540.0);
    assert_eq!(width_for_page("media", true), 560.0);
    assert_eq!(
        policy::island_height_dips(false),
        island_geo::COMPACT_HEIGHT_DIPS
    );
    assert_eq!(
        policy::island_height_dips(true),
        island_geo::EXPANDED_HEIGHT_DIPS
    );
    assert_eq!(island_geo::BOTTOM_RADIUS_DIPS, 20.0);
    assert_eq!(island_geo::BUTTON_RADIUS_DIPS, 5.0);
}

#[test]
fn clamp_window_width_respects_monitor_and_bounds() {
    assert_eq!(
        policy::clamp_window_width(500.0, 1920.0, 240.0, 960.0, 16.0),
        500.0
    );
    assert_eq!(
        policy::clamp_window_width(2000.0, 1024.0, 240.0, 960.0, 16.0),
        960.0
    );
    assert_eq!(
        policy::clamp_window_width(f32::NAN, 1920.0, 240.0, 960.0, 16.0),
        240.0
    );
}

#[test]
fn visibility_modes() {
    use DynamicIslandVisibilityMode as V;
    assert!(policy::should_show(V::Always, false, true, false));
    assert!(!policy::should_show(V::Always, true, true, true));
    assert!(policy::should_show(V::Always, true, false, false));
    assert!(policy::should_show(V::Unknown, false, false, false));
    assert!(policy::should_show(V::Unknown, true, false, false));
    assert!(!policy::should_show(V::Unknown, false, true, true));
    assert!(policy::should_show(V::DesktopOnly, true, false, true));
    assert!(!policy::should_show(V::DesktopOnly, false, false, false));
    assert!(!policy::should_show(V::DesktopOnly, true, true, true));
}

#[test]
fn order_widgets_includes_timed_order_and_deduplicates() {
    let available = ["clock", "focus", "media"].map(str::to_owned).to_vec();
    // Timed widgets are already part of `DEFAULT_WIDGET_ORDER`, which the
    // production call passes as `default_order`; no duplicate policy needed.
    let order = policy::order_widgets(
        &available,
        Some(&["media".into()]),
        Some(&["clock".into(), "hidden".into()]),
        &["focus", "clock"],
    );
    assert_eq!(order, ["media", "clock", "focus"]);
}

#[test]
fn move_widget_only_swaps_one_step() {
    let order = ["a", "b", "c"].map(str::to_owned).to_vec();
    assert_eq!(policy::move_widget(&order, "b", -1), ["b", "a", "c"]);
    assert_eq!(policy::move_widget(&order, "a", -1), order);
    assert_eq!(policy::move_widget(&order, "a", 2), order);
}

#[test]
fn pre_process_consumes_escape_and_arrows_only_when_expanded() {
    let mut island = IslandState::new(pages());
    assert_eq!(
        island.pre_process_input(IslandInput::Escape),
        InputDisposition::PassThrough
    );
    assert_eq!(
        island.pre_process_input(IslandInput::Right),
        InputDisposition::PassThrough
    );
    island.set_expanded(true);
    assert_eq!(
        island.pre_process_input(IslandInput::Right),
        InputDisposition::Consumed
    );
    assert_eq!(island.current_widget(), Some("focus"));
    assert_eq!(
        island.pre_process_input(IslandInput::Left),
        InputDisposition::Consumed
    );
    assert_eq!(island.current_widget(), Some("clock"));
    assert_eq!(
        island.pre_process_input(IslandInput::Escape),
        InputDisposition::Consumed
    );
    assert!(!island.expanded);
}

#[test]
fn session_switch_resets_transient_island_ui() {
    let mut island = IslandState::new(pages());
    island.set_expanded(true);
    island.go_page(1);
    island.reset_transient();
    assert!(!island.expanded);
    assert_eq!(island.page_index, 0);
    assert!(island.details.is_none());
}

/// No island click may dead-end: Prev/Next page, Expand toggles the in-place
/// details panel, and clicking a widget chip expands the island inline.
#[test]
fn island_click_dispatch_table() {
    assert_eq!(
        island_button_click_action(IslandButton::Prev),
        IslandClickAction::PrevPage
    );
    assert_eq!(
        island_button_click_action(IslandButton::Next),
        IslandClickAction::NextPage
    );
    assert_eq!(
        island_button_click_action(IslandButton::Expand),
        IslandClickAction::ToggleDetails,
    );
    assert!(has_real_widget_flyout("Clock")); // case-insensitive
    assert!(!has_real_widget_flyout("unknown"));
}

#[test]
fn island_chip_click_expands_switches_and_collapses_inline() {
    assert_eq!(
        island_chip_expand_action(false, 0, 0),
        IslandChipExpandAction::ExpandSlot(0)
    );
    assert_eq!(
        island_chip_expand_action(false, 0, 2),
        IslandChipExpandAction::ExpandSlot(2)
    );
    assert_eq!(
        island_chip_expand_action(true, 1, 2),
        IslandChipExpandAction::SwitchSlot(2)
    );
    assert_eq!(
        island_chip_expand_action(true, 2, 2),
        IslandChipExpandAction::Collapse
    );
}

#[test]
fn island_chip_click_routes_to_inline_expand_not_flyout() {
    let pointer = include_str!("input/pointer.rs");
    let (_, after_lbutton_up) = pointer
        .split_once("pub(crate) fn handle_lbutton_up")
        .expect("handle_lbutton_up present");
    let (lbutton_up_body, _) = after_lbutton_up
        .split_once("pub(crate) fn expand_or_toggle_chip")
        .expect("expand_or_toggle_chip present");
    assert!(
        lbutton_up_body.contains("self.expand_or_toggle_chip(idx)"),
        "clicking a widget chip in Dynamic Island must expand inline"
    );
    assert!(
        !lbutton_up_body.contains("self.open_flyout_for("),
        "clicking a widget chip in Dynamic Island must not pop a separate flyout"
    );
}

#[test]
fn island_flyout_anchor_is_below_the_island_and_centered() {
    // Top-edge monitor at x=1920..3840, DPI=1.5, island bottom at y=75.
    let (x, y) = island_flyout_anchor(1920, 1920, 75, 1.5);
    assert_eq!(x, 2880);
    // `FlyoutEdge::Top` opens downward from the anchor: a small gap below the
    // island, no longer the 246 DIP expanded-height workaround.
    assert_eq!(y, 75 + 12); // 8 DIP * 1.5
}

fn island_test_monitor() -> MonitorInfo {
    MonitorInfo {
        handle: 1,
        device_name: r"\\.\DISPLAY1".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: true,
    }
}

#[test]
fn island_window_origin_defaults_to_top_center() {
    let monitor = island_test_monitor();
    assert_eq!(
        island_window_origin(&monitor, 200, 50, None),
        (860, 0),
        "top-center on a 1920x1080 monitor"
    );
}

#[test]
fn island_window_origin_uses_saved_offset_in_dips() {
    let mut monitor = island_test_monitor();
    monitor.dpi_scale = 1.5;
    let offset = IslandPositionOffset::new(100.0, 40.0);
    assert_eq!(
        island_window_origin(&monitor, 200, 50, Some(offset)),
        (150, 60),
        "offset is scaled by monitor DPI and relative to the monitor origin"
    );
}

#[test]
fn island_window_origin_clamps_inside_monitor() {
    let monitor = island_test_monitor();
    let far = IslandPositionOffset::new(50_000.0, -50_000.0);
    let (x, y) = island_window_origin(&monitor, 200, 50, Some(far));
    assert_eq!(x, 1720, "must not leave the right edge");
    assert_eq!(y, 0, "must not leave the top edge");

    let negative = IslandPositionOffset::new(-50_000.0, 50_000.0);
    let (x, y) = island_window_origin(&monitor, 200, 50, Some(negative));
    assert_eq!(x, 0, "must not leave the left edge");
    assert_eq!(y, 1030, "must not leave the bottom edge");
}

#[test]
fn island_window_origin_handles_negative_virtual_desktop_origin() {
    let mut monitor = island_test_monitor();
    monitor.left = -1920;
    monitor.right = 0;
    monitor.dpi_scale = 2.0;
    assert_eq!(
        island_window_origin(&monitor, 200, 50, None),
        (-1060, 0),
        "top-center left of the primary monitor"
    );
    let offset = IslandPositionOffset::new(20.0, 30.0);
    assert_eq!(
        island_window_origin(&monitor, 200, 50, Some(offset)),
        (-1880, 60),
        "saved offset is relative to the negative monitor origin"
    );
    let far = IslandPositionOffset::new(100_000.0, 100_000.0);
    let (x, y) = island_window_origin(&monitor, 200, 50, Some(far));
    assert_eq!(x, -200);
    assert_eq!(y, 1030);
}

#[test]
fn island_window_origin_ignores_non_finite_offsets() {
    let monitor = island_test_monitor();
    for offset in [
        IslandPositionOffset::new(f32::NAN, 10.0),
        IslandPositionOffset::new(10.0, f32::INFINITY),
    ] {
        assert_eq!(
            island_window_origin(&monitor, 200, 50, Some(offset)),
            (860, 0)
        );
    }
}

#[test]
fn island_pointer_input_does_not_move_or_save_window_position() {
    let pointer = include_str!("input/pointer.rs");
    assert!(
        !pointer.contains("SetWindowPos(")
            && !pointer.contains("set_dynamic_island_custom_position(")
            && !pointer.contains("set_dynamic_island_horizontal_ratio("),
        "the live island must not reposition itself from pointer gestures"
    );
    assert!(
        pointer.contains("self.is_dragging = true;")
            && pointer.contains("self.update_page_positions_only();")
            && pointer.contains("self.set_current_page(target, true);"),
        "widget page swipes must remain available"
    );
}

// Test modules in one file must not hide production code in the next file.
fn island_production_sources(sources: &[&str]) -> String {
    sources
        .iter()
        .map(|source| source.split("#[cfg(test)]").next().unwrap_or(source))
        .collect()
}

#[test]
fn position_window_is_the_single_placement_source() {
    let code = island_production_sources(&[
        include_str!("accessible.rs"),
        include_str!("atmosphere.rs"),
        include_str!("geometry.rs"),
        include_str!("render.rs"),
        include_str!("input/pointer.rs"),
        include_str!("tooltip.rs"),
        include_str!("../../../../opentaskbar-ui/src/atmosphere.rs"),
    ]);
    let body = code
        .split("pub(crate) fn position_window(&mut self)")
        .nth(1)
        .expect("position_window must exist")
        .split("\n    }")
        .next()
        .unwrap_or("");
    assert!(
        body.contains("island_settings_origin("),
        "position_window must delegate placement to island_settings_origin"
    );
    assert!(
        code.contains("dynamic_island_custom_position(")
            && code.contains("dynamic_island_horizontal_ratio("),
        "settings placement must honour saved drag offsets and horizontal ratios"
    );
}

#[test]
fn island_flyouts_and_menus_open_below_the_island() {
    let code = island_production_sources(&[
        include_str!("accessible.rs"),
        include_str!("atmosphere.rs"),
        include_str!("geometry.rs"),
        include_str!("input.rs"),
        include_str!("input/actions.rs"),
        include_str!("input/helpers.rs"),
        include_str!("input/keyboard.rs"),
        include_str!("input/pointer.rs"),
        include_str!("tooltip.rs"),
        include_str!("model.rs"),
        include_str!("detail_model.rs"),
        include_str!("render.rs"),
        include_str!("strip.rs"),
        include_str!("../dynamic_island.rs"),
        include_str!("../../../../opentaskbar-ui/src/atmosphere.rs"),
        include_str!("suspension.rs"),
        include_str!("card_kit.rs"),
    ]);
    assert!(code.contains("open_widget_flyout_on_edge("));
    assert!(code.contains("crate::ui::flyout::FlyoutEdge::Top"));
    assert!(code.contains("crate::ui::menu::MenuEdge::Top"));
    assert!(code.contains("self.island_menu_anchor()"));
    assert!(!code.contains(&["adjust_audio", "_volume("].concat()));
    assert!(code.contains(
        "adjust_volume_wheel(
                    i32::from(delta),
                    widgets::volume_wheel_step(&self.settings),"
    ));
}

#[test]
fn every_widget_has_an_expanded_detail_card() {
    for widget in registry::BUILTINS.iter().filter(|w| w.catalog) {
        assert!(
            has_expandable_content(Some(widget.id.as_ref())),
            "{} must expand in the island",
            widget.id
        );
    }
    for id in [
        "battery",
        "storage",
        "keyboard",
        "quicksettings",
        "custom:demo",
    ] {
        assert!(has_expandable_content(Some(id)), "{id}");
    }
    assert!(!has_expandable_content(None));
    assert!(!has_expandable_content(Some("  ")));
}

#[test]
fn island_flyout_dispatch_matches_the_registry_for_all_builtins() {
    let catalog: Vec<_> = registry::BUILTINS.iter().filter(|w| w.catalog).collect();
    for widget in catalog {
        // Media intentionally has no flyout; the registry descriptor keeps its
        // catalog metadata, but `widget_has_flyout` gates it off globally.
        assert_eq!(
            has_real_widget_flyout(widget.id.as_ref()),
            widget.has_flyout && !widget.id.eq_ignore_ascii_case("media"),
            "{} island flyout gate must follow the registry",
            widget.id
        );
    }
    for id in [
        "stats",
        "quicksettings",
        "clock",
        "weather",
        "audio",
        "keyboard",
        "storage",
        // Legacy PascalCase spellings resolve to the same widget.
        "SystemStats",
        "QuickSettings",
        "KeyboardLayout",
        "bluetoothbattery",
        "btbattery",
        "custom:demo",
        "Custom:Other",
    ] {
        assert!(has_real_widget_flyout(id), "{id} must open its flyout");
    }
    for id in [
        "screenshot",
        "worldclock",
        "battery",
        "Battery",
        "media",
        "Media",
        "aiusage_claude",
        "AiUsageClaude",
    ] {
        assert!(
            !has_real_widget_flyout(id),
            "{id} must not expose a full flyout"
        );
    }
    assert!(!has_real_widget_flyout(""));
    assert!(!has_real_widget_flyout("custom:"));
}

#[test]
fn handled_media_chip_click_expands_the_island_detail_card() {
    // Media has no flyout, but its chip body click must still maximize the
    // island to the dedicated media detail card (transport zones and album
    // art return earlier and never reach this gate).
    assert!(island_handled_click_expands("media", false, false));
    assert!(island_handled_click_expands("Media", false, false));
    // Flyout-capable widgets keep expanding on handled clicks...
    assert!(island_handled_click_expands("stats", false, false));
    // ...unless the click launched an app instead (Claude), and inline
    // sub-controls never expand.
    assert!(!island_handled_click_expands("aiusage_claude", false, true));
    assert!(!island_handled_click_expands("media", true, false));
    assert!(!island_handled_click_expands("stats", true, false));
}

#[test]
fn island_widget_matching_canonicalizes_legacy_ids() {
    assert!(island_widget_matches("stats", "SystemStats"));
    assert!(island_widget_matches("keyboard", "KeyboardLayout"));
    assert!(island_widget_matches("aiusage_claude", "AiUsageClaude"));
    assert!(island_widget_matches("Clock", "clock"));
    assert!(!island_widget_matches("clock", "focus"));
    assert!(is_focus_mode_widget("Clock"));
    assert!(is_focus_mode_widget("focus"));
    assert!(!is_focus_mode_widget("weather"));
}

#[test]
fn focus_mode_keeps_only_opted_in_focus_widgets_on_the_island() {
    let mut settings = DockSettings {
        dynamic_island_enable: true,
        focus_mode: true,
        ..DockSettings::default()
    };
    settings.set_dynamic_island_show_focus_widgets(false);
    assert!(!is_widget_placed_on_connected_display(
        &settings,
        "clock",
        &[]
    ));
    assert!(!is_widget_placed_on_connected_display(
        &settings,
        "weather",
        &[]
    ));
}

#[test]
fn shared_placement_keeps_the_widget_on_the_dock_and_requested_islands() {
    let mut settings = DockSettings {
        dynamic_island_enable: true,
        ..DockSettings::default()
    };
    settings.set_widget_enabled("clock", true);
    let monitors = ["DISPLAY1", "DISPLAY2"].map(|name| MonitorInfo {
        handle: 0,
        device_name: name.to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: name == "DISPLAY1",
    });
    for (target, on_dock, on_second_island) in [
        ("both", true, true),
        ("both:DISPLAY1", true, false),
        ("BoTh:display1", true, false),
        ("DISPLAY1", false, false),
    ] {
        settings
            .dynamic_island_placements
            .insert("Clock".to_owned(), target.to_owned());
        assert_eq!(
            is_widget_visible_on_dock(&settings, "clock", &monitors, ""),
            on_dock
        );
        assert_eq!(
            policy::widgets_for_display(
                &["clock"],
                &settings.dynamic_island_placements,
                "DISPLAY1"
            ),
            ["clock"]
        );
        assert_eq!(
            !policy::widgets_for_display(
                &["clock"],
                &settings.dynamic_island_placements,
                "DISPLAY2"
            )
            .is_empty(),
            on_second_island
        );
    }
}

#[test]
fn dock_display_placement_limits_widget_to_the_selected_taskbar() {
    let mut settings = DockSettings {
        dynamic_island_enable: true,
        ..DockSettings::default()
    };
    settings.set_widget_enabled("clock", true);
    settings
        .dynamic_island_placements
        .insert("Clock".to_owned(), "dock:DISPLAY2".to_owned());
    let monitors = ["DISPLAY1", "DISPLAY2"].map(|name| MonitorInfo {
        handle: 0,
        device_name: name.to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: name == "DISPLAY1",
    });

    assert!(!is_widget_visible_on_dock(
        &settings, "clock", &monitors, "DISPLAY1"
    ));
    assert!(is_widget_visible_on_dock(
        &settings, "clock", &monitors, "DISPLAY2"
    ));

    settings
        .dynamic_island_placements
        .insert("Clock".to_owned(), "dock:DISPLAY3".to_owned());
    assert!(is_widget_visible_on_dock(
        &settings, "clock", &monitors, "DISPLAY1"
    ));
    assert!(!is_widget_visible_on_dock(
        &settings, "clock", &monitors, "DISPLAY2"
    ));
}

#[test]
fn strip_regrouping_retains_selected_widget_position() {
    let before = pack_strip_pages(&[100.0, 100.0, 100.0], 220.0, 10.0);
    let after = pack_strip_pages(&[150.0, 100.0, 100.0], 220.0, 10.0);
    assert_eq!(group_position(&before, 1), Some((0, 1)));
    assert_eq!(group_position(&after, 1), Some((1, 0)));
    assert_eq!(group_position(&before, 2), Some((1, 0)));
    assert_eq!(group_position(&after, 2), Some((1, 1)));
    assert_eq!(group_position(&after, 3), None);
    assert_eq!(group_position(&[], 0), None);
}

#[test]
fn expanded_focus_anchor_restores_the_same_widget_after_page_regrouping() {
    let page_ids = ["clock", "stats", "weather", "audio"]
        .map(str::to_owned)
        .to_vec();
    let regrouped = vec![vec![0], vec![1, 2], vec![3]];
    assert_eq!(
        widget_focus_position(&page_ids, &regrouped, "stats"),
        Some((1, 0))
    );
    assert_eq!(
        widget_focus_position(&page_ids, &regrouped, "audio"),
        Some((2, 0))
    );
    assert_eq!(
        widget_focus_position(&page_ids, &regrouped, "removed"),
        None
    );
}

#[test]
fn strip_layout_packs_widgets_side_by_side_within_budget() {
    let widths = [120.0, 168.0, 314.0, 96.0, 184.0];
    let budget = 500.0;
    let pages = pack_strip_pages(&widths, budget, STRIP_GAP_DIPS);
    // Every widget lands on exactly one page, in order.
    let flat: Vec<usize> = pages.iter().flatten().copied().collect();
    assert_eq!(flat, (0..widths.len()).collect::<Vec<_>>());
    assert!(pages.iter().all(|page| !page.is_empty()));
    assert!(
        pages.len() < widths.len(),
        "Strip must pack several per page"
    );
    for page in &pages {
        let content = group_content_width(&widths, page, STRIP_GAP_DIPS);
        assert!(content.is_finite());
        assert!(content <= budget + 0.01 || page.len() == 1, "{page:?}");
    }
    assert_eq!(pages[0], vec![0, 1]);
    // A widget wider than the whole budget gets its own page, never a panic.
    let wide = pack_strip_pages(&[900.0, 80.0], 300.0, STRIP_GAP_DIPS);
    assert_eq!(wide, vec![vec![0], vec![1]]);
    // Garbage widths are sanitized instead of producing NaN geometry.
    let odd = pack_strip_pages(&[f32::NAN, f32::INFINITY, -4.0], f32::NAN, f32::NAN);
    assert_eq!(odd.iter().flatten().count(), 3);
    for page in &odd {
        assert!(group_content_width(&[f32::NAN, f32::INFINITY, -4.0], page, 0.0).is_finite());
    }
    assert_eq!(
        pack_strip_pages(&[], 400.0, STRIP_GAP_DIPS),
        [] as [std::vec::Vec<usize>; 0]
    );
    assert_eq!(paged_groups(3), vec![vec![0], vec![1], vec![2]]);
}

#[test]
fn strip_width_cap_follows_monitor_and_absolute_limit() {
    assert_eq!(strip_max_width_dips(3840.0), STRIP_MAX_WIDTH_DIPS);
    assert!((strip_max_width_dips(1000.0) - 720.0).abs() < 0.01);
    assert!(strip_max_width_dips(f32::NAN).is_finite());
}

#[test]
fn compact_capsule_fits_the_largest_page_without_detail_controls() {
    let widths = [140.0, 96.0, 150.0];
    let groups = vec![vec![0, 1], vec![2]];
    let width = compact_capsule_width(&widths, &groups, 10.0, FIXED_WIDTH_DIPS);
    assert_eq!(width, 266.0);
    for page in 0..groups.len() {
        for controls_visible in [false, true] {
            let header = island_header_layout_for_height(
                width,
                COMPACT_HEIGHT_DIPS,
                COMPACT_HEIGHT_DIPS,
                groups.len(),
                page,
                false,
                controls_visible,
            );
            assert!(header.content_width() >= group_content_width(&widths, &groups[page], 10.0));
            assert!(header.pin.is_none() && header.expand.is_none());
            assert_eq!(header.content_left, HEADER_PAD_X_DIPS);
            assert_eq!(width - header.content_right, HEADER_PAD_X_DIPS);
        }
    }
    assert_eq!(compact_capsule_width(&widths, &groups, 10.0, 200.0), 200.0);
    assert_eq!(
        compact_capsule_width(&[60.0], &[vec![0]], 10.0, FIXED_WIDTH_DIPS),
        60.0 + 2.0 * HEADER_PAD_X_DIPS
    );
}

#[test]
fn compact_capsule_only_reserves_extra_width_when_dots_need_it() {
    let widths = [60.0; 12];
    let groups = paged_groups(widths.len());
    let width = compact_capsule_width(&widths, &groups, 10.0, FIXED_WIDTH_DIPS);
    let dot_span = ACTIVE_DOT_W_DIPS + (MAX_VISIBLE_DOTS - 1) as f32 * (DOT_DIPS + DOT_GAP_DIPS);
    assert_eq!(width, dot_span + COMPACT_HEIGHT_DIPS);
    for page in [0, 5, 11] {
        let header = island_header_layout(width, COMPACT_HEIGHT_DIPS, groups.len(), page, false);
        assert_eq!(header.dots.len(), MAX_VISIBLE_DOTS);
        let inset = COMPACT_HEIGHT_DIPS * 0.5;
        assert!(header.dots.first().unwrap().1.0 >= inset);
        assert!(header.dots.last().unwrap().1.2 <= width - inset);
        assert!(header.content_width() >= widths[page]);
    }
    assert_eq!(
        compact_capsule_width(&widths[..2], &groups[..2], 10.0, FIXED_WIDTH_DIPS),
        60.0 + 2.0 * HEADER_PAD_X_DIPS
    );
}

#[test]
fn single_widget_header_is_centered_without_a_dead_gutter() {
    let content = 120.0;
    let width = island_width_for_content(content, false, false);
    let layout = island_header_layout(width, COMPACT_HEIGHT_DIPS, 1, 0, false);
    assert!(layout.prev.is_none() && layout.next.is_none());
    assert!(layout.pin.is_none() && layout.expand.is_none());
    assert_eq!(layout.dots, [] as [(usize, (f32, f32, f32, f32)); 0]);
    assert!((layout.content_width() - content).abs() < 0.01);
    let left_pad = layout.content_left;
    let right_pad = width - layout.content_right;
    assert!((left_pad - right_pad).abs() < 0.01, "symmetric padding");
    assert_eq!(right_pad, HEADER_PAD_X_DIPS);
    assert_eq!(layout.chip_h, CHIP_H_DIPS);
}

#[test]
fn paged_header_has_no_nav_arrows_and_moves_dots_to_bottom_when_expanded() {
    let width = FIXED_WIDTH_DIPS;
    let compact = island_header_layout(width, COMPACT_HEIGHT_DIPS, 4, 2, false);
    assert!(compact.prev.is_none() && compact.next.is_none());
    assert!(compact.pin.is_none() && compact.expand.is_none());
    assert!(
        (compact.content_left - (width - compact.content_right)).abs() < 0.01,
        "content stays centered"
    );
    assert_eq!(compact.dots.len(), 4);
    let active = compact.dots.iter().find(|(page, _)| *page == 2).unwrap().1;
    assert!((active.2 - active.0 - ACTIVE_DOT_W_DIPS).abs() < 0.01);
    let other = compact.dots.iter().find(|(page, _)| *page == 0).unwrap().1;
    assert!((other.2 - other.0 - DOT_DIPS).abs() < 0.01);
    // Compact mode keeps dots below the chip inside the header.
    assert!(other.1 >= compact.chip_top + compact.chip_h);
    assert!(other.3 <= COMPACT_HEIGHT_DIPS);

    // Expanded mode moves the dots to the bottom edge of the capsule and leaves
    // room below the detail panel so they never overlap.
    let expanded = island_header_layout_for_height(
        width,
        COMPACT_HEIGHT_DIPS,
        EXPANDED_HEIGHT_DIPS,
        4,
        2,
        true,
        true,
    );
    assert!(expanded.prev.is_none() && expanded.next.is_none());
    assert!(expanded.pin.is_some() && expanded.expand.is_some());
    let exp_dot = expanded.dots.iter().find(|(page, _)| *page == 0).unwrap().1;
    let detail = island_detail_layout_with_bottom_inset(
        width,
        COMPACT_HEIGHT_DIPS,
        EXPANDED_HEIGHT_DIPS,
        DETAILS_BOTTOM_WITH_DOTS_DIPS,
        4,
        3,
    );
    assert!(exp_dot.1 >= detail.panel.3);
    assert!(exp_dot.3 <= EXPANDED_HEIGHT_DIPS);
    // Header chip centers vertically once dots leave the header.
    assert!(expanded.chip_top > compact.chip_top);

    // Many pages show a bounded window of dots around the current page.
    let many = island_header_layout(width, COMPACT_HEIGHT_DIPS, 30, 29, false);
    assert_eq!(many.dots.len(), MAX_VISIBLE_DOTS);
    assert!(many.dots.iter().any(|(page, _)| *page == 29));
    assert_eq!(
        island_button_click_action(IslandButton::Dot(3)),
        IslandClickAction::GoToPage(3)
    );
}

#[test]
fn compact_page_indicators_do_not_change_content_width() {
    let width = FIXED_WIDTH_DIPS;
    let shown = island_header_layout_with_controls(width, COMPACT_HEIGHT_DIPS, 4, 2, false, true);
    let hidden = island_header_layout_with_controls(width, COMPACT_HEIGHT_DIPS, 4, 2, false, false);
    assert!(shown.prev.is_none() && shown.next.is_none());
    assert!(shown.expand.is_none() && shown.pin.is_none());
    assert_eq!(shown.dots.len(), 4);
    assert!(
        hidden.prev.is_none()
            && hidden.next.is_none()
            && hidden.expand.is_none()
            && hidden.pin.is_none()
    );
    assert_eq!(hidden.dots, [] as [(usize, (f32, f32, f32, f32)); 0]);
    assert_eq!(hidden.content_width(), shown.content_width());
    assert!((hidden.content_left - HEADER_PAD_X_DIPS).abs() < 0.01);
    assert!((width - hidden.content_right - HEADER_PAD_X_DIPS).abs() < 0.01);
    // With no dots underneath, the chip is vertically centered.
    assert!(hidden.chip_top > shown.chip_top);
}

#[test]
fn detail_layout_fits_the_expanded_island() {
    let layout = island_detail_layout(
        island_geo::EXPANDED_PREFERRED_MIN_DIPS,
        COMPACT_HEIGHT_DIPS,
        EXPANDED_HEIGHT_DIPS,
        6,
        4,
    );
    assert_eq!(layout.rows.len(), 4);
    assert_eq!(layout.buttons.len(), 4);
    let inside = |r: DipRect| {
        r.0 >= layout.panel.0 - 0.01
            && r.2 <= layout.panel.2 + 0.01
            && r.1 >= layout.panel.1 - 0.01
            && r.3 <= layout.panel.3 + 0.01
    };
    assert!(layout.rows.iter().copied().all(inside));
    assert!(layout.buttons.iter().copied().all(inside));
    assert!(layout.panel.3 <= EXPANDED_HEIGHT_DIPS);
    let last_row = layout.rows.last().unwrap();
    assert!(
        last_row.3 <= layout.buttons[0].1,
        "rows never overlap buttons"
    );
    let narrow = island_detail_layout(f32::NAN, COMPACT_HEIGHT_DIPS, EXPANDED_HEIGHT_DIPS, 1, 0);
    assert!(narrow.panel.2.is_finite() && narrow.rows.len() == 1);
}

#[test]
fn detail_rows_use_full_width_when_the_summary_and_actions_fit() {
    let spacious = island_detail_layout(440.0, 34.0, 246.0, 2, 1);
    assert!(spacious.rows[0].1 > spacious.subtitle.3);
    assert_eq!(spacious.rows[0].0, spacious.title.0);
    assert_eq!(spacious.rows[0].2, spacious.title.2);
    assert!(spacious.rows[1].3 < spacious.buttons[0].1);

    let dense = island_detail_layout(440.0, 34.0, 246.0, 4, 1);
    assert!(dense.rows[0].0 > dense.title.2);
    assert!(dense.rows[3].3 < dense.buttons[0].1);
}

#[test]
fn maximized_detail_layouts_use_available_height_without_stretching_artwork() {
    let height = 360.0;
    let inset = island_geo::DETAILS_PADDING_BOTTOM_DIPS;
    let media = island_media_detail_layout(560.0, MEDIA_EXPANDED_HEADER_DIPS, height, inset);
    let media_body = media.media.as_ref().unwrap();
    assert_eq!(media.panel.3, height - inset);
    assert!(media_body.artwork.3 - media_body.artwork.1 <= 108.0);
    assert!(media_body.artwork.3 < media_body.progress_bar.1);
    assert!(media_body.progress_bar.3 <= media.panel.3);

    let clock = island_clock_detail_layout_with_notes(
        540.0,
        MEDIA_EXPANDED_HEADER_DIPS,
        height,
        inset,
        Some(2),
    );
    let clock_body = clock.clock.as_ref().unwrap();
    let drawer = clock_body.notes_drawer.as_ref().unwrap();
    assert_eq!(clock.panel.3, height - inset);
    assert!(clock_body.divider_bottom < drawer.heading_rect.1);
    assert!(drawer.add_btn.3 <= clock.panel.3);

    let weather = island_weather_detail_layout(540.0, MEDIA_EXPANDED_HEADER_DIPS, height, inset, 3);
    let weather_body = weather.weather.as_ref().unwrap();
    assert_eq!(weather.panel.3, height - inset);
    assert_eq!(weather_body.forecast_rows.len(), 3);
    assert!(weather_body.forecast_rows[2].3 <= weather.panel.3);
}

#[test]
fn system_detail_layout_places_stats_net_audio_and_quick_controls_in_panel() {
    use crate::widgets::island_system::{
        AudioCard, NetCard, ProcessList, ProcessRow, QuickCard, QuickTile, StatsCard, StatsMetric,
        SystemCard, SystemSlider,
    };

    let stats_card = SystemCard::Stats(StatsCard {
        metrics: vec![
            StatsMetric {
                label: "CPU".into(),
                value: "28%".into(),
                temperature: None,
                history: vec![0.2, 0.3],
            },
            StatsMetric {
                label: "GPU".into(),
                value: "16%".into(),
                temperature: Some("54°C".into()),
                history: vec![0.1, 0.2],
            },
        ],
        app_label: "App".into(),
        cpu_label: "CPU".into(),
        processes: ProcessList::Ready(vec![
            ProcessRow {
                name: "Chrome".into(),
                icon: None,
                value: "12%".into(),
            },
            ProcessRow {
                name: "Code".into(),
                icon: None,
                value: "8%".into(),
            },
        ]),
    });
    let stats_layout = island_system_detail_layout(
        &stats_card,
        360.0,
        MEDIA_EXPANDED_HEADER_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS + stats_card.expanded_height(),
        island_geo::DETAILS_PADDING_BOTTOM_DIPS,
    );
    let sys = stats_layout.system.as_ref().unwrap();
    assert_eq!(sys.tiles.len(), 2);
    assert!(sys.tiles[0].2 < sys.tiles[1].0);
    assert_eq!(sys.rows.len(), 2);
    assert!(sys.row_header.is_some());
    let maximized = island_system_detail_layout(
        &stats_card,
        360.0,
        MEDIA_EXPANDED_HEADER_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS + stats_card.expanded_height() + 200.0,
        island_geo::DETAILS_PADDING_BOTTOM_DIPS,
    );
    let max_sys = maximized.system.as_ref().unwrap();
    assert!(max_sys.tiles[0].3 > sys.tiles[0].3);
    assert!(max_sys.rows[0].3 - max_sys.rows[0].1 > sys.rows[0].3 - sys.rows[0].1);
    assert!(max_sys.rows[1].3 < maximized.panel.3);

    let net_card = SystemCard::Net(NetCard {
        down_label: "Download".into(),
        up_label: "Upload".into(),
        down: "84.6".into(),
        up: "12.3".into(),
        unit: "MB/s".into(),
        down_history: vec![0.4, 0.8],
        up_history: vec![0.1, 0.2],
    });
    let net_layout = island_system_detail_layout(
        &net_card,
        360.0,
        MEDIA_EXPANDED_HEADER_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS + net_card.expanded_height(),
        island_geo::DETAILS_PADDING_BOTTOM_DIPS,
    );
    let net_sys = net_layout.system.as_ref().unwrap();
    let chart = net_sys.chart.unwrap();
    assert_eq!(net_sys.values.len(), 2);
    assert!(chart.2 < net_sys.values[0].0);

    let audio_card = SystemCard::Audio(AudioCard {
        device_label: "Output".into(),
        device: "Speakers".into(),
        volume_label: "Volume".into(),
        volume: 64,
        muted: false,
    });
    let audio_layout = island_system_detail_layout(
        &audio_card,
        360.0,
        MEDIA_EXPANDED_HEADER_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS + audio_card.expanded_height(),
        island_geo::DETAILS_PADDING_BOTTOM_DIPS,
    );
    assert_eq!(audio_layout.buttons.len(), 1);
    let audio_sys = audio_layout.system.as_ref().unwrap();
    assert_eq!(audio_sys.sliders.len(), 1);
    assert_eq!(audio_sys.sliders[0].kind, SystemSlider::Volume);

    let tile = |label: &'static str, on: bool| QuickTile {
        glyph: "",
        label,
        on,
    };
    let quick_card = SystemCard::Quick(QuickCard {
        wifi: tile("Wi-Fi", true),
        bluetooth: tile("Bluetooth", true),
        night_light: tile("Night light", false),
        do_not_disturb: tile("Do not disturb", false),
        brightness_label: "Brightness",
        brightness: Some(72),
        opacity_label: "Opacity",
        opacity: 96,
    });
    let quick_layout = island_system_detail_layout(
        &quick_card,
        360.0,
        MEDIA_EXPANDED_HEADER_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS + quick_card.expanded_height(),
        island_geo::DETAILS_PADDING_BOTTOM_DIPS,
    );
    // 2 split tiles (4 buttons) + 2 standard tiles = 6 buttons.
    assert_eq!(quick_layout.buttons.len(), 6);
    assert!((quick_layout.buttons[0].2 - quick_layout.buttons[1].0).abs() < 0.01);
    assert!((quick_layout.buttons[2].2 - quick_layout.buttons[3].0).abs() < 0.01);
    let quick_sys = quick_layout.system.as_ref().unwrap();
    assert_eq!(quick_sys.sliders.len(), 2);
    assert_eq!(quick_sys.sliders[0].kind, SystemSlider::Brightness);
    assert_eq!(quick_sys.sliders[1].kind, SystemSlider::Opacity);

    assert_eq!(island_detail_scroll_offset(50.0, 100.0, f32::NAN), 50.0);
    assert_eq!(island_detail_scroll_offset(50.0, 100.0, 80.0), 100.0);
    assert_eq!(island_detail_scroll_offset(50.0, 100.0, -80.0), 0.0);
}

#[test]
fn system_slider_hover_uses_the_button_index_space() {
    use crate::widgets::island_system::SystemSlider;

    let sliders = [
        IslandSliderLayout {
            kind: SystemSlider::Volume,
            label: (0.0, 0.0, 10.0, 10.0),
            track: (10.0, 20.0, 100.0, 32.0),
        },
        IslandSliderLayout {
            kind: SystemSlider::Brightness,
            label: (0.0, 40.0, 10.0, 50.0),
            track: (10.0, 60.0, 100.0, 72.0),
        },
    ];
    // Sliders continue the button index space; the painter lights the hover
    // outline on `layout.buttons.len() + slider index`, the same index the
    // keyboard focus sets.
    assert_eq!(system_slider_action_index(3, &sliders, 40.0, 26.0), Some(3));
    assert_eq!(system_slider_action_index(3, &sliders, 6.0, 26.0), Some(3));
    assert_eq!(system_slider_action_index(3, &sliders, 40.0, 66.0), Some(4));
    // The gap between tracks and points outside every track hover nothing.
    assert_eq!(system_slider_action_index(3, &sliders, 40.0, 45.0), None);
    assert_eq!(system_slider_action_index(3, &sliders, 200.0, 26.0), None);
}

#[test]
fn quick_settings_buttons_follow_reading_direction_in_action_order() {
    use opentaskbar_ui::direction::Direction;

    for (left, right) in [(12.0, 332.0), (24.0, 520.0)] {
        let ltr = quick_tile_buttons(left, right, 48.0, Direction::Ltr);
        let rtl = quick_tile_buttons(left, right, 48.0, Direction::Rtl);
        for (normal, mirrored) in ltr.iter().zip(rtl.iter()) {
            assert_eq!(mirrored.0, left + right - normal.2);
            assert_eq!(mirrored.2, left + right - normal.0);
            assert_eq!((mirrored.1, mirrored.3), (normal.1, normal.3));
            assert!(mirrored.0 >= left && mirrored.2 <= right);
            assert!(mirrored.0 < mirrored.2);
        }
        // Each picker stays adjacent to its own toggle after mirroring.
        assert_eq!(rtl[0].0, rtl[1].2);
        assert_eq!(rtl[2].0, rtl[3].2);
        assert!(rtl[0].0 > rtl[2].2);
        assert!(rtl[4].0 > rtl[5].2);
        assert!(rtl[4].1 > rtl[0].3);
    }
}

#[test]
fn pill_split_background_and_divider_survive_rtl_mirroring() {
    // LTR: `main` sits left of `more`; the background spans both and the
    // divider is the shared edge `more.0`.
    let (whole, divider) = pill_split_rects((8.0, 0.0, 38.0, 26.0), (38.0, 0.0, 58.0, 26.0), false);
    assert_eq!(whole, (8.0, 0.0, 58.0, 26.0));
    assert_eq!(divider, 38.0);

    // RTL: `quick_pill_layout` mirrors the rects so `more` sits left of
    // `main`. The old `(main.0, more.2)` background collapsed to zero width
    // (main.0 == more.2 == 222) and the divider landed on the outer edge
    // (more.0 == 202); the bounding box and the `more.2` divider fix both.
    let (whole, divider) =
        pill_split_rects((222.0, 0.0, 252.0, 26.0), (202.0, 0.0, 222.0, 26.0), true);
    assert_eq!(whole, (202.0, 0.0, 252.0, 26.0));
    assert!(
        whole.2 > whole.0,
        "RTL background must keep a non-zero width"
    );
    assert_eq!(
        divider, 222.0,
        "divider must sit on the shared edge, not the outer edge"
    );
}

#[test]
fn system_detail_layout_handles_non_finite_dimensions() {
    use crate::widgets::island_system::SystemCard;

    let card = SystemCard::Day {
        percent: "59%".into(),
        hours: 14.0,
        segments: 24,
        start_label: "00:00".into(),
        end_label: "24:00".into(),
        remaining: "10h left".into(),
        metrics: [("70%".into(), "Week".into()), ("95%".into(), "Year".into())],
    };
    let layout = island_system_detail_layout(&card, f32::NAN, 34.0, 220.0, 8.0);
    let sys = layout.system.as_ref().unwrap();
    assert!(sys.timeline.is_some());
    assert!(sys.timeline_labels.is_some());
    assert!(
        [
            layout.panel.0,
            layout.panel.1,
            layout.panel.2,
            layout.panel.3
        ]
        .into_iter()
        .all(f32::is_finite)
    );
}

#[test]
fn modal_flyout_and_island_wndproc_guards_nest_and_drop_cleanly() {
    assert!(!is_modal_flyout_active());
    {
        let outer = ModalFlyoutGuard::enter();
        assert!(is_modal_flyout_active());
        {
            let inner = ModalFlyoutGuard::enter();
            assert!(is_modal_flyout_active());
            drop(inner);
            assert!(
                is_modal_flyout_active(),
                "outer guard must remain active after inner drops"
            );
        }
        drop(outer);
    }
    assert!(
        !is_modal_flyout_active(),
        "depth must return to zero when all guards drop"
    );

    let first = IslandWndProcGuard::try_enter().expect("initial wndproc entry");
    assert!(
        IslandWndProcGuard::try_enter().is_none(),
        "re-entrant island_wnd_proc must be blocked while guard is held"
    );
    drop(first);
    let second = IslandWndProcGuard::try_enter().expect("entry succeeds after drop");
    drop(second);
}

#[test]
fn rebase_slide_offset_preserves_visual_position_when_viewport_width_changes() {
    // Resting on page 2 with viewport width 160 px -> slide_offset_px = -320 px.
    // Switching to page 3 widens viewport to 310 px: re-based from_px must place
    // page 2 cleanly at drag_delta == 0.0 (not jumped by 2 * 150 px).
    let prev_page = 2usize;
    let prev_vp_px = 160.0_f32;
    let new_vp_px = 310.0_f32;
    let resting_offset = -(prev_page as f32) * prev_vp_px;
    let from_resting = rebase_slide_offset(resting_offset, prev_page, prev_vp_px, new_vp_px);
    assert!(
        (from_resting + (prev_page as f32) * new_vp_px).abs() < 1e-4,
        "resting page 2 must start at 0 px shift in the new viewport, got {from_resting}"
    );

    // Dragged by -45 px from page 2 before releasing to page 3 with a narrower
    // viewport (120 px): page 2 must still sit at -45 px in the new viewport.
    let drag_delta = -45.0_f32;
    let dragged_offset = -(prev_page as f32) * prev_vp_px + drag_delta;
    let narrow_vp_px = 120.0_f32;
    let from_dragged = rebase_slide_offset(dragged_offset, prev_page, prev_vp_px, narrow_vp_px);
    let prev_page_shift = (prev_page as f32) * narrow_vp_px + from_dragged;
    assert!(
        (prev_page_shift - drag_delta).abs() < 1e-4,
        "dragged page 2 must preserve drag_delta={drag_delta}, got {prev_page_shift}"
    );

    // Equal viewport width is an exact identity.
    let same_vp = rebase_slide_offset(dragged_offset, prev_page, prev_vp_px, prev_vp_px);
    assert!((same_vp - dragged_offset).abs() < 1e-4);
}

#[test]
fn pin_slot_mirrors_the_expand_button_without_moving_content() {
    for pages in [1, 4] {
        let width = island_width_for_content(200.0, pages > 1, true);
        let layout = island_header_layout_for_height(
            width,
            COMPACT_HEIGHT_DIPS,
            EXPANDED_HEIGHT_DIPS,
            pages,
            0,
            true,
            true,
        );
        let pin = layout.pin.expect("pin slot");
        let expand = layout.expand.expect("expand");
        assert!((pin.2 - pin.0 - (expand.2 - expand.0)).abs() < 0.01);
        if pages == 1 {
            assert!((pin.0 - (width - expand.2)).abs() < 0.5, "mirrored inset");
        }
        assert!(pin.2 <= layout.content_left, "pin never overlaps the chips");
        if let Some(prev) = layout.prev {
            assert!(pin.0 >= prev.2 - 0.01, "pin sits after the prev arrow");
        }
    }
    let no_expand = island_header_layout(300.0, COMPACT_HEIGHT_DIPS, 1, 0, false);
    assert!(no_expand.pin.is_none());
    assert_eq!(
        island_button_click_action(IslandButton::Pin),
        IslandClickAction::TogglePin
    );
}

#[test]
fn hud_overlays_preempt_notifications() {
    use IslandOverlayKind::{Hud, Notification};
    assert!(overlay_preempts(None, Notification));
    assert!(overlay_preempts(Some(Notification), Hud));
    assert!(
        overlay_preempts(Some(Hud), Hud),
        "a newer HUD replaces the old one"
    );
    assert!(!overlay_preempts(Some(Hud), Notification));
}

#[test]
fn overlay_layouts_keep_every_element_inside_the_capsule() {
    let inside = |rect: DipRect, w: f32, h: f32| {
        rect.0 >= 0.0 && rect.1 >= 0.0 && rect.2 <= w + 0.01 && rect.3 <= h + 0.01
    };
    for kind in [IslandOverlayKind::Hud, IslandOverlayKind::Notification] {
        for max_width in [f32::NAN, 1920.0, 300.0] {
            for has_progress in [false, true] {
                let layout = island_overlay_layout(kind, has_progress, max_width);
                let (w, h) = (layout.width, layout.height);
                assert!(w.is_finite() && w > 0.0 && h > 0.0);
                for rect in [layout.icon, layout.title, layout.subtitle, layout.body] {
                    assert!(inside(rect, w, h), "{kind:?} {rect:?} in {w}x{h}");
                }
                for (_, rect) in &layout.buttons {
                    assert!(inside(*rect, w, h), "{kind:?} button {rect:?}");
                }
            }
        }
    }
    let notification = island_overlay_layout(IslandOverlayKind::Notification, false, 1920.0);
    assert_eq!(notification.buttons.len(), 1);
    assert_eq!(notification.buttons[0].0, IslandOverlayButton::Dismiss);
    let hud = island_overlay_layout(IslandOverlayKind::Hud, true, 1920.0);
    assert!(hud.progress.is_some() && hud.buttons.is_empty());
}

#[test]
fn island_keyboard_shortcut_helpers() {
    assert_eq!(ctrl_digit_page(u16::from(b'1')), Some(0));
    assert_eq!(ctrl_digit_page(u16::from(b'9')), Some(8));
    assert_eq!(ctrl_digit_page(u16::from(b'0')), None);
    assert_eq!(cycle_page_index(0, 3, -1), 2);
    assert_eq!(cycle_page_index(2, 3, 1), 0);
    assert_eq!(cycle_page_index(1, 3, 1), 2);
    assert_eq!(cycle_page_index(0, 0, 1), 0);
}

#[test]
fn media_album_art_zone_and_minimal_width() {
    assert!(media_album_art_hit("media", 12.0, 38.0));
    assert!(media_album_art_hit("Media", 30.0, 38.0));
    assert!(!media_album_art_hit("media", 80.0, 38.0));
    assert!(!media_album_art_hit("clock", 12.0, 38.0));
    assert!((minimal_width_for(None, 0.0) - MINIMAL_MIN_WIDTH_DIPS).abs() < 0.01);
    let long = "x".repeat(500);
    assert!((minimal_width_for(Some(&long), 22.0) - MINIMAL_MAX_WIDTH_DIPS).abs() < 0.01);
    let mid = minimal_width_for(Some("12:45"), 0.0);
    assert!((MINIMAL_MIN_WIDTH_DIPS..=MINIMAL_MAX_WIDTH_DIPS).contains(&mid));
    assert_eq!(truncate_line("  short  ", 10), "short");
    assert_eq!(truncate_line("abcdefghijkl", 5).chars().count(), 5);
}

#[test]
fn auto_close_delay_uses_fast_close_for_auto_hide_and_unexpanded_reveal() {
    assert_eq!(
        compute_auto_close_delay_ms(false, false, true, true, false, 12),
        Some(AUTO_HIDE_CLOSE_MS)
    );
    assert_eq!(
        compute_auto_close_delay_ms(false, false, true, true, true, 12),
        Some(AUTO_HIDE_CLOSE_MS)
    );
    assert_eq!(
        compute_auto_close_delay_ms(false, false, true, false, true, 0),
        Some(AUTO_HIDE_CLOSE_MS)
    );
    assert_eq!(
        compute_auto_close_delay_ms(false, false, false, true, false, 12),
        Some(REVEAL_CLOSE_MS)
    );
    assert_eq!(
        compute_auto_close_delay_ms(false, false, false, false, true, 12),
        Some(12_000)
    );
    assert_eq!(
        compute_auto_close_delay_ms(false, false, false, false, true, 0),
        None
    );
    assert_eq!(
        compute_auto_close_delay_ms(false, false, false, true, true, 0),
        Some(REVEAL_CLOSE_MS)
    );
    assert_eq!(
        compute_auto_close_delay_ms(true, false, true, true, true, 12),
        None
    );
    assert_eq!(
        compute_auto_close_delay_ms(false, true, true, true, true, 12),
        None
    );
    assert_eq!(
        compute_auto_close_delay_ms(false, false, true, false, false, 12),
        None
    );
}

#[test]
fn clock_detail_layout_separates_summary_and_calendar_columns() {
    let layout = island_clock_detail_layout(
        FIXED_WIDTH_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS,
        CLOCK_EXPANDED_HEIGHT_DIPS,
        DETAILS_BOTTOM_WITH_DOTS_DIPS,
    );
    let clock = layout.clock.expect("clock sub-layout");
    assert_eq!(layout.buttons.len(), 1, "single settings icon button");
    assert!(layout.media.is_none());
    assert!(clock.time_rect.3 < clock.weekday_rect.1);
    assert!(clock.weekday_rect.3 < clock.date_rect.1);
    assert!(clock.date_rect.3 < clock.tz_rect.1);
    assert!(clock.progress_label.3 <= clock.progress_bar.1);
    assert!(clock.time_rect.2 < clock.divider_x);
    assert!(clock.divider_x < clock.cal_header.0);
    assert!(clock.cal_header.3 < clock.cal_weekdays.1);
    assert!(clock.cal_weekdays.3 < clock.cal_grid.1);
    assert!(clock.cal_grid.3 <= layout.panel.3);
    assert!(clock.cal_grid.2 <= layout.panel.2);
}

#[test]
fn screen_capture_overlay_detection_matches_snipping_and_topmost_overlays_only() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_CAPTION, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    let mon = MonitorInfo {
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

    assert!(win32::is_screen_capture_exe(
        r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS\ScreenClippingHost.exe"
    ));
    assert!(!win32::is_screen_capture_exe(r"C:\Windows\notepad.exe"));
    // The Snipping Tool editor is not a capture overlay: after a screenshot it
    // owns the foreground and must not keep menus/flyouts in capture mode.
    assert!(!win32::is_screen_capture_exe(
        r"C:\Program Files\WindowsApps\Microsoft.ScreenSketch\SnippingTool.exe"
    ));
    assert!(!win32::is_screen_capture_exe(
        r"C:\Windows\System32\ScreenSketch.exe"
    ));

    // Topmost borderless fullscreen capture overlay (even with WS_EX_TOOLWINDOW) matches.
    assert!(win32::is_topmost_fullscreen_overlay(
        0,
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        false,
        (0, 0, 1920, 1080),
        &mon,
    ));
    // Non-topmost fullscreen or titled maximized windows do not trigger passthrough.
    assert!(!win32::is_topmost_fullscreen_overlay(
        0,
        0,
        false,
        (0, 0, 1920, 1080),
        &mon,
    ));
    assert!(!win32::is_topmost_fullscreen_overlay(
        WS_CAPTION,
        WS_EX_TOPMOST,
        false,
        (0, 0, 1920, 1080),
        &mon,
    ));
    // Cloaked or partial topmost overlays (e.g. small floating PiP) do not match.
    assert!(!win32::is_topmost_fullscreen_overlay(
        0,
        WS_EX_TOPMOST,
        true,
        (0, 0, 1920, 1080),
        &mon,
    ));
    assert!(!win32::is_topmost_fullscreen_overlay(
        0,
        WS_EX_TOPMOST,
        false,
        (1400, 700, 1900, 1000),
        &mon,
    ));
}

#[test]
fn weather_layout_mirrors_controls_and_forecast_columns_without_changing_numeric_scale() {
    use opentaskbar_ui::direction::Direction;

    for width in [320.0, 440.0, 540.0] {
        for height in [220.0, 500.0] {
            for count in 0..=3 {
                let layout = |direction| {
                    island_weather_detail_layout_for_direction(
                        width,
                        MEDIA_EXPANDED_HEADER_DIPS,
                        height,
                        DETAILS_BOTTOM_WITH_DOTS_DIPS,
                        count,
                        direction,
                    )
                };
                let ltr = layout(Direction::Ltr);
                let rtl = layout(Direction::Rtl);
                let a = ltr.weather.as_ref().expect("LTR weather layout");
                let b = rtl.weather.as_ref().expect("RTL weather layout");
                let reflected = |r: DipRect| (width - r.2, r.1, width - r.0, r.3);
                let close = |a: DipRect, b: DipRect| {
                    assert!((a.0 - b.0).abs() < 0.001 && (a.2 - b.2).abs() < 0.001);
                    assert!((a.1 - b.1).abs() < 0.001 && (a.3 - b.3).abs() < 0.001);
                };
                for (left, right) in [
                    (a.hero_icon, b.hero_icon),
                    (a.hero_temp, b.hero_temp),
                    (a.city_rect, b.city_rect),
                    (a.cond_rect, b.cond_rect),
                    (a.pills_rect, b.pills_rect),
                    (a.forecast_title, b.forecast_title),
                    (a.forecast_today_range, b.forecast_today_range),
                    (ltr.buttons[0], rtl.buttons[0]),
                ] {
                    close(reflected(left), right);
                }
                assert!((a.divider_x + b.divider_x - width).abs() < 0.001);
                assert_eq!(a.forecast_rows.len(), count);
                for (&left, &right) in a.forecast_rows.iter().zip(&b.forecast_rows) {
                    close(reflected(left), right);
                    let lc = weather_forecast_columns(left, Direction::Ltr);
                    let rc = weather_forecast_columns(right, Direction::Rtl);
                    for (l, r) in [(lc.day, rc.day), (lc.icon, rc.icon)] {
                        close(reflected(l), r);
                        assert!(r.0 >= right.0 - 0.001 && r.2 <= right.2 + 0.001);
                    }
                    assert!(rc.track.0 >= right.0 && rc.track.2 <= right.2);
                    for cols in [lc, rc] {
                        assert!(cols.low.2 <= cols.track.0 && cols.track.2 <= cols.high.0);
                    }
                }
            }
        }
    }
}

#[test]
fn weather_detail_layout_and_atmospheric_palettes_cover_all_modes() {
    let layout = island_weather_detail_layout(
        FIXED_WIDTH_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS,
        WEATHER_EXPANDED_HEIGHT_DIPS,
        DETAILS_BOTTOM_WITH_DOTS_DIPS,
        3,
    );
    let weather = layout.weather.expect("weather sub-layout");
    assert_eq!(layout.buttons.len(), 1, "single refresh icon button");
    assert_eq!(weather.forecast_rows.len(), 3);
    assert!(weather.hero_icon.2 < weather.hero_temp.0);
    assert!(weather.hero_temp.3 < weather.city_rect.1);
    assert!(weather.city_rect.3 < weather.cond_rect.1);
    assert!(weather.hero_temp.2 < weather.divider_x);
    assert!(weather.divider_x < weather.forecast_title.0);
    assert!(
        weather.forecast_title.2 <= weather.forecast_today_range.0 - 5.9,
        "forecast title and today range must not overlap"
    );
    assert!(
        weather.forecast_today_range.2 - weather.forecast_today_range.0 >= 90.0,
        "today range header must fit negative temperatures without clipping"
    );
    assert!(weather.forecast_rows[0].3 <= weather.forecast_rows[1].1 + 0.5);
    assert!(weather.forecast_rows[2].3 <= layout.panel.3);
    let forecast_cols = weather_forecast_columns(
        weather.forecast_rows[0],
        opentaskbar_ui::direction::Direction::Ltr,
    );
    assert!(
        forecast_cols.day.2 - forecast_cols.day.0 >= 60.0,
        "forecast day label column must fit full names like Tomorrow/Morgen: {:?}",
        forecast_cols.day
    );
    assert!(
        forecast_cols.track.2 - forecast_cols.track.0 >= 36.0,
        "forecast thermal track must stay readable: {:?}",
        forecast_cols.track
    );
    assert!(
        forecast_cols.day.2 <= forecast_cols.icon.0
            && forecast_cols.icon.2 <= forecast_cols.low.0
            && forecast_cols.low.2 <= forecast_cols.track.0
            && forecast_cols.track.2 <= forecast_cols.high.0,
        "forecast row columns must not overlap: {forecast_cols:?}"
    );

    // Clear weather switches cleanly between daylight azure and clear-night indigo.
    let clear_day = weather_ambient_palette(crate::widgets::WeatherKind::Clear, 12 * 60);
    let clear_night = weather_ambient_palette(crate::widgets::WeatherKind::Clear, 2 * 60);
    assert_ne!(clear_day.colors, clear_night.colors);

    // 24-hour clock sky transitions smoothly across night, dawn, noon, and sunset.
    let night = clock_sky_palette(2 * 60);
    let dawn = clock_sky_palette(6 * 60 + 30);
    let noon = clock_sky_palette(14 * 60);
    let sunset = clock_sky_palette(18 * 60 + 30);
    assert_ne!(night.colors, dawn.colors);
    assert_ne!(dawn.colors, noon.colors);
    assert_ne!(noon.colors, sunset.colors);
}

#[test]
fn dynamic_island_pinned_round_trips_through_settings_json() {
    let mut settings = DockSettings::default();
    assert!(!settings.dynamic_island_pinned());
    settings.set_dynamic_island_pinned(true);
    assert!(settings.dynamic_island_pinned());
    let json = serde_json::to_string(&settings).expect("serialize settings");
    let loaded: DockSettings = serde_json::from_str(&json).expect("deserialize settings");
    assert!(loaded.dynamic_island_pinned());
}

#[test]
fn media_timeline_ratio_scales_thumb_inset_for_pointer_dpi() {
    use crate::dock::dynamic_island::input::media_progress_ratio_px;
    use crate::widgets::media_ext::island_slider_thumb_radius;
    let radius_dip = island_slider_thumb_radius(0.0);
    // 150% DPI: physical-pixel taps at both ends of a pixel-width bar map to 0/1.
    for dpi in [1.0_f32, 1.5, 2.0] {
        let width_px = 200.0 * dpi;
        assert!((media_progress_ratio_px(0.0, width_px, radius_dip, dpi) - 0.0).abs() < 1e-6);
        assert!((media_progress_ratio_px(width_px, width_px, radius_dip, dpi) - 1.0).abs() < 1e-6);
    }
    // A zero/NaN DPI falls back to 1.0 instead of collapsing the inset.
    let w = 200.0;
    assert_eq!(
        media_progress_ratio_px(0.0, w, radius_dip, 0.0),
        media_progress_ratio_px(0.0, w, radius_dip, 1.0)
    );
}

#[test]
fn prayer_atmosphere_is_static_distinct_and_meets_wcag_aa_contrast() {
    use crate::widgets::telemetry::PrayerPeriod;
    fn rel_lum(c: (u8, u8, u8)) -> f64 {
        let lin = |u: u8| {
            let s = f64::from(u) / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
    }
    fn blend(fg: (u8, u8, u8), bg: (u8, u8, u8), a: f64) -> (u8, u8, u8) {
        let ch = |f: u8, b: u8| ((f64::from(f) * a + f64::from(b) * (1.0 - a)).round()) as u8;
        (ch(fg.0, bg.0), ch(fg.1, bg.1), ch(fg.2, bg.2))
    }
    fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
        let (l1, l2) = (rel_lum(a), rel_lum(b));
        (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
    }

    assert!(
        AtmosphereScene::Clock {
            minutes_of_day: 600
        }
        .is_animated()
    );
    assert!(
        AtmosphereScene::Weather {
            kind: crate::widgets::WeatherKind::Clear,
            minutes_of_day: 600,
        }
        .is_animated()
    );

    let mut dark_palettes = Vec::new();
    for period in PrayerPeriod::ALL {
        assert!(!AtmosphereScene::Prayer { period }.is_animated());
        let dark = prayer_ambient_palette(period, true);
        let light = prayer_ambient_palette(period, false);
        dark_palettes.push(dark.colors);
        // Dark Glass (0.476 over #18181C), Dark Solid (0.527 over #18181C), True Black (0.408 over #000).
        for stop in dark.colors {
            for (bg, alpha) in [
                ((0x18, 0x18, 0x1c), 0.476),
                ((0x18, 0x18, 0x1c), 0.527),
                ((0, 0, 0), 0.408),
            ] {
                let sample = blend(stop, bg, alpha);
                assert!(
                    contrast((255, 255, 255), sample) >= 4.5,
                    "dark contrast failed for {period:?}: stop={stop:?}, bg={bg:?}"
                );
            }
        }
        // Light Glass (0.323 over #F7F7FA), Light Solid (0.340 over #F7F7FA).
        for stop in light.colors {
            for alpha in [0.323, 0.340] {
                let sample = blend(stop, (0xf7, 0xf7, 0xfa), alpha);
                assert!(
                    contrast((0x12, 0x12, 0x12), sample) >= 4.5,
                    "light contrast failed for {period:?}: stop={stop:?}"
                );
            }
        }
    }
    // Every period uses a distinct color palette.
    for i in 0..dark_palettes.len() {
        for j in (i + 1)..dark_palettes.len() {
            assert_ne!(dark_palettes[i], dark_palettes[j]);
        }
    }

    // 220 DIP Prayer detail card reuses Clock's non-overlapping two-column geometry.
    let layout = island_clock_detail_layout(
        FIXED_WIDTH_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS,
        CLOCK_EXPANDED_HEIGHT_DIPS,
        DETAILS_BOTTOM_WITH_DOTS_DIPS,
    );
    let cols = layout.clock.expect("prayer/clock column layout");
    assert_eq!(layout.buttons.len(), 1);
    assert!(cols.time_rect.2 < cols.divider_x);
    assert!(cols.divider_x < cols.cal_header.0);
    assert!(layout.buttons[0].3 < cols.progress_label.1);
}

#[test]
fn static_clock_and_weather_skies_meet_aa_in_both_theme_families() {
    use crate::widgets::{WeatherKind, media_ambient::wcag_contrast_ratio};
    for minutes in (0..1440).step_by(15) {
        let time = SkyTime::from_minutes(minutes);
        let weather = [
            WeatherKind::Clear,
            WeatherKind::Cloudy,
            WeatherKind::Rain,
            WeatherKind::Storm,
            WeatherKind::Snow,
        ];
        for scene in std::iter::once(SurfaceAtmosphere::Clock(time))
            .chain(weather.map(|kind| SurfaceAtmosphere::Weather(kind, time)))
        {
            for (dark, ink) in [(true, (255, 255, 255)), (false, (18, 18, 18))] {
                let sky = scene.palette(dark);
                for stop in sky.colors {
                    assert!(
                        wcag_contrast_ratio(ink, stop) >= 4.5,
                        "{scene:?}, dark={dark}, stop={stop:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn static_sky_time_wraps_and_quantizes_before_cache_lookup() {
    for minute in 0..1440 {
        let time = SkyTime::from_minutes(minute);
        assert_eq!(time.minutes(), minute / 15 * 15);
        assert_eq!(time, SkyTime::from_minutes(minute + 1440));
    }
}

#[test]
fn prayer_surface_preserves_all_six_reviewed_palettes() {
    for period in crate::widgets::telemetry::PrayerPeriod::ALL {
        for dark in [false, true] {
            let sky = SurfaceAtmosphere::Prayer(period).palette(dark);
            let prayer = prayer_ambient_palette(period, dark);
            assert_eq!(sky.colors, prayer.colors);
            assert_eq!(sky.accent, prayer.accent);
        }
    }
}

#[test]
fn market_atmosphere_palettes_match_spec_and_meet_aa_contrast() {
    use crate::widgets::media_ambient::wcag_contrast_ratio;

    assert_eq!(
        market_ambient_palette(MarketTrend::Bullish).colors,
        [(0x06, 0x3b, 0x2a), (0x05, 0x96, 0x69), (0x34, 0xd3, 0x99)]
    );
    assert_eq!(
        market_ambient_palette(MarketTrend::Bearish).colors,
        [(0x4c, 0x0d, 0x1c), (0xbe, 0x12, 0x3c), (0xfb, 0x71, 0x85)]
    );
    assert_eq!(
        market_ambient_palette(MarketTrend::Flat).colors,
        [(0x1e, 0x29, 0x3b), (0x47, 0x55, 0x69), (0xea, 0xb3, 0x08)]
    );

    let over = |(r, g, b): crate::design::Rgb, (br, bg, bb): crate::design::Rgb, alpha: f32| {
        let ch =
            |fg: u8, bg: u8| (f32::from(fg) * alpha + f32::from(bg) * (1.0 - alpha)).round() as u8;
        (ch(r, br), ch(g, bg), ch(b, bb))
    };
    for trend in [
        MarketTrend::Bullish,
        MarketTrend::Bearish,
        MarketTrend::Flat,
    ] {
        let scene = SurfaceAtmosphere::Market(trend);
        for dark in [false, true] {
            let ink = SurfaceAtmosphere::ink(dark);
            let base = SurfaceAtmosphere::glass_base(dark);
            let pal = scene.palette(dark);
            for stop in pal.colors {
                assert!(
                    wcag_contrast_ratio(ink, stop) >= 4.5,
                    "Market({trend:?}) dark={dark} direct stop={stop:?}"
                );
                for wallpaper in [(0, 0, 0), (255, 255, 255)] {
                    let surface = over(base, wallpaper, SurfaceAtmosphere::GLASS_BASE_ALPHA);
                    for alpha in [0.0, 0.24, 0.34, 0.38, 0.42, 0.48] {
                        let painted = over(stop, surface, alpha);
                        assert!(
                            wcag_contrast_ratio(ink, painted) >= 4.5,
                            "Market({trend:?}) dark={dark} alpha={alpha} painted={painted:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn glass_keeps_clock_and_weather_ink_legible_over_black_and_white_wallpapers() {
    use crate::widgets::WeatherKind;
    use crate::widgets::media_ambient::wcag_contrast_ratio;
    let over = |(r, g, b): crate::design::Rgb, (br, bg, bb): crate::design::Rgb, alpha: f32| {
        let channel =
            |fg: u8, bg: u8| (f32::from(fg) * alpha + f32::from(bg) * (1.0 - alpha)).round() as u8;
        (channel(r, br), channel(g, bg), channel(b, bb))
    };
    for dark in [false, true] {
        let ink = SurfaceAtmosphere::ink(dark);
        let base = SurfaceAtmosphere::glass_base(dark);
        for wallpaper in [(0, 0, 0), (255, 255, 255)] {
            let surface = over(base, wallpaper, SurfaceAtmosphere::GLASS_BASE_ALPHA);
            let pal = crate::design::palette(dark);
            let glass_card = over((255, 255, 255), surface, if dark { 0.08 } else { 0.56 });
            let glass_hover = over((255, 255, 255), surface, if dark { 0.14 } else { 0.76 });
            let adjacent_day_ink = SurfaceAtmosphere::secondary_glass_ink(dark, pal.text_secondary);
            assert_ne!(adjacent_day_ink, ink);
            for background in [
                surface,
                glass_card,
                glass_hover,
                pal.elevated,
                pal.hover,
                pal.surface,
            ] {
                assert!(wcag_contrast_ratio(ink, background) >= 4.5);
                assert!(wcag_contrast_ratio(adjacent_day_ink, background) >= 4.5);
            }
            let (today_ink, today_fill) = if dark {
                (pal.text_primary, pal.selected_fill)
            } else {
                ((255, 255, 255), pal.widget_blue)
            };
            assert!(wcag_contrast_ratio(today_ink, today_fill) >= 4.5);
            for minutes in (0..1440).step_by(15) {
                let t = SkyTime::from_minutes(minutes);
                for scene in [
                    SurfaceAtmosphere::Clock(t),
                    SurfaceAtmosphere::Weather(WeatherKind::Clear, t),
                    SurfaceAtmosphere::Weather(WeatherKind::Snow, t),
                ] {
                    for stop in scene.palette(dark).colors {
                        // Include the full flyout fade and the pressed (strongest) chip wash.
                        for alpha in [0.0, 0.24, 0.34, 0.38, 0.42, 0.48] {
                            let painted = over(stop, surface, alpha);
                            assert!(
                                wcag_contrast_ratio(ink, painted) >= 4.5,
                                "{scene:?} {painted:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn disconnected_dock_display_falls_back_without_rewriting_the_placement() {
    let mut settings = DockSettings {
        dynamic_island_enable: true,
        ..DockSettings::default()
    };
    settings.set_widget_enabled("clock", true);
    settings
        .dynamic_island_placements
        .insert("Clock".to_owned(), "dock:DISPLAY3".to_owned());
    let monitors = ["DISPLAY1", "DISPLAY2"].map(|name| MonitorInfo {
        handle: 0,
        device_name: name.to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: name == "DISPLAY2",
    });

    // DISPLAY3 is gone: the widget appears only on the current primary dock.
    assert!(!is_widget_visible_on_dock(
        &settings, "clock", &monitors, "DISPLAY1"
    ));
    assert!(is_widget_visible_on_dock(
        &settings, "clock", &monitors, "DISPLAY2"
    ));
    // The temporary fallback never rewrites the user's saved target.
    assert_eq!(
        settings
            .dynamic_island_placements
            .get("Clock")
            .map(String::as_str),
        Some("dock:DISPLAY3")
    );

    // Reconnecting DISPLAY3 restores the widget there and not on the old fallback.
    let mut reconnected = monitors.to_vec();
    let mut reconnect = reconnected[1].clone();
    reconnect.device_name = "DISPLAY3".to_owned();
    reconnect.is_primary = false;
    reconnected.push(reconnect);
    assert!(!is_widget_visible_on_dock(
        &settings,
        "clock",
        &reconnected,
        "DISPLAY2"
    ));
    assert!(is_widget_visible_on_dock(
        &settings,
        "clock",
        &reconnected,
        "DISPLAY3"
    ));
}

#[test]
fn live_stream_palette_reflects_broadcast_state() {
    let live = live_stream_palette(3);
    assert_eq!(
        live.colors,
        [(0x2e, 0x10, 0x65), (0x6d, 0x28, 0xd9), (0xc0, 0x84, 0xfc)]
    );
    assert_eq!(live.accent, (0xc0, 0x84, 0xfc));
    let standby = live_stream_palette(0);
    assert_eq!(
        standby.colors,
        [(0x18, 0x18, 0x1b), (0x27, 0x27, 0x2a), (0x52, 0x52, 0x5b)]
    );
    assert_eq!(standby.accent, (0xa1, 0xa1, 0xaa));
}

#[test]
fn surface_livestream_palette_changes_with_live_count() {
    let idle = SurfaceAtmosphere::LiveStream { live_count: 0 }.palette(true);
    let live = SurfaceAtmosphere::LiveStream { live_count: 2 }.palette(true);
    assert_ne!(idle.colors, live.colors);
    assert_ne!(idle.accent, live.accent);
}
#[test]
fn worldclock_and_notes_surface_atmospheres_meet_wcag_aa_contrast_and_are_distinct() {
    use crate::widgets::media_ambient::wcag_contrast_ratio;

    // Distinct raw palettes for daytime vs nighttime World Clock and active vs empty Notes.
    let wc_day = world_clock_ambient_palette(false, 13);
    let wc_night = world_clock_ambient_palette(true, 23);
    assert_ne!(wc_day.colors, wc_night.colors);
    assert_ne!(wc_day.accent, wc_night.accent);
    assert_ne!(wc_day.colors, clock_sky_palette(13 * 60).colors);

    let over = |(r, g, b): crate::design::Rgb, (br, bg, bb): crate::design::Rgb, alpha: f32| {
        let channel =
            |fg: u8, bg: u8| (f32::from(fg) * alpha + f32::from(bg) * (1.0 - alpha)).round() as u8;
        (channel(r, br), channel(g, bg), channel(b, bb))
    };

    for (dark, ink) in [(true, (255, 255, 255)), (false, (18, 18, 18))] {
        let base = SurfaceAtmosphere::glass_base(dark);
        let scenes: Vec<SurfaceAtmosphere> = (0..24u8)
            .map(|h| SurfaceAtmosphere::WorldClock {
                active_is_night: !(6..19).contains(&h),
                hour_bucket: h,
            })
            .collect();

        for scene in scenes {
            let sky = scene.palette(dark);
            for stop in sky.colors {
                assert!(
                    wcag_contrast_ratio(ink, stop) >= 4.5,
                    "{scene:?}, dark={dark}, stop={stop:?}"
                );
                for wallpaper in [(0, 0, 0), (255, 255, 255)] {
                    let surface = over(base, wallpaper, SurfaceAtmosphere::GLASS_BASE_ALPHA);
                    for alpha in [0.0, 0.24, 0.38, 0.42, 0.48] {
                        let painted = over(stop, surface, alpha);
                        assert!(
                            wcag_contrast_ratio(ink, painted) >= 4.5,
                            "{scene:?} dark={dark} painted={painted:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn caffeine_atmosphere_meets_wcag_aa_on_every_stop_and_glass_blend() {
    use crate::widgets::CaffeineMood;
    use crate::widgets::media_ambient::wcag_contrast_ratio;

    const MOODS: [CaffeineMood; 3] = [
        CaffeineMood::Off,
        CaffeineMood::ActiveTimed,
        CaffeineMood::ActiveIndefinite,
    ];
    let over = |(r, g, b): crate::design::Rgb, (br, bg, bb): crate::design::Rgb, alpha: f32| {
        let channel =
            |fg: u8, bg: u8| (f32::from(fg) * alpha + f32::from(bg) * (1.0 - alpha)).round() as u8;
        (channel(r, br), channel(g, bg), channel(b, bb))
    };
    for dark in [false, true] {
        let ink = SurfaceAtmosphere::ink(dark);
        let base = SurfaceAtmosphere::glass_base(dark);
        for mood in MOODS {
            let scene = SurfaceAtmosphere::Caffeine(mood);
            let sky = scene.palette(dark);
            // The surface palette is the reviewed palette, untouched by the generic sky lerp.
            assert_eq!(sky.colors, caffeine_ambient_palette(mood, dark).colors);
            for stop in sky.colors {
                assert!(
                    wcag_contrast_ratio(ink, stop) >= 4.5,
                    "{scene:?} dark={dark} stop={stop:?}"
                );
                for wallpaper in [(0, 0, 0), (255, 255, 255)] {
                    let surface = over(base, wallpaper, SurfaceAtmosphere::GLASS_BASE_ALPHA);
                    for alpha in [0.0, 0.24, 0.38, 0.42, 0.48, 1.0] {
                        let painted = over(stop, surface, alpha);
                        assert!(
                            wcag_contrast_ratio(ink, painted) >= 4.5,
                            "{scene:?} dark={dark} painted={painted:?}"
                        );
                    }
                }
            }
        }
        // Moods stay visually distinct, and Off never reuses the warm crema accent.
        let accents: Vec<_> = MOODS
            .iter()
            .map(|&mood| caffeine_ambient_palette(mood, dark).accent)
            .collect();
        assert_ne!(accents[0], accents[1]);
        assert_ne!(accents[1], accents[2]);
        assert_ne!(
            caffeine_ambient_palette(CaffeineMood::ActiveTimed, dark).colors,
            caffeine_ambient_palette(CaffeineMood::ActiveIndefinite, dark).colors
        );
    }
}

#[test]
fn cloud_resources_are_built_once_per_key() {
    let mut entries: Vec<(u32, u32)> = Vec::new();
    let mut builds = 0;
    for key in [1, 2, 1, 1, 2] {
        let value = atmosphere::cached_or_insert(&mut entries, key, || {
            builds += 1;
            Ok(key * 10)
        })
        .expect("cached value");
        assert_eq!(value, key * 10);
    }
    assert_eq!(builds, 2);
    assert_eq!(entries.len(), 2);
}

#[test]
fn a_failed_build_is_not_cached() {
    let mut entries: Vec<(u32, u32)> = Vec::new();
    let failed =
        atmosphere::cached_or_insert(&mut entries, 1, || Err(windows::core::Error::empty()));
    assert!(failed.is_err());
    assert_eq!(entries, Vec::new());
    assert_eq!(
        atmosphere::cached_or_insert(&mut entries, 1, || Ok(5)).ok(),
        Some(5)
    );
}

#[test]
fn caffeine_island_sky_is_a_static_cached_scene() {
    use crate::widgets::CaffeineMood;
    for mood in [
        CaffeineMood::Off,
        CaffeineMood::ActiveTimed,
        CaffeineMood::ActiveIndefinite,
    ] {
        assert!(!AtmosphereScene::Caffeine { mood }.is_animated());
    }
}

#[test]
fn developer_atmospheres_keep_bespoke_hues_and_legible_ink_in_both_themes() {
    use crate::dock::dynamic_island::{DevAtmosphereKind, developer_ambient_palette};
    use crate::widgets::media_ambient::wcag_contrast_ratio;
    let kinds = [
        DevAtmosphereKind::GitHubActivity { active_today: true },
        DevAtmosphereKind::GitHubActivity {
            active_today: false,
        },
        DevAtmosphereKind::GitHubStars { rising: true },
        DevAtmosphereKind::GitHubStars { rising: false },
        DevAtmosphereKind::GitHubPrIssues { has_open: true },
        DevAtmosphereKind::GitHubPrIssues { has_open: false },
        DevAtmosphereKind::LeetCode { active_today: true },
        DevAtmosphereKind::LeetCode {
            active_today: false,
        },
        DevAtmosphereKind::Linear,
        DevAtmosphereKind::Resend,
        DevAtmosphereKind::Supabase,
    ];
    let over = |(r, g, b): crate::design::Rgb, (br, bg, bb): crate::design::Rgb, alpha: f32| {
        let channel =
            |fg: u8, bg: u8| (f32::from(fg) * alpha + f32::from(bg) * (1.0 - alpha)).round() as u8;
        (channel(r, br), channel(g, bg), channel(b, bb))
    };
    let mut signatures = Vec::new();
    for kind in kinds {
        let scene = SurfaceAtmosphere::Developer(kind);
        for dark in [false, true] {
            let sky = scene.palette(dark);
            // The scene must use its reviewed palette verbatim, not the generic theme nudge.
            let expected = developer_ambient_palette(kind, dark);
            assert_eq!(sky.colors, expected.colors);
            assert_eq!(sky.accent, expected.accent);
            // The header wash composites over the glass base at these alphas; every stop must
            // keep the theme ink at AA even on the brightest stop.
            let alpha = if dark { 0.42 } else { 0.26 };
            let base = SurfaceAtmosphere::glass_base(dark);
            let ink = SurfaceAtmosphere::ink(dark);
            for stop in sky.colors {
                let painted = over(stop, base, alpha);
                assert!(
                    wcag_contrast_ratio(ink, painted) >= 4.5,
                    "{kind:?}, dark={dark}, painted={painted:?}"
                );
            }
            if dark {
                signatures.push(sky.colors[0]);
            }
        }
        // The light family lifts the same hue toward paper instead of inverting it.
        let dark_stop = scene.palette(true).colors[0];
        let light_stop = scene.palette(false).colors[0];
        assert!(light_stop.0 >= dark_stop.0);
        assert!(light_stop.1 >= dark_stop.1);
        assert!(light_stop.2 >= dark_stop.2);
    }
    // Every scene owns a distinct brand wash; a copy-paste palette would collapse these.
    for (index, signature) in signatures.iter().enumerate() {
        assert!(
            !signatures[..index].contains(signature),
            "duplicate developer wash {signature:?}"
        );
    }
}

#[test]
fn developer_atmosphere_activity_state_controls_strength() {
    use crate::dock::dynamic_island::DevAtmosphereKind;
    let active = [
        DevAtmosphereKind::GitHubActivity { active_today: true },
        DevAtmosphereKind::GitHubStars { rising: true },
        DevAtmosphereKind::GitHubPrIssues { has_open: true },
        DevAtmosphereKind::LeetCode { active_today: true },
        DevAtmosphereKind::Linear,
        DevAtmosphereKind::Resend,
        DevAtmosphereKind::Supabase,
    ];
    let idle = [
        DevAtmosphereKind::GitHubActivity {
            active_today: false,
        },
        DevAtmosphereKind::GitHubStars { rising: false },
        DevAtmosphereKind::GitHubPrIssues { has_open: false },
        DevAtmosphereKind::LeetCode {
            active_today: false,
        },
    ];
    for kind in active {
        assert!(kind.is_active(), "{kind:?}");
    }
    for kind in idle {
        assert!(!kind.is_active(), "{kind:?}");
    }
}

#[test]
fn pack56_dev_analytics_widgets_exclude_ai_quota_and_build_compact_and_expanded_specs() {
    let settings = DockSettings::default();
    let mut runtime = crate::widgets::WidgetRuntime::with_settings(&settings);

    for id in [
        "dev_github_notifications",
        "dev_github_activity",
        "dev_github_overview",
        "dev_linear",
        "dev_supabase",
        "dev_resend",
        "dev_leetcode",
        "dev_plausible",
        "dev_datafast",
        "dev_dub",
        "gitstatus",
        "githubactivity",
    ] {
        assert!(
            is_dev_analytics_widget(id),
            "{id} should be recognized as a Pack 5-6 Developer/Analytics widget"
        );
        let pill = runtime.island_chip_spec(id, &settings, true);
        assert!(
            matches!(
                pill,
                crate::dock::dcomp::WidgetChipSpec::IslandDevPill { .. }
            ),
            "{id} should build an IslandDevPill in compact island mode"
        );
        let detail = runtime.island_detail_spec(id, &settings);
        assert_ne!(
            detail.dev.is_some(),
            detail.empty.is_some(),
            "{id} should build a developer body or the shared empty state"
        );
    }

    // Strict exclusion: AI quota widgets must never be treated as Pack 5-6 dev/analytics cards.
    for ai_id in [
        "aiusage_claude",
        "aiusage_codex",
        "aiusage_cursor",
        "aiusage_copilot",
        "aiusage_deepseek",
        "aiusage_ollama",
        "aiusage_kimi",
        "aiusage_openrouter",
        "aiusage_opencode",
    ] {
        assert!(
            !is_dev_analytics_widget(ai_id),
            "{ai_id} must be strictly excluded from Pack 5-6"
        );
        let detail = runtime.island_detail_spec(ai_id, &settings);
        assert!(detail.dev.is_none(), "{ai_id} must not use IslandDevDetail");
    }

    let layout = island_dev_detail_layout(
        440.0,
        MEDIA_EXPANDED_HEADER_DIPS,
        DEV_EXPANDED_HEIGHT_DIPS,
        DETAILS_BOTTOM_WITH_DOTS_DIPS,
        2,
    );
    assert_eq!(layout.buttons.len(), 2);
    assert!(layout.panel.2 - layout.panel.0 > 380.0);
    assert!(layout.panel.3 - layout.panel.1 > 140.0);
}

#[test]
fn contributions_grid_fills_the_card_width() {
    let grid_w = |m: DevHeatmapMetrics| m.cols as f32 * m.cell_w + (m.cols - 1) as f32 * m.col_gap;
    let card = dev_heatmap_metrics(380.0, 118.0, 28);
    assert_eq!((card.cols, card.cell_w, card.cell_h), (28, 10.0, 10.0));
    assert!(card.months);
    assert_eq!(dev_heatmap_metrics(240.0, 118.0, 28).cols, 20);
    // Below 220 DIP the month row goes away, so the cells can grow.
    assert_eq!(dev_heatmap_metrics(150.0, 118.0, 28).cols, 11);
    // A short body drops the month row and keeps the spacing bounded.
    let short = dev_heatmap_metrics(380.0, 78.0, 28);
    assert!(!short.months && short.cell_h < card.cell_h && short.col_gap <= 4.0);
    for body_h in [60.0, 78.0, 118.0] {
        for width in (120..=380).step_by(20) {
            let m = dev_heatmap_metrics(width as f32, body_h, 28);
            assert!(
                (grid_w(m) - width as f32).abs() < 0.05,
                "{width} x {body_h}: {m:?}"
            );
        }
    }
    // A short history is never stretched into wide blocks.
    let sparse = dev_heatmap_metrics(380.0, 118.0, 3);
    assert_eq!((sparse.cols, sparse.cell_w), (3, 11.0));
}

#[test]
fn contributions_months_label_the_first_column_of_each_month() {
    // 20_454 is 2026-01-01, so weekly columns change month at Feb 5, Mar 5 and Apr 2.
    assert_eq!(
        dev_heatmap_month_labels(20_454, 14),
        [(0, 1), (5, 2), (9, 3), (13, 4)]
    );
    // Starting mid-month leaves the first column unlabelled.
    assert_eq!(dev_heatmap_month_labels(20_468, 4), [(3, 2)]);
}

#[test]
fn live_mesh_follows_media_motion_visibility_and_pause_settings() {
    use crate::widgets::media_ambient::{AmbientRenderMode, ambient_blob_positions};
    use crate::widgets::{LiveAmbient, LivePlatform, live_brand_palette};
    let mut settings = DockSettings::default();
    let mut source = LiveAmbient {
        palette: live_brand_palette(LivePlatform::YouTube),
        playing: true,
    };
    let animated = live_ambient_mode(Some(source), &settings, true, true);
    let AmbientRenderMode::Animated { cycle_secs, .. } = animated else {
        panic!("active live widget should animate");
    };
    assert_ne!(
        ambient_blob_positions(0.0, cycle_secs),
        ambient_blob_positions(cycle_secs / 4.0, cycle_secs)
    );
    assert!(!live_ambient_mode(Some(source), &settings, false, true).is_active());
    assert!(!live_ambient_mode(Some(source), &settings, true, false).is_animated());
    source.playing = false;
    assert!(matches!(
        live_ambient_mode(Some(source), &settings, true, true),
        AmbientRenderMode::Static { .. }
    ));
    settings.set_media_pause_animation_when_idle(false);
    assert_eq!(
        live_ambient_mode(Some(source), &settings, true, true),
        animated
    );
    assert!(!live_ambient_mode(None, &settings, true, true).is_active());
    settings.set_media_adaptive_background_enabled(false);
    assert!(!live_ambient_mode(Some(source), &settings, true, true).is_active());
}

#[test]
fn live_pill_and_card_text_pass_aa_over_artwork_and_brand_stops() {
    use crate::widgets::media_ambient::{composite_over, wcag_contrast_ratio};
    use crate::widgets::{LivePlatform, live_brand_palette, live_scrim, live_wash};
    for (platform, brand) in [
        (LivePlatform::Twitch, (0x91, 0x46, 0xff)),
        (LivePlatform::Kick, (0x53, 0xfc, 0x18)),
        (LivePlatform::YouTube, (0xff, 0, 0x33)),
    ] {
        let colors = live_brand_palette(platform).colors;
        assert_eq!(colors[0], brand);
        assert_ne!(colors[0], colors[1]);
        for dark in [false, true] {
            let wash = live_wash(platform, true, dark);
            let (veil, alpha) = live_scrim(dark);
            for stop in colors.into_iter().chain([(0, 0, 0), (255, 255, 255)]) {
                let surface = composite_over(veil, alpha, stop);
                let badge = composite_over(wash.ink, 0.09, surface);
                for ink in [wash.ink, wash.muted] {
                    for bg in [surface, badge] {
                        assert!(
                            wcag_contrast_ratio(ink, bg) >= 4.5,
                            "{platform:?} {ink:?} on {bg:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn kick_ambient_palette_reflects_live_state_and_theme_contrast() {
    use crate::widgets::media_ambient::wcag_contrast_ratio;

    let dark_live = kick_ambient_palette(2, true);
    assert_eq!(
        dark_live.colors,
        [(0x07, 0x1c, 0x10), (0x0f, 0x45, 0x1c), (0x1e, 0x7a, 0x2a)]
    );
    assert_eq!(dark_live.accent, (0x53, 0xfc, 0x18));

    let dark_offline = kick_ambient_palette(0, true);
    assert_eq!(
        dark_offline.colors,
        [(0x13, 0x17, 0x1d), (0x20, 0x27, 0x31), (0x33, 0x3e, 0x4c)]
    );
    assert_eq!(dark_offline.accent, (0x94, 0xa3, 0xb8));

    let light_live = kick_ambient_palette(1, false);
    assert_eq!(
        light_live.colors,
        [(0xec, 0xfd, 0xf5), (0xd1, 0xfa, 0xe5), (0xbb, 0xf7, 0xd0)]
    );
    assert_eq!(light_live.accent, (0x15, 0x80, 0x3d));

    let light_offline = kick_ambient_palette(0, false);
    assert_eq!(
        light_offline.colors,
        [(0xf1, 0xf5, 0xf9), (0xe2, 0xe8, 0xf0), (0xcb, 0xd5, 0xe1)]
    );
    assert_eq!(light_offline.accent, (0x47, 0x55, 0x69));

    for dark in [false, true] {
        let ink = SurfaceAtmosphere::ink(dark);
        let idle = SurfaceAtmosphere::KickLive { live_count: 0 }.palette(dark);
        let live = SurfaceAtmosphere::KickLive { live_count: 2 }.palette(dark);
        assert_ne!(idle.colors, live.colors);
        assert_ne!(idle.accent, live.accent);
        for stop in idle.colors.into_iter().chain(live.colors) {
            assert!(
                wcag_contrast_ratio(ink, stop) >= 4.5,
                "KickLive stop {stop:?} lacks AA contrast against ink {ink:?} (dark={dark})"
            );
        }
    }
}

#[test]
fn island_chips_render_idle_without_hover_or_press_background() {
    let render = include_str!("render.rs");
    assert!(
        !render.contains("WidgetInteraction::Pressed("),
        "Dynamic Island widget chips must not paint a pressed background overlay"
    );
    assert!(
        !render.contains("WidgetInteraction::Hovered("),
        "Dynamic Island widget chips must not paint a hover background overlay"
    );
}

#[test]
fn clock_notes_drawer_keeps_upper_columns_stable_and_fits_inside_panel() {
    let base = island_clock_detail_layout(
        FIXED_WIDTH_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS,
        CLOCK_EXPANDED_HEIGHT_DIPS,
        DETAILS_BOTTOM_WITH_DOTS_DIPS,
    );
    let expanded = island_clock_detail_layout_with_notes(
        FIXED_WIDTH_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS,
        CLOCK_EXPANDED_HEIGHT_DIPS + CLOCK_NOTES_DRAWER_HEIGHT_DIPS,
        DETAILS_BOTTOM_WITH_DOTS_DIPS,
        Some(2),
    );
    let base_c = base.clock.as_ref().expect("base clock layout");
    let exp_c = expanded.clock.as_ref().expect("expanded clock layout");
    assert_eq!(base_c.time_rect, exp_c.time_rect);
    assert_eq!(base_c.cal_grid, exp_c.cal_grid);
    assert!(base_c.notes_drawer.is_none());

    let drawer = exp_c.notes_drawer.as_ref().expect("notes drawer layout");
    assert!(drawer.divider_y > exp_c.cal_grid.3);
    assert!(drawer.heading_rect.1 >= drawer.divider_y);
    assert!(drawer.close_btn.0 >= drawer.heading_rect.2);
    assert_eq!(drawer.note_chips.len(), 2);
    assert!(drawer.input_rect.3 <= expanded.panel.3);
    assert!(drawer.add_btn.0 >= drawer.input_rect.2);
    assert!(drawer.add_btn.2 <= expanded.panel.2);

    // Clicking inside the calendar grid resolves an in-month day (1..=31).
    let (gl, gt, gr, gb) = exp_c.cal_grid;
    let mid_day = hit_clock_calendar_day(
        exp_c.cal_grid,
        widgets::telemetry::CalendarGridInfo::new(2026, 12, 1),
        false,
        (gl + gr) * 0.5,
        (gt + gb) * 0.5,
    );
    assert!(mid_day.is_some_and(|d| (1..=31).contains(&d)));
    assert_eq!(
        hit_clock_calendar_day(
            exp_c.cal_grid,
            widgets::telemetry::CalendarGridInfo::new(2026, 12, 1),
            false,
            gl - 4.0,
            gt
        ),
        None
    );
}

#[test]
fn maximized_clock_centres_calendar_and_keeps_hit_bounds_in_its_grid() {
    let inset = DETAILS_BOTTOM_WITH_DOTS_DIPS;
    for height in [CLOCK_EXPANDED_HEIGHT_DIPS, 360.0, 500.0, 900.0] {
        let base =
            island_clock_detail_layout(FIXED_WIDTH_DIPS, MEDIA_EXPANDED_HEADER_DIPS, height, inset);
        let with_notes = island_clock_detail_layout_with_notes(
            FIXED_WIDTH_DIPS,
            MEDIA_EXPANDED_HEADER_DIPS,
            height + CLOCK_NOTES_DRAWER_HEIGHT_DIPS,
            inset,
            Some(1),
        );
        let clock = base.clock.as_ref().expect("clock layout");
        let drawer_clock = with_notes.clock.as_ref().expect("clock with notes");
        assert_eq!(clock.cal_grid, drawer_clock.cal_grid);
        assert_eq!(clock.cal_header, drawer_clock.cal_header);
        let grid_height = clock.cal_grid.3 - clock.cal_grid.1;
        assert!(grid_height <= 168.0);
        let top_space = clock.cal_header.1 - 4.0 - (base.panel.1 + 4.0);
        let bottom_space = base.panel.3 - 6.0 - 2.0 - clock.cal_grid.3;
        assert!((top_space - bottom_space).abs() < 0.01);
        let month = widgets::telemetry::CalendarGridInfo::new(2026, 12, 1);
        for rtl in [false, true] {
            let rect = clock_calendar_day_rect(clock.cal_grid, month, 12, rtl).expect("day");
            assert_eq!(
                hit_clock_calendar_day(
                    clock.cal_grid,
                    month,
                    rtl,
                    (rect.0 + rect.2) * 0.5,
                    (rect.1 + rect.3) * 0.5,
                ),
                Some(12)
            );
            assert_eq!(
                hit_clock_calendar_day(
                    clock.cal_grid,
                    month,
                    rtl,
                    clock.cal_grid.0 + 1.0,
                    clock.cal_grid.3 + 1.0,
                ),
                None
            );
        }
    }
}

#[test]
fn quote_list_scrolls_last_row_into_view_above_fixed_actions() {
    for width in [240.0, 420.0] {
        let first = island_quote_layout(width, 344.0, 16.0, 10, 1, 0.0);
        let (viewport, max_scroll) = first.quote_viewport.expect("quote viewport");
        assert_eq!(first.rows[0].1, viewport.1);
        assert!(max_scroll > 0.0);
        let last = island_quote_layout(width, 344.0, 16.0, 10, 1, max_scroll + 48.0);
        assert_eq!(last.rows[9].3, viewport.3);
        assert_eq!(first.buttons, last.buttons);
        assert!(viewport.3 < last.buttons[0].1);
        assert_eq!(
            island_quote_layout(width, 344.0, 16.0, 1, 0, 100.0)
                .quote_viewport
                .expect("quote viewport")
                .1,
            0.0
        );
    }
}

#[test]
fn live_card_layout_stacks_a_16_9_preview_above_the_channel_timeline_and_link() {
    let inset = island_geo::DETAILS_PADDING_BOTTOM_DIPS;
    let total = island_live_expanded_height(FIXED_WIDTH_DIPS, inset);
    let layout = island_live_detail_layout(
        FIXED_WIDTH_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS,
        total,
        inset,
        true,
        1,
    );
    let live = layout.live.as_ref().expect("live layout");
    let inside = |r: DipRect| {
        r.0 >= layout.panel.0
            && r.2 <= layout.panel.2
            && r.1 >= layout.panel.1
            && r.3 <= layout.panel.3
    };

    let (tw, th) = (
        live.thumbnail.2 - live.thumbnail.0,
        live.thumbnail.3 - live.thumbnail.1,
    );
    assert!((tw / th - 16.0 / 9.0).abs() < 1e-3, "preview is {tw}x{th}");
    // Avatar is a square directly left of the channel name, meta on the right.
    let avatar = live.avatar;
    assert!(((avatar.2 - avatar.0) - (avatar.3 - avatar.1)).abs() < 1e-3);
    assert!(avatar.2 < live.channel.0 && live.channel.2 <= live.meta.0);
    // Vertical order: preview, channel row, title, bar, times, footer.
    assert!(live.thumbnail.3 < avatar.1);
    assert!(avatar.3 <= live.title.1);
    assert!(live.title.3 <= live.progress_bar.1);
    assert!(live.progress_bar.3 <= live.elapsed_label.1);
    assert!(live.elapsed_label.3 <= live.eyebrow.1);
    // The link is the only control and shares the footer row with the eyebrow.
    assert_eq!(layout.buttons.len(), 1);
    let link = layout.buttons[0];
    assert!((link.1 - live.eyebrow.1).abs() < 1e-3 && link.0 > live.eyebrow.2);
    for rect in [
        live.thumbnail,
        avatar,
        live.channel,
        live.meta,
        live.title,
        live.progress_bar,
        live.eyebrow,
        link,
    ] {
        assert!(inside(rect), "{rect:?} escapes {:?}", layout.panel);
    }
    // The expanded height fits the stack exactly (12 DIP panel padding below the footer).
    assert!((layout.panel.3 - link.3 - 12.0).abs() < 1e-3);
}

#[test]
fn live_card_layout_caps_wide_previews_and_lays_out_setup_actions() {
    let inset = DETAILS_BOTTOM_WITH_DOTS_DIPS;
    let wide = 760.0;
    let total = island_live_expanded_height(wide, inset);
    let layout =
        island_live_detail_layout(wide, MEDIA_EXPANDED_HEADER_DIPS, total, inset, false, 2);
    let live = layout.live.as_ref().expect("live layout");
    let th = live.thumbnail.3 - live.thumbnail.1;
    assert!(th <= 220.0 + 1e-3);
    // A capped preview is centered in the card.
    let left_gap = live.thumbnail.0 - layout.panel.0;
    let right_gap = layout.panel.2 - live.thumbnail.2;
    assert!((left_gap - right_gap).abs() < 1e-3);
    // Without a link, the setup actions own the footer row.
    assert_eq!(layout.buttons.len(), 2);
    assert!(layout.buttons[0].2 < layout.buttons[1].0);
    assert!(total < island_live_expanded_height(wide, inset + 10.0));
    // Non-finite widths fall back to the fixed island width.
    assert_eq!(
        island_live_expanded_height(f32::NAN, inset),
        island_live_expanded_height(FIXED_WIDTH_DIPS, inset)
    );
}

mod productivity {
    use super::*;
    use crate::widgets::island_productivity::{
        AWAKE_ISLAND_PRESETS, AwakePreset, ClipLine, FlipCity, NoteLine, ProductivityChip,
        ProductivityDetail, expanded_height,
    };

    fn note(text: &str) -> NoteLine {
        NoteLine {
            text: text.to_owned(),
            meta: String::new(),
        }
    }

    fn details() -> Vec<(&'static str, ProductivityDetail)> {
        let city = FlipCity {
            hours: "14".to_owned(),
            minutes: "12".to_owned(),
            name: "Tokyo".to_owned(),
            offset: "+6".to_owned(),
        };
        vec![
            (
                "worldclock",
                ProductivityDetail::WorldClock {
                    date: String::new(),
                    cities: vec![city; 3],
                },
            ),
            (
                "stickynotes",
                ProductivityDetail::Notes {
                    notes: vec![note("a"), note("b"), note("c")],
                    empty: String::new(),
                    placeholder: String::new(),
                    submit: String::new(),
                },
            ),
            (
                "clipboardhistory",
                ProductivityDetail::Clipboard {
                    clips: vec![
                        ClipLine {
                            text: "git status".to_owned(),
                            mono: true,
                            copied: false,
                        };
                        4
                    ],
                    empty: String::new(),
                    copied_label: String::new(),
                },
            ),
            (
                "awake",
                ProductivityDetail::Awake {
                    countdown: "00:42:18".to_owned(),
                    active: true,
                    ends: String::new(),
                    presets: AWAKE_ISLAND_PRESETS
                        .iter()
                        .map(|&minutes| AwakePreset {
                            minutes,
                            label: String::new(),
                            selected: minutes == 60,
                        })
                        .collect(),
                    keep_display_label: String::new(),
                    keep_display: false,
                },
            ),
        ]
    }

    fn inside(outer: DipRect, inner: DipRect) -> bool {
        inner.0 >= outer.0 - 2.5
            && inner.1 >= outer.1
            && inner.2 <= outer.2 + 2.5
            && inner.3 <= outer.3
    }

    #[test]
    fn clock_card_keeps_its_fixed_heights() {
        for inset in [
            island_geo::DETAILS_PADDING_BOTTOM_DIPS,
            DETAILS_BOTTOM_WITH_DOTS_DIPS,
        ] {
            let height =
                |drawer| expanded_detail_height(Some("clock"), FIXED_WIDTH_DIPS, inset, drawer);
            assert_eq!(height(false), CLOCK_EXPANDED_HEIGHT_DIPS);
            assert_eq!(
                height(true),
                CLOCK_EXPANDED_HEIGHT_DIPS + CLOCK_NOTES_DRAWER_HEIGHT_DIPS
            );
        }
        assert!(!card_kit::may_be_measured("clock"));
    }

    #[test]
    fn every_card_fits_its_island_and_lists_all_items() {
        for (id, detail) in details() {
            for inset in [
                island_geo::DETAILS_PADDING_BOTTOM_DIPS,
                DETAILS_BOTTOM_WITH_DOTS_DIPS,
            ] {
                let height = expanded_detail_height(Some(id), FIXED_WIDTH_DIPS, inset, false);
                let layout = island_productivity_layout(FIXED_WIDTH_DIPS, height, inset, &detail);
                assert_eq!(layout.buttons.len(), detail.targets().len(), "{id}");
                for rect in layout.rows.iter().chain(&layout.buttons) {
                    assert!(
                        inside(layout.panel, *rect),
                        "{id}: {rect:?} outside {:?}",
                        layout.panel
                    );
                }
                let listed = match &detail {
                    ProductivityDetail::WorldClock { cities, .. } => cities.len(),
                    ProductivityDetail::Notes { notes, .. } => notes.len(),
                    ProductivityDetail::Clipboard { clips, .. } => clips.len(),
                    ProductivityDetail::Awake { .. } => 4,
                };
                assert_eq!(layout.rows.len(), listed, "{id} at inset {inset}");
            }
        }
    }

    #[test]
    fn note_rows_stay_above_the_compose_field() {
        let (_, detail) = details().remove(1);
        let layout = island_productivity_layout(FIXED_WIDTH_DIPS, 284.0, 20.0, &detail);
        let compose = *layout.buttons.last().expect("compose field");
        for row in &layout.rows {
            assert!(row.3 <= compose.1 - 8.0, "{row:?} overlaps {compose:?}");
        }
    }

    #[test]
    fn awake_pills_split_the_duration_track_evenly() {
        let (_, detail) = details().remove(3);
        let layout = island_productivity_layout(FIXED_WIDTH_DIPS, 212.0, 12.0, &detail);
        let track = layout.rows[2];
        let pills = &layout.buttons[1..=AWAKE_ISLAND_PRESETS.len()];
        let width = pills[0].2 - pills[0].0;
        for pair in pills.windows(2) {
            assert!(pair[0].2 < pair[1].0, "pills overlap");
            assert!(((pair[1].2 - pair[1].0) - width).abs() < 0.01);
        }
        assert!(pills.iter().all(|pill| inside(track, *pill)));
        // The main switch sits beside the countdown, the display row spans the card.
        assert!(layout.buttons[0].0 >= layout.rows[0].2);
        assert_eq!(layout.buttons.last(), layout.rows.get(3));
    }

    #[test]
    fn only_a_running_timed_session_needs_the_second_tick() {
        let settings = DockSettings::default();
        let awake = |countdown: &str, mood| {
            WidgetChipSpec::IslandProductivity(ProductivityChip::Awake {
                countdown: countdown.to_owned(),
                mood,
            })
        };
        assert!(chip_is_time_sensitive(
            &awake("00:42:18", crate::widgets::CaffeineMood::ActiveTimed),
            &settings
        ));
        assert!(!chip_is_time_sensitive(
            &awake("\u{221E}", crate::widgets::CaffeineMood::ActiveIndefinite),
            &settings
        ));
        assert!(!chip_is_time_sensitive(
            &awake("01:00:00", crate::widgets::CaffeineMood::Off),
            &settings
        ));
    }
}

#[test]
fn signed_out_email_layout_survives_narrow_cards() {
    use crate::dock::dcomp::{IslandEmailDetail, IslandPack7Detail};
    let detail = IslandPack7Detail::Email(IslandEmailDetail {
        provider: crate::widgets::telemetry::EmailProvider::Outlook,
        provider_name: "Outlook".to_owned(),
        address: String::new(),
        unread_count: None,
        signed_out: true,
        setup_title: "Not connected".to_owned(),
        setup_message: "Connect an account".to_owned(),
        setup_button: "Set up the account connection".to_owned(),
        rows: Vec::new(),
        folder_label: String::new(),
        open_inbox_label: String::new(),
        refresh_label: String::new(),
    });
    for width in [
        200.0, 217.9, 218.0, 190.0, 160.0, 120.0, 40.0, 0.0, 300.0, 430.0,
    ] {
        let layout = island_pack7_detail_layout(
            width,
            MEDIA_EXPANDED_HEADER_DIPS,
            EXPANDED_HEIGHT_DIPS,
            DETAILS_BOTTOM_WITH_DOTS_DIPS,
            &detail,
        );
        let button = layout.buttons[0];
        assert!(
            button.2 > button.0 && button.3 > button.1,
            "{width}: {button:?}"
        );
        assert!(
            button.0 >= layout.panel.0 && button.2 <= layout.panel.2,
            "{width}: {button:?} leaves {:?}",
            layout.panel
        );
    }
}

#[test]
fn converter_result_stays_inside_the_card_at_every_width() {
    for width in [180.0, 200.0, 240.0, 284.0, 420.0, 760.0] {
        // Dock card: amount and unit only. Island card: plus the full-flyout button.
        for open_full in [false, true] {
            let (layout, _) = card_kit::quote_card_layout(
                width,
                16.0,
                2,
                card_kit::CURRENCY_ROW_H,
                Some(("1000", "USD")),
                open_full,
                0.0,
            );
            let (viewport, _) = layout.quote_viewport.expect("quote viewport");
            let result = converter_result_rect(&layout).expect("room for the result");
            assert!(result.2 - result.0 >= 24.0, "{width}: {result:?}");
            assert!(result.0 >= layout.buttons[1].2 && result.2 <= viewport.2);
            assert!(layout.buttons[0].2 < layout.buttons[1].0);
            if width >= 320.0 {
                let unit_w = layout.buttons[1].2 - layout.buttons[1].0;
                assert!(
                    unit_w >= 72.0,
                    "{width}: unit button too narrow ({unit_w}) for 3-letter currency code + caret"
                );
            }
        }
    }
}

#[test]
fn island_media_clicks_hit_the_button_that_is_drawn() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
    };
    let commands = [
        VK_MEDIA_PREV_TRACK,
        VK_MEDIA_PLAY_PAUSE,
        VK_MEDIA_NEXT_TRACK,
    ];
    for (width, height) in [(200.0, 30.0), (240.0, 38.0), (360.0, 44.0)] {
        let spans = crate::widgets::media_chip_controls(width, height, true).buttons;
        for (zone, (span, command)) in spans.into_iter().zip(commands).enumerate() {
            assert!(span.0 < span.1 && span.1 <= width);
            for x in [span.0 + 0.5, (span.0 + span.1) * 0.5, span.1 - 0.5] {
                assert_eq!(
                    chip_sub_zone("media", x, width, height),
                    Some(zone as u8),
                    "x={x} of {width}"
                );
                assert_eq!(
                    island_media_chip_command(x, width, height, true),
                    Some(command)
                );
            }
        }
        // Artwork and title expand the page instead of sending a media key.
        assert_eq!(
            island_media_chip_command(spans[0].0 - 1.0, width, height, true),
            None
        );
        assert_eq!(island_media_chip_command(10.0, width, height, false), None);
    }
}

fn detail_inputs(settings: &DockSettings, day: Option<(i32, u32, u32)>) -> DetailInputs<'_> {
    DetailInputs {
        settings,
        is_dark: true,
        width_dips: FIXED_WIDTH_DIPS,
        height_dips: 320.0,
        maximized_progress: 0.0,
        header_height_dips: MEDIA_EXPANDED_HEADER_DIPS,
        bottom_inset: 16.0,
        scroll_offset: 0.0,
        notch_stats: false,
        allow_open_full: false,
        copied_clip: None,
        media_scrub_ratio: None,
        hovered_media_bar: false,
        clock: ClockDetailInputs {
            selected_day: day,
            note_draft: "",
            note_input_focused: false,
            hovered_day: None,
            focused_day: None,
            hovered_drawer_target: None,
        },
    }
}

#[test]
fn weather_cache_key_follows_the_forecast() {
    let settings = DockSettings::default();
    let mut runtime = WidgetRuntime::default();
    {
        let mut cache = runtime.weather.lock().expect("weather cache");
        cache.temp_c = "20".to_owned();
        cache.temp_c_val = Some(20.0);
        cache.forecast_days = ["Mon", "Tue", "Wed"]
            .map(|day| (day.to_owned(), "Clear".to_owned(), "25/15".to_owned()))
            .to_vec();
        cache.forecast_hi_lo_c = vec![(Some(25.0), Some(15.0)); 3];
    }
    let mut model = build_detail_model(&mut runtime, "weather", &detail_inputs(&settings, None));
    let key = |model: &DetailModel| {
        let mut out = String::new();
        model.write_cache_key(&mut out, "weather", 1.0, true, false, None, None, None);
        out
    };
    let mut seen = vec![key(&model)];
    assert_eq!(seen[0], key(&model));
    type Change = fn(&mut crate::dock::dcomp::IslandWeatherForecastRow);
    let changes: [Change; 6] = [
        |row| row.day.push('!'),
        |row| row.kind = crate::widgets::WeatherKind::Snow,
        |row| row.low_text.push('1'),
        |row| row.high_text.push('1'),
        |row| row.bar_start += 0.1,
        |row| row.bar_end += 0.1,
    ];
    for change in changes {
        let weather = model.weather.as_mut().expect("weather detail");
        change(weather.forecast.last_mut().expect("forecast row"));
        let next = key(&model);
        assert!(!seen.contains(&next), "stale key {next}");
        seen.push(next);
    }
}

#[test]
fn detail_cache_key_reuses_the_caller_buffer() {
    let settings = DockSettings::default();
    let mut runtime = WidgetRuntime::default();
    let model = build_detail_model(&mut runtime, "weather", &detail_inputs(&settings, None));
    let write = |out: &mut String| {
        model.write_cache_key(out, "weather", 1.0, true, false, None, None, None);
    };
    let mut out = String::new();
    write(&mut out);
    assert_ne!(out, "");
    let expected = out.clone();
    // Stale trailing content from a previous, longer key must be cleared.
    out.push_str("|stale trailing content");
    let capacity = out.capacity();
    write(&mut out);
    assert_eq!(out, expected);
    assert_eq!(out.capacity(), capacity, "the second key reused the buffer");
}

#[test]
fn clock_focus_invalidates_the_render_cache_independently_of_hover() {
    let settings = DockSettings::default();
    let mut runtime = WidgetRuntime::default();
    let mut model = build_detail_model(&mut runtime, "clock", &detail_inputs(&settings, None));
    let mut key = String::new();
    model.write_cache_key(&mut key, "clock", 1.0, true, false, None, None, None);
    let resting = key.clone();
    model.clock.as_mut().expect("clock detail").focused_day = Some(12);
    model.write_cache_key(&mut key, "clock", 1.0, true, false, None, None, None);
    assert_ne!(key, resting);
    let focused = key.clone();
    let clock = model.clock.as_mut().expect("clock detail");
    clock.focused_day = None;
    clock.hovered_day = Some(12);
    model.write_cache_key(&mut key, "clock", 1.0, true, false, None, None, None);
    assert_ne!(key, focused);
}

#[test]
fn day_drawer_shows_the_newest_notes_and_says_when_more_exist() {
    let path = std::env::temp_dir().join(format!(
        "opentaskbar-day-drawer-{}.json",
        std::process::id()
    ));
    let settings = DockSettings::default();
    let mut runtime = WidgetRuntime::default();
    runtime.reminders = widgets::reminders::ReminderService::with_path(path.clone());
    let day = (2026, 12, 12);
    for index in 1..=3 {
        runtime
            .reminders
            .add_note(day, &format!("note {index}"))
            .expect("save notes")
            .expect("valid note");
    }
    let drawer = |runtime: &mut WidgetRuntime| {
        let model = build_detail_model(runtime, "clock", &detail_inputs(&settings, Some(day)));
        let clock = model.clock.expect("clock detail");
        let texts: Vec<_> = clock
            .selected_day_notes
            .iter()
            .map(|note| note.text.clone())
            .collect();
        (clock.selected_day_heading, texts)
    };
    let (heading, texts) = drawer(&mut runtime);
    assert_eq!(texts, ["note 3", "note 2", "note 1"]);
    assert!(!heading.contains("3/"));

    runtime
        .reminders
        .add_note(day, "note 4")
        .expect("save notes")
        .expect("valid note");
    let (heading, texts) = drawer(&mut runtime);
    assert_eq!(texts, ["note 4", "note 3", "note 2"]);
    assert!(heading.ends_with("3/4"), "{heading}");
    let _ = std::fs::remove_file(path);
}

// Relocated from the settings suite (exercises dock-side island
// resolution; the settings crate cannot depend on dock internals).
#[test]
fn per_monitor_dynamic_island_toggle_preserves_widget_placements_and_orders() {
    use std::collections::HashSet;

    use crate::dock::dynamic_island::{
        is_dynamic_island_active_on_monitor, is_widget_visible_on_dock,
        resolve_dynamic_island_displays, resolve_island_target_monitor,
    };
    use opentaskbar_core::settings::DYNAMIC_ISLAND_ALL_DISPLAYS;
    use opentaskbar_platform::monitors::MonitorInfo;

    let m1 = MonitorInfo {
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
    let m2 = MonitorInfo {
        handle: 2,
        device_name: r"\\.\DISPLAY2".to_owned(),
        stable_id: None,
        left: 1920,
        top: 0,
        right: 3840,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: false,
    };
    let monitors = vec![m1.clone(), m2.clone()];

    // Enabling DISPLAY2 explicitly with empty widget assignments must NOT remove
    // DISPLAY1's automatic main-display fallback.
    let mut empty_widgets_settings = DockSettings {
        dynamic_island_enable: true,
        show_on_all_monitors: false,
        ..Default::default()
    };
    empty_widgets_settings.set_dynamic_island_display_enabled(&m2.device_name, true);
    let resolved = resolve_dynamic_island_displays(&monitors, &empty_widgets_settings, &[]);
    assert_eq!(resolved.len(), 2);
    assert_eq!(resolved[0].0.device_name, m1.device_name);
    assert_eq!(resolved[1].0.device_name, m2.device_name);

    // Clearing DISPLAY2's override returns to automatic (main display only).
    empty_widgets_settings.clear_dynamic_island_display_override(&m2.device_name);
    assert_eq!(
        empty_widgets_settings.dynamic_island_display_override(&m2.device_name),
        None
    );
    let auto_only = resolve_dynamic_island_displays(&monitors, &empty_widgets_settings, &[]);
    assert_eq!(auto_only.len(), 1);
    assert_eq!(auto_only[0].0.device_name, m1.device_name);

    // With "" (all displays), both monitors host Dynamic Island.
    let mut settings = DockSettings {
        dynamic_island_enable: true,
        show_on_all_monitors: false,
        ..Default::default()
    };
    settings.set_widget_enabled("clock", true);
    settings.dynamic_island_widget_orders.insert(
        "DISPLAY2".to_owned(),
        vec!["clock".to_owned(), "weather".to_owned()],
    );
    assert!(opentaskbar_settings::apply_widget_island_placement(
        &mut settings,
        "clock",
        Some(DYNAMIC_ISLAND_ALL_DISPLAYS)
    ));
    let active = resolve_dynamic_island_displays(&monitors, &settings, &["clock".to_owned()]);
    assert_eq!(active.len(), 2);

    // Disabling Dynamic Island on DISPLAY2 removes DISPLAY2's island WITHOUT deleting "" placement or widget order.
    settings.set_dynamic_island_display_enabled(&m2.device_name, false);
    assert_eq!(settings.validate(), [] as [&str; 0]);
    assert!(is_dynamic_island_active_on_monitor(
        &monitors,
        &settings,
        &m1.device_name
    ));
    assert!(!is_dynamic_island_active_on_monitor(
        &monitors,
        &settings,
        &m2.device_name
    ));
    assert_eq!(
        settings
            .dynamic_island_placements
            .get(&opentaskbar_core::settings::canonical_widget_setting_id(
                "clock"
            ))
            .map(String::as_str),
        Some(DYNAMIC_ISLAND_ALL_DISPLAYS)
    );
    assert_eq!(
        settings.dynamic_island_widget_orders.get("DISPLAY2"),
        Some(&vec!["clock".to_owned(), "weather".to_owned()])
    );

    // A legacy custom position pointing at disabled DISPLAY2 must NOT move DISPLAY1's island there.
    settings.set_dynamic_island_custom_position(
        &m1.device_name.to_ascii_lowercase(),
        &m2.device_name,
        24.0,
        0.0,
    );
    let claimed: HashSet<String> = [m1.device_name.to_ascii_lowercase()].into_iter().collect();
    let target = resolve_island_target_monitor(
        &m1.device_name.to_ascii_lowercase(),
        m1.clone(),
        &monitors,
        &settings,
        &claimed,
    );
    assert_eq!(target.device_name, m1.device_name);

    // A legacy custom position pointing at an already-claimed monitor must NOT duplicate islands.
    settings.set_dynamic_island_display_enabled(&m2.device_name, true);
    let both_claimed: HashSet<String> = [
        m1.device_name.to_ascii_lowercase(),
        m2.device_name.to_ascii_lowercase(),
    ]
    .into_iter()
    .collect();
    let target_no_dup = resolve_island_target_monitor(
        &m1.device_name.to_ascii_lowercase(),
        m1.clone(),
        &monitors,
        &settings,
        &both_claimed,
    );
    assert_eq!(target_no_dup.device_name, m1.device_name);

    // Focus Mode filters out non-focus widgets while keeping main fallback island intact.
    settings.focus_mode = true;
    settings.set_dynamic_island_show_focus_widgets(false);
    settings.set_dynamic_island_display_enabled(&m2.device_name, false);
    assert!(is_dynamic_island_active_on_monitor(
        &monitors,
        &settings,
        &m1.device_name
    ));
    assert!(!is_dynamic_island_active_on_monitor(
        &monitors,
        &settings,
        &m2.device_name
    ));

    // Disabling DISPLAY1 as well leaves clock visible on the dock so it never vanishes.
    settings.focus_mode = false;
    settings.set_dynamic_island_display_enabled(&m1.device_name, false);
    assert!(is_widget_visible_on_dock(&settings, "clock", &monitors, ""));

    // Round-trip serialization preserves per-display overrides.
    settings.set_dynamic_island_display_enabled(&m2.device_name, true);
    let json = serde_json::to_string(&settings).unwrap();
    let roundtrip: DockSettings = serde_json::from_str(&json).unwrap();
    assert_eq!(
        roundtrip.dynamic_island_display_override(&m2.device_name),
        Some(true)
    );
    assert_eq!(
        roundtrip.dynamic_island_display_override(&m1.device_name),
        Some(false)
    );
}

#[test]
fn github_three_column_layout_and_empty_column_geometry() {
    use crate::widgets::IslandGitHubColumn;
    use crate::widgets::telemetry::GitHubItemSummary;

    let item = |n: u32| GitHubItemSummary {
        number: n,
        title: format!("Item {n}"),
        html_url: format!("https://github.com/alztrk/opentaskbar/pull/{n}"),
    };
    let columns = vec![
        IslandGitHubColumn {
            label: "Pull requests".to_owned(),
            count: 5,
            items: (1..=5).map(item).collect(),
        },
        IslandGitHubColumn {
            label: "Issues".to_owned(),
            count: 0,
            items: Vec::new(),
        },
        IslandGitHubColumn {
            label: "Reviews".to_owned(),
            count: 2,
            items: vec![item(10), item(11)],
        },
    ];

    let (layout, height) = island_github_columns_layout(
        FIXED_WIDTH_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS,
        island_geo::DETAILS_PADDING_BOTTOM_DIPS,
        &columns,
        "Refresh",
        None,
    );
    assert!(
        (228.0..=276.0).contains(&height),
        "expected dynamic height in 228..=276 DIP, got {height}"
    );
    // buttons[0] = Refresh, followed by 5 + 0 + 2 = 7 clickable item rows.
    assert_eq!(layout.buttons.len(), 8);
    let refresh = layout.buttons[0];
    assert!((refresh.3 - refresh.1 - GITHUB_COLUMNS_BUTTON_HEIGHT_DIPS).abs() < 0.01);
    assert!(refresh.2 - refresh.0 >= 74.0 && refresh.2 - refresh.0 <= 168.0);

    let geo = island_github_columns_geometry(layout.panel, refresh.1, &columns);
    assert_eq!(geo.columns.len(), 3);
    // Columns are equal width with 8 DIP gaps and sit above the footer button.
    let w0 = geo.columns[0].box_rect.2 - geo.columns[0].box_rect.0;
    let w1 = geo.columns[1].box_rect.2 - geo.columns[1].box_rect.0;
    let w2 = geo.columns[2].box_rect.2 - geo.columns[2].box_rect.0;
    assert!((w0 - w1).abs() < 0.5 && (w1 - w2).abs() < 0.5);
    assert!(
        (geo.columns[1].box_rect.0 - geo.columns[0].box_rect.2 - GITHUB_COLUMNS_GAP_DIPS).abs()
            < 0.5
    );
    assert!(geo.columns[0].box_rect.3 <= refresh.1);
    // Middle column is empty: 0 clickable item rects, valid empty label rect inside box.
    assert_eq!(geo.columns[1].item_rects, Vec::new());
    assert!(geo.columns[1].empty_rect.1 >= geo.columns[1].header_rect.3);
    assert!(geo.columns[1].empty_rect.3 <= geo.columns[1].box_rect.3);
    // Item hit rects in layout.buttons match column item rects verbatim.
    assert_eq!(&layout.buttons[1..6], geo.columns[0].item_rects.as_slice());
    assert_eq!(&layout.buttons[6..8], geo.columns[2].item_rects.as_slice());

    // All-empty state stays compact at 228 DIP with 1 button (Refresh).
    let empty_cols: Vec<IslandGitHubColumn> = columns
        .iter()
        .map(|c| IslandGitHubColumn {
            label: c.label.clone(),
            count: 0,
            items: Vec::new(),
        })
        .collect();
    let (empty_layout, empty_h) = island_github_columns_layout(
        FIXED_WIDTH_DIPS,
        MEDIA_EXPANDED_HEADER_DIPS,
        island_geo::DETAILS_PADDING_BOTTOM_DIPS,
        &empty_cols,
        "Refresh",
        None,
    );
    assert_eq!(empty_layout.buttons.len(), 1);
    assert!((empty_h - 228.0).abs() < 0.5, "empty height: {empty_h}");
}

#[test]
fn detail_layout_uses_30_dip_action_buttons_capped_at_168_dips() {
    let layout = island_detail_layout(
        FIXED_WIDTH_DIPS,
        COMPACT_HEIGHT_DIPS,
        EXPANDED_HEIGHT_DIPS,
        2,
        1,
    );
    assert_eq!(layout.buttons.len(), 1);
    let btn = layout.buttons[0];
    assert!((btn.3 - btn.1 - 30.0).abs() < 0.01, "btn={btn:?}");
    assert!((btn.2 - btn.0 - 168.0).abs() < 0.01, "btn={btn:?}");
}

mod suspension_state {
    use super::super::suspension::{TimedState, discard_suspended_overlays};
    use super::*;

    struct Fields {
        fast_tick: bool,
        waveform_timer: bool,
        atmosphere_timer: bool,
        hide_last_tick: Option<Instant>,
        slide_anim: Option<SlideAnim>,
        slide_offset_px: f32,
        entrance: Option<Instant>,
        detail_transition: Option<(Instant, i32)>,
        morph_anim: Option<(Instant, bool)>,
    }

    impl Fields {
        fn resting() -> Self {
            Self {
                fast_tick: false,
                waveform_timer: false,
                atmosphere_timer: false,
                hide_last_tick: None,
                slide_anim: None,
                slide_offset_px: 0.0,
                entrance: None,
                detail_transition: None,
                morph_anim: None,
            }
        }

        fn settle(&mut self) -> bool {
            TimedState {
                fast_tick: &mut self.fast_tick,
                waveform_timer: &mut self.waveform_timer,
                atmosphere_timer: &mut self.atmosphere_timer,
                hide_last_tick: &mut self.hide_last_tick,
                slide_anim: &mut self.slide_anim,
                slide_offset_px: &mut self.slide_offset_px,
                entrance: &mut self.entrance,
                detail_transition: &mut self.detail_transition,
                morph_anim: &mut self.morph_anim,
            }
            .settle()
        }
    }

    #[test]
    fn timer_flags_left_by_killed_timers_are_cleared() {
        let mut fields = Fields {
            fast_tick: true,
            waveform_timer: true,
            atmosphere_timer: true,
            hide_last_tick: Some(Instant::now()),
            ..Fields::resting()
        };
        assert!(!fields.settle());
        assert!(!fields.fast_tick && !fields.waveform_timer && !fields.atmosphere_timer);
        assert!(fields.hide_last_tick.is_none());
    }

    #[test]
    fn a_slide_lands_on_its_target() {
        let mut fields = Fields {
            slide_anim: Some(SlideAnim {
                from_px: 10.0,
                to_px: 240.0,
                start: Instant::now(),
            }),
            slide_offset_px: 37.0,
            ..Fields::resting()
        };
        assert!(!fields.settle());
        assert!(fields.slide_anim.is_none());
        assert!((fields.slide_offset_px - 240.0).abs() < f32::EPSILON);
    }

    #[test]
    fn an_entrance_on_its_first_frame_is_finished() {
        let mut fields = Fields {
            entrance: Some(Instant::now()),
            ..Fields::resting()
        };
        assert!(!fields.settle());
        assert!(fields.entrance.is_none());
    }

    #[test]
    fn an_interrupted_morph_or_detail_asks_for_an_identity_transform() {
        let mut morph = Fields {
            morph_anim: Some((Instant::now(), true)),
            ..Fields::resting()
        };
        assert!(morph.settle());
        assert!(morph.morph_anim.is_none());

        let mut detail = Fields {
            detail_transition: Some((Instant::now(), -1)),
            ..Fields::resting()
        };
        assert!(detail.settle());
        assert!(detail.detail_transition.is_none());

        let mut both = Fields {
            morph_anim: Some((Instant::now(), false)),
            detail_transition: Some((Instant::now(), 1)),
            ..Fields::resting()
        };
        assert!(both.settle());
        assert!(both.morph_anim.is_none() && both.detail_transition.is_none());
        assert!(!both.settle(), "settling twice changes nothing");
    }

    fn notification(prayer_reminder: bool, timestamp_unix: u64) -> IslandOverlay {
        IslandOverlay::Notification(
            opentaskbar_platform::notification_listener::IslandNotification {
                prayer_reminder,
                id: timestamp_unix,
                app_name: "App".to_owned(),
                title: "Title".to_owned(),
                body: String::new(),
                timestamp_unix,
                target_hwnd: 0,
            },
        )
    }

    fn hud() -> IslandOverlay {
        IslandOverlay::Hud(opentaskbar_platform::hud_monitor::HudEvent {
            kind: opentaskbar_platform::hud_monitor::HudKind::Volume,
            icon: "",
            title: "Volume".to_owned(),
            subtitle: String::new(),
            progress: Some(0.5),
            accent_rgb: None,
            duration_ms: 1500,
        })
    }

    #[test]
    fn stale_toasts_huds_and_shell_alerts_do_not_survive_a_suspension() {
        let mut active = Some(Box::new(hud()));
        let mut queue =
            VecDeque::from([notification(false, 1_000), hud(), notification(false, 999)]);
        assert!(discard_suspended_overlays(
            &mut active,
            &mut queue,
            Some(1_000)
        ));
        assert!(active.is_none());
        assert!(queue.is_empty());
        assert!(!discard_suspended_overlays(
            &mut active,
            &mut queue,
            Some(1_000)
        ));
    }

    #[test]
    fn only_a_current_prayer_reminder_stays_queued() {
        let mut active = None;
        let mut queue = VecDeque::from([
            notification(true, 900),
            notification(false, 1_000),
            notification(true, 970),
            hud(),
        ]);
        assert!(!discard_suspended_overlays(
            &mut active,
            &mut queue,
            Some(1_000)
        ));
        assert_eq!(Vec::from(queue), [notification(true, 970)]);
    }

    #[test]
    fn a_current_prayer_reminder_shown_while_suspended_is_queued_again() {
        let mut active = Some(Box::new(notification(true, 990)));
        let mut queue = VecDeque::from([hud()]);
        assert!(discard_suspended_overlays(
            &mut active,
            &mut queue,
            Some(1_000)
        ));
        assert!(active.is_none());
        assert_eq!(Vec::from(queue), [notification(true, 990)]);
    }

    #[test]
    fn nothing_is_kept_without_a_clock() {
        let mut active = Some(Box::new(notification(true, 990)));
        let mut queue = VecDeque::new();
        assert!(discard_suspended_overlays(&mut active, &mut queue, None));
        assert!(queue.is_empty());
    }

    #[test]
    fn pausable_timers_are_unique_and_exclude_visibility() {
        let mut seen = std::collections::HashSet::new();
        for id in PAUSABLE_TIMERS {
            assert_ne!(id, TIMER_VISIBILITY);
            assert!(seen.insert(id), "duplicate timer id {id}");
        }
        assert_eq!(seen.len(), PAUSABLE_TIMERS.len());
        for expected in [
            TIMER_WIDGETS,
            TIMER_ANIM,
            TIMER_HIDE_ANIM,
            TIMER_TRANSITION,
            TIMER_WAVEFORM,
            TIMER_ATMOSPHERE,
            TIMER_HOVER_EXPAND,
            TIMER_AUTO_CLOSE,
            TIMER_OVERLAY,
        ] {
            assert!(seen.contains(&expected), "missing timer id {expected}");
        }
    }
}

#[test]
fn visibility_tick_rests_at_the_normal_cadence() {
    // On screen with nothing pending: the services fallbacks (HUD, toast,
    // privacy dots) are only observed from this tick, so it keeps 400 ms
    // instead of a slower idle tier that delayed them by up to a second.
    assert_eq!(
        visibility_tick_interval_ms(false, false, false),
        VISIBILITY_INTERVAL_MS
    );
    assert_eq!(VISIBILITY_INTERVAL_MS, 400);
    const { assert!(VISIBILITY_INTERVAL_MS > VISIBILITY_FAST_INTERVAL_MS) };
}

#[test]
fn visibility_tick_stays_fast_while_pointer_or_activity_needs_it() {
    // Pointer tracking (auto-hide / follow-mouse / edge reveal), an engaged
    // pointer, expansion, overlay or a running animation keeps the fast cadence.
    for (pointer_tracking, engaged, animating) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        assert_eq!(
            visibility_tick_interval_ms(pointer_tracking, engaged, animating),
            VISIBILITY_FAST_INTERVAL_MS
        );
    }
    assert_eq!(VISIBILITY_FAST_INTERVAL_MS, 120);
}

#[test]
fn forced_colours_disable_only_the_island_glass_host() {
    use opentaskbar_core::settings::{DockSettings, SurfaceBackground};

    let settings = DockSettings {
        dynamic_island_background: SurfaceBackground::Glass,
        dynamic_island_opacity: 0.5,
        ..DockSettings::default()
    };
    let normal = super::render::island_glass_config(&settings, true, true, None, false);
    let forced = super::render::island_glass_config(&settings, true, true, None, true);
    assert!(normal.enabled);
    assert!(!forced.enabled);
    assert_eq!(forced.tint_rgb, None);
    assert_eq!(forced.rim_rgb, None);
    assert_eq!(settings.dynamic_island_background, SurfaceBackground::Glass);
    assert_eq!(settings.dynamic_island_opacity, 0.5);
    assert_eq!(
        super::render::island_glass_config(&settings, true, true, None, false),
        normal
    );
}

#[test]
fn live_pages_are_measured_on_the_chip_the_island_paints() {
    use opentaskbar_core::settings::ChipLookFamily;

    let engine = DcompEngine::for_previews().expect("headless preview");
    let runtime = widgets::WidgetRuntime::default();
    let defaults = DockSettings::default();
    for id in ["twitch", "kick", "social_youtube"] {
        let original = live_page_width(&engine, &runtime, id, &defaults, true);
        let family = ChipLookFamily::for_widget(id).expect("live widget has looks");
        for &look in family.looks() {
            let mut settings = defaults.clone();
            settings.set_chip_look(id, look);
            assert_eq!(
                live_page_width(&engine, &runtime, id, &settings, true),
                original,
                "{id} {look:?}"
            );
        }
    }
}

fn runtime_with_media(title: &str) -> widgets::WidgetRuntime {
    let mut runtime = widgets::WidgetRuntime::with_settings(&DockSettings::default());
    // Own session, so the test never sees what the machine is playing.
    runtime.media_session = std::sync::Arc::default();
    title.clone_into(&mut runtime.media_session.lock().expect("media session").title);
    runtime
}

fn with_density(density: WidgetDensityMode) -> DockSettings {
    DockSettings {
        global_widget_density: density,
        ..DockSettings::default()
    }
}

const PAGE_DENSITIES: [WidgetDensityMode; 3] = [
    WidgetDensityMode::Auto,
    WidgetDensityMode::Full,
    WidgetDensityMode::Compact,
];

#[test]
fn media_page_keeps_the_original_width_for_every_dock_style() {
    use opentaskbar_core::settings::{MediaChipStyle, MediaTitleWidth};

    let engine = DcompEngine::for_previews().expect("headless preview");
    for title in ["", "Track"] {
        let runtime = runtime_with_media(title);
        for density in PAGE_DENSITIES {
            let mut settings = with_density(density);
            let original = 244.0 * settings.widget_density_for("media");
            for style in MediaChipStyle::ALL {
                for title_width in MediaTitleWidth::ALL {
                    settings.set_media_chip_style(style);
                    settings.set_media_title_width(title_width);
                    assert_eq!(
                        measured_page_width(&engine, &runtime, "media", &settings, true),
                        original,
                        "{style:?} {title_width:?} {density:?} title={title:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn ai_pages_are_measured_on_the_look_the_island_paints() {
    use opentaskbar_core::settings::{AiWidgetFamily, AiWidgetStyle};

    let engine = DcompEngine::for_previews().expect("headless preview");
    let runtime = widgets::WidgetRuntime::default();
    for (id, original) in [
        ("aiusage_claude", 168.0),
        ("aiusage_codex", 168.0),
        ("aiusage_copilot", 152.0),
        ("aiusage_cursor", 152.0),
        ("aiusage_openrouter", 128.0),
        ("aiusage_ollama", 128.0),
        ("aiusage_deepseek", 128.0),
        ("aiusage_kimi", 128.0),
    ] {
        for density in PAGE_DENSITIES {
            for &appearance in AiWidgetFamily::for_widget(id).expect(id).appearances() {
                for show_reset in [false, true] {
                    let mut settings = with_density(density);
                    settings.set_ai_widget_style(
                        id,
                        AiWidgetStyle {
                            appearance,
                            show_reset,
                        },
                    );
                    let painted = runtime.island_chip_spec(id, &settings, true);
                    assert_eq!(
                        matches!(painted, WidgetChipSpec::AiStyled { .. }),
                        !appearance.is_original(),
                        "{id} {appearance:?}"
                    );
                    // Original chips have a fixed width; looks are sized by their content.
                    let expected = engine
                        .dock_count_chip_width(&painted)
                        .unwrap_or(original * settings.widget_density_for(id));
                    assert_eq!(
                        measured_page_width(&engine, &runtime, id, &settings, true),
                        expected,
                        "{id} {appearance:?} {density:?} reset={show_reset}"
                    );
                }
            }
        }
    }
}

#[test]
fn media_page_paints_the_original_chip_for_every_dock_style() {
    use opentaskbar_core::settings::MediaChipStyle;

    let engine = DcompEngine::for_previews().expect("headless preview");
    let runtime = runtime_with_media("Track");
    let page = |style| {
        let mut settings = DockSettings::default();
        settings.set_media_chip_style(style);
        let width = measured_page_width(&engine, &runtime, "media", &settings, true);
        engine
            .paint_widget_chip_surface(
                &runtime.island_chip_spec("media", &settings, true),
                width,
                38.0,
                1.0,
                true,
                WidgetInteraction::Idle,
                None,
                1.0,
                ChipChrome::Bare,
                &crate::dock::dcomp::ChipPaintData::Live,
                |engine, width, height, paint| {
                    engine.preview_pixels(width, height, &mut |dc| paint(dc))
                },
            )
            .expect("island media render")
    };
    let original = page(MediaChipStyle::Original);
    for style in MediaChipStyle::ALL {
        assert!(page(style) == original, "{style:?}");
    }
}
