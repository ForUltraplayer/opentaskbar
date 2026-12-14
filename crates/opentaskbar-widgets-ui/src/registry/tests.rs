use super::*;

#[test]
fn builtin_registry_metadata_is_well_formed() {
    assert_eq!(
        BUILTINS.iter().filter(|widget| widget.catalog).count(),
        opentaskbar_core::settings::CATALOG_WIDGET_COUNT
    );
    let categories: std::collections::HashSet<_> = BUILTINS
        .iter()
        .filter(|w| w.catalog)
        .map(|w| w.category)
        .collect();
    assert_eq!(WIDGET_CATEGORIES.len(), categories.len());
    let mut seen = std::collections::HashSet::new();
    for w in BUILTINS {
        assert!(seen.insert(w.id), "duplicate widget id {}", w.id);
        assert!(w.width_dips >= 48.0);
        assert_ne!(loc::t(w.name_key), "");
    }
    assert!(seen.contains("showdesktop"));
}

#[test]
fn builtins_distinguish_catalog_cards_dock_helpers_and_shell_actions() {
    let dock_helpers: std::collections::HashSet<_> = BUILTINS
        .iter()
        .filter(|widget| !widget.catalog && widget.dock_descriptor)
        .map(|widget| widget.id)
        .collect();
    let shell_actions: std::collections::HashSet<_> = BUILTINS
        .iter()
        .filter(|widget| !widget.catalog && !widget.dock_descriptor)
        .map(|widget| widget.id)
        .collect();

    assert_eq!(dock_helpers, ["groups", "stacks"].into_iter().collect());
    assert_eq!(shell_actions, ["showdesktop"].into_iter().collect());
    assert!(
        BUILTINS
            .iter()
            .any(|widget| widget.id == "screenshot" && widget.catalog)
    );
}

#[test]
fn aliases_and_canonical_ids_resolve() {
    assert_eq!(canonical_widget_id("Date"), "clock");
    assert_eq!(canonical_widget_id("ShowDesktop"), "showdesktop");
    assert_eq!(canonical_widget_id("sysstats"), "stats");
    assert_eq!(canonical_widget_id("CLAUDE"), "aiusage_claude");
    assert_eq!(canonical_widget_id("btbattery"), "bluetoothbattery");
    assert_eq!(canonical_widget_id("unknown"), "unknown");
}

#[test]
fn shell_helpers_keep_old_visibility_rules() {
    assert!(widget_has_flyout("clock"));
    assert!(widget_has_flyout("stacks"));
    assert!(!widget_has_flyout("battery"));
    assert!(!widget_has_flyout("showdesktop"));
    assert!(widget_descriptor("stacks").is_some_and(|d| !d.catalog && d.dock_descriptor));
    assert!(widget_has_flyout("quicknotes"));
    assert!(widget_has_flyout("todo"));
    assert!(widget_has_flyout("filedrop"));
    assert!(widget_has_flyout("clipboardhistory"));
    assert!(widget_has_flyout("currency"));
    assert!(widget_has_flyout("crypto"));
    // Case-insensitive + canonical lookup through the one shared helper.
    assert_eq!(descriptor_for("Clock").unwrap().id, "clock");
    assert_eq!(
        descriptor_for("AiUsageClaude").unwrap().id,
        "aiusage_claude"
    );
    assert_eq!(descriptor_for("ShowDesktop").unwrap().id, "showdesktop");
    assert_eq!(category_i18n_key("AI Quotas"), "WidgetCategoryAi");
    assert_eq!(category_i18n_key("Finance"), "WidgetCategoryFinance");
}

#[test]
fn active_widgets_retires_stacks_and_keeps_metadata() {
    let mut s = DockSettings::default();
    s.stack_folders.push(r"C:\Users\Public".to_owned());
    assert!(
        !active_widgets(&s).iter().any(|w| w.id == "stacks"),
        "stacks chip is retired from active_widgets in favor of dock folder icons"
    );
    assert!(
        widget_descriptor("stacks").is_some(),
        "stacks metadata stays in BUILTINS"
    );
}

#[test]
fn dynamic_width_helpers_adapt_to_settings_and_counts() {
    use opentaskbar_core::settings::{ClockDateLayout, ClockDateStyle};
    let mut s = DockSettings::default();
    let base = clock_width_dips(&s);
    s.clock_date_layout = ClockDateLayout::DateFirst;
    assert_eq!(clock_width_dips(&s), base);
    s.clock_show_seconds = true;
    assert!(clock_width_dips(&s) > base);
    s.clock_date_layout = ClockDateLayout::Below;
    assert!(clock_width_dips(&s) < base);
    s.date_style = ClockDateStyle::Hidden;
    assert!(clock_width_dips(&s) <= 122.0);
    assert_eq!(weather_width_dips(false), 196.0);
    assert_eq!(weather_width_dips(true), 120.0);
    assert_eq!(prayer_width_dips(false), 152.0);
    assert_eq!(prayer_width_dips(true), 90.0);
    // The full chip keeps the sparkline lanes (painted from 110 DIPs up); compact drops them.
    assert_eq!(
        netspeed_width_dips(false),
        widget_descriptor("netspeed").map_or(0.0, |d| d.width_dips)
    );
    assert!(netspeed_width_dips(false) >= 110.0);
    assert!(netspeed_width_dips(true) < 110.0);
    assert!(storage_width_dips(2, false) > storage_width_dips(1, true));
    assert!(bluetooth_width_dips(2) > bluetooth_width_dips(0));
}

#[test]
fn prayer_descriptor_has_expected_category_and_flyout() {
    let descriptor = descriptor_for("prayer").expect("prayer catalog descriptor");
    assert_eq!(descriptor.category, "Time & Weather");
    assert!(descriptor.live_preview);
    assert!(widget_has_flyout("prayer"));
    assert_eq!(canonical_widget_id("Prayer"), "prayer");
}

#[test]
fn social_youtube_descriptor_lives_under_productivity_with_flyout() {
    let (id, alias, pascal) = ("social_youtube", "youtube", "SocialYouTube");
    let descriptor = descriptor_for(id).expect("social catalog descriptor");
    assert_eq!(descriptor.category, "Productivity");
    assert!(descriptor.live_preview);
    assert!(descriptor.has_settings);
    assert!(widget_has_flyout(id));
    assert_eq!(canonical_widget_id(alias), id);
    assert_eq!(canonical_widget_id(pascal), id);
    assert_eq!(WIDGET_CATEGORIES.len(), 7);
}

#[test]
fn prayer_width_grows_for_the_hours_countdown() {
    assert_eq!(prayer_width_dips_for(false, false), 152.0);
    assert_eq!(prayer_width_dips_for(false, true), 176.0);
    // Compact keeps its single-line width even in hours mode.
    assert_eq!(prayer_width_dips_for(true, true), 90.0);
}

#[test]
fn bluetooth_tooltip_tile_matches_the_painted_tile() {
    let width = bluetooth_width_dips(2);
    let (second_left, tile_w) = bluetooth_tile_span(width, 2, 1);
    assert_eq!(bluetooth_tile_at(second_left - 1.0, width, 2), Some(0));
    assert_eq!(bluetooth_tile_at(second_left + 1.0, width, 2), Some(1));
    // Chip padding on either edge belongs to the nearest tile, never to a missing one.
    assert_eq!(bluetooth_tile_at(0.0, width, 2), Some(0));
    assert_eq!(
        bluetooth_tile_at(second_left + tile_w + 5.0, width, 2),
        Some(1)
    );
    // Only three tiles are drawn however many devices report.
    assert_eq!(
        bluetooth_tile_at(width, bluetooth_width_dips(5), 5),
        Some(2)
    );
    assert_eq!(bluetooth_tile_at(10.0, width, 0), None);
}

#[test]
fn stats_columns_stay_readable_at_full_and_compact_density() {
    for count in 1..=4u8 {
        let full = stats_width_dips(count);
        let wide = stats_column_layout(full, usize::from(count));
        assert_eq!(wide.pad_x, 10.0);
        assert_eq!(wide.gap, 10.0);
        assert!(wide.text_width >= STATS_MIN_COLUMN_DIPS);

        // Widget density Compact scales the chip to 82% of its full width.
        let compact = full * 0.82;
        let narrow = stats_column_layout(compact, usize::from(count));
        assert!(
            narrow.text_width >= STATS_MIN_COLUMN_DIPS - 0.01,
            "{count} compact text columns are {} DIP wide",
            narrow.text_width
        );
        assert!(narrow.pad_x >= 6.0);
        assert_eq!(narrow.pad_x, narrow.gap);
        assert!(narrow.text_width >= narrow.column_width);
        assert!(narrow.text_width <= narrow.column_width + (narrow.gap - 1.0) * 0.5);
        let total = narrow.pad_x * 2.0
            + narrow.column_width * f32::from(count)
            + narrow.gap * f32::from(count.saturating_sub(1));
        assert!((total - compact).abs() < 0.01);
    }
}

#[test]
fn stats_row_rects_never_overlap_or_escape_the_chip() {
    for height in [26.0_f32, 32.0, 36.0, 38.0, 44.0, 58.0, 76.0] {
        for scale in [0.8, 1.0, 1.25, 1.5] {
            let row = stats_row_layout(height, scale);
            assert!(row.label_top >= 0.0);
            assert!(row.label_size > 0.0);
            assert!(row.value_size > row.label_size);
            assert!(row.label_bottom < row.value_top);
            assert!(row.label_bottom - row.label_top >= row.label_size * STATS_LINE_HEIGHT - 0.001);
            assert!(row.value_bottom - row.value_top >= row.value_size * STATS_LINE_HEIGHT - 0.001);
            assert!(row.value_bottom < row.bar_y);
            let bottom_pad = height - row.bar_y - row.bar_h;
            assert!(bottom_pad >= 2.0 - 0.001);
            assert!(bottom_pad > row.label_top);
            if height >= 36.0 {
                assert!(bottom_pad >= 5.0 - 0.001);
            }
        }
    }
}

#[test]
fn weather_range_only_appears_in_the_full_layout() {
    assert!(!weather_show_range(weather_width_dips(true)));
    assert!(weather_show_range(weather_width_dips(false)));
    assert!(!weather_show_range(weather_width_dips(false) * 0.82));
}

#[test]
fn netspeed_compact_uses_one_decision_for_switch_and_density() {
    use opentaskbar_core::settings::WidgetDensityMode;

    let mut settings = DockSettings::default();
    assert!(!netspeed_compact(&settings));

    settings.global_widget_density = WidgetDensityMode::Compact;
    assert!(netspeed_compact(&settings));

    settings.global_widget_density = WidgetDensityMode::Full;
    settings
        .extra
        .insert("NetSpeedCompactMode".into(), serde_json::Value::Bool(true));
    assert!(netspeed_compact(&settings));
    assert!(netspeed_width_dips(netspeed_compact(&settings)) < 110.0);
}

#[test]
fn social_chip_widths_stay_compact_and_within_bounds() {
    assert_eq!(
        widget_descriptor("social_youtube").unwrap().width_dips,
        112.0
    );
    assert_eq!(
        widget_descriptor("social_twitch").unwrap().width_dips,
        112.0
    );
    assert_eq!(widget_descriptor("social_kick").unwrap().width_dips, 112.0);
    assert_eq!(
        widget_descriptor("social_instagram").unwrap().width_dips,
        124.0
    );
    assert_eq!(widget_descriptor("social_x").unwrap().width_dips, 124.0);

    // Single-column bounds: 96.0..=128.0 DIP.
    assert_eq!(social_chip_width_dips("", "—", false), 96.0);
    assert_eq!(social_chip_width_dips("@x", "42", false), 96.0);
    let mid_single = social_chip_width_dips("@denizplays", "48,2B", false);
    assert!((96.0..=128.0).contains(&mid_single));
    assert_eq!(
        social_chip_width_dips("@very_long_creator_handle_name", "1,2Mn", false),
        128.0
    );

    // Dual-column bounds: 104.0..=136.0 DIP (never the legacy 196.0 DIP).
    assert_eq!(social_chip_width_dips("", "—  |  —", true), 104.0);
    assert_eq!(social_chip_width_dips("@x", "12  |  48", true), 104.0);
    let mid_dual = social_chip_width_dips("@arda.dev", "312  |  18,9B", true);
    assert!((104.0..=136.0).contains(&mid_dual));
    let long_dual = social_chip_width_dips("@opentaskbar_dev", "1,2Mn  |  48,2B", true);
    assert!((104.0..=136.0).contains(&long_dual));
    assert!(long_dual <= 136.0);
}
