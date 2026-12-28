use super::{
    BrushMode, DockSettings, FALLBACK_WIDGET_GLYPH, PreparedBackupImport, SettingsLayoutMode,
    SettingsPage, WIN_H, WIN_W, ai_cli_sign_in_command, brush_to_json, build_backup, build_brush,
    city_list, civil_from_days, close_spawned_settings_windows, field_cell_hsv, fit_settings_size,
    gradient_stop_at, inspect_backup, persist_theme_tokens, read_density_override,
    reorder_gradient_stop, resolve_startup_toggle, safe_backup_path, settings_corner_radius,
    settings_layout_mode, settings_root_draws_border, settings_search, settings_window_background,
    settings_window_options, weather_country_for, widget_glyph, write_density_override, zip_store,
    zip_unstore,
};
use gpui::{WindowBounds, px, size};
use opentaskbar_core::i18n as loc;
use opentaskbar_design::brush::Hsv;
use opentaskbar_design::theme::{
    apply_token_overrides, theme_test_guard, token_overrides_from_json,
};
use opentaskbar_design::tokens::{Rgba, TokenMap, TokenValue};
use serde_json::Map;

#[test]
fn widget_glyphs_avoid_unassigned_codepoints() {
    // U+E917 has no glyph in Segoe Fluent Icons and rendered as a tofu box.
    assert_ne!(widget_glyph("countdown"), "\u{E917}");
    assert_eq!(widget_glyph("countdown"), "\u{EA8F}");
    assert_ne!(widget_glyph("countdown"), widget_glyph("stopwatch"));
}

#[test]
fn every_builtin_widget_has_a_distinct_single_glyph() {
    use std::collections::HashSet;

    let mut seen = HashSet::new();
    for (id, glyph) in super::WIDGET_GLYPHS {
        assert_eq!(
            glyph.chars().count(),
            1,
            "widget `{id}` must resolve exactly one Fluent glyph"
        );
        let code = glyph.chars().next().unwrap() as u32;
        assert!(
            (0xE000..=0xF8FF).contains(&code),
            "widget `{id}` must stay in the Fluent private-use range"
        );
        assert!(seen.insert(*glyph), "duplicate widget glyph for `{id}`");
        assert_eq!(widget_glyph(id), *glyph);
    }
    assert_eq!(seen.len(), super::WIDGET_GLYPHS.len());
    assert!(!seen.contains(super::FALLBACK_WIDGET_GLYPH));
    assert!(!seen.contains(super::AI_USAGE_GLYPH));
}

#[test]
fn dock_value_steppers_hidden_for_computed_sizes() {
    use opentaskbar_core::settings::{DockHeightMode, DockWidthMode};
    assert!(!super::dock_width_has_value(DockWidthMode::Auto));
    assert!(!super::dock_width_has_value(DockWidthMode::Fill));
    assert!(super::dock_width_has_value(DockWidthMode::Pixels));
    assert!(super::dock_width_has_value(DockWidthMode::Percent));
    assert!(!super::dock_height_has_value(DockHeightMode::Auto));
    assert!(!super::dock_height_has_value(DockHeightMode::Fill));
    assert!(super::dock_height_has_value(DockHeightMode::Pixels));
    assert!(super::dock_height_has_value(DockHeightMode::Percent));
    assert_eq!(super::unit_suffix(true), "%");
    assert_eq!(super::unit_suffix(false), " px");
}

#[test]
fn dock_stepper_bounds_match_core_validation() {
    use opentaskbar_core::settings::{DockGapUnit, DockHeightMode, DockWidthMode};

    let (w_px_min, w_px_max, w_px_step) = super::dock_width_stepper_bounds(DockWidthMode::Pixels);
    let (w_pct_min, w_pct_max, w_pct_step) =
        super::dock_width_stepper_bounds(DockWidthMode::Percent);
    assert_eq!((w_px_min, w_px_max, w_px_step), (72, 5000, 10));
    assert_eq!((w_pct_min, w_pct_max, w_pct_step), (10, 100, 1));

    let (h_px_min, h_px_max, h_px_step) = super::dock_height_stepper_bounds(DockHeightMode::Pixels);
    let (h_pct_min, h_pct_max, h_pct_step) =
        super::dock_height_stepper_bounds(DockHeightMode::Percent);
    assert_eq!((h_px_min, h_px_max, h_px_step), (20, 400, 2));
    assert_eq!((h_pct_min, h_pct_max, h_pct_step), (2, 25, 1));

    let (g_px_min, g_px_max, g_px_step) = super::dock_top_gap_stepper_bounds(DockGapUnit::Pixels);
    let (g_pct_min, g_pct_max, g_pct_step) =
        super::dock_top_gap_stepper_bounds(DockGapUnit::Percent);
    assert_eq!((g_px_min, g_px_max, g_px_step), (0, 200, 2));
    assert_eq!((g_pct_min, g_pct_max, g_pct_step), (0, 100, 1));

    let min_valid = DockSettings {
        dock_width_pixels: w_px_min,
        dock_width_percent: w_pct_min,
        dock_height_pixels: h_px_min,
        dock_height_percent: h_pct_min,
        dock_top_gap_pixels: g_px_min,
        dock_top_gap_percent: g_pct_min,
        ..Default::default()
    };
    assert!(
        min_valid.validate().is_empty(),
        "{:?}",
        min_valid.validate()
    );

    let max_valid = DockSettings {
        dock_width_pixels: w_px_max,
        dock_width_percent: w_pct_max,
        dock_height_pixels: h_px_max,
        dock_height_percent: h_pct_max,
        dock_top_gap_pixels: g_px_max,
        dock_top_gap_percent: g_pct_max,
        ..Default::default()
    };
    assert!(
        max_valid.validate().is_empty(),
        "{:?}",
        max_valid.validate()
    );

    let below_min = DockSettings {
        dock_width_pixels: w_px_min - 1,
        dock_width_percent: w_pct_min - 1,
        dock_height_pixels: h_px_min - 1,
        dock_height_percent: h_pct_min - 1,
        ..Default::default()
    };
    let below_errors = below_min.validate();
    for rule in [
        "DockWidthPixelsOutOfRange",
        "DockWidthPercentOutOfRange",
        "DockHeightPixelsOutOfRange",
        "DockHeightPercentOutOfRange",
    ] {
        assert!(
            below_errors.contains(&rule),
            "missing {rule}: {below_errors:?}"
        );
    }

    let above_max = DockSettings {
        dock_width_pixels: w_px_max + 1,
        dock_width_percent: w_pct_max + 1,
        dock_height_pixels: h_px_max + 1,
        dock_height_percent: h_pct_max + 1,
        dock_top_gap_pixels: g_px_max + 1,
        dock_top_gap_percent: g_pct_max + 1,
        ..Default::default()
    };
    let above_errors = above_max.validate();
    for rule in [
        "DockWidthPixelsOutOfRange",
        "DockWidthPercentOutOfRange",
        "DockHeightPixelsOutOfRange",
        "DockHeightPercentOutOfRange",
        "DockTopGapPixelsOutOfRange",
        "DockTopGapPercentOutOfRange",
    ] {
        assert!(
            above_errors.contains(&rule),
            "missing {rule}: {above_errors:?}"
        );
    }
}

#[test]
fn empty_weather_location_has_no_assumed_country() {
    assert_eq!(weather_country_for(""), "");
}

#[test]
fn clock_weekday_redundant_only_when_date_contains_it() {
    assert!(super::clock_weekday_is_redundant("Cum 27 Kas", "Cum"));
    assert!(super::clock_weekday_is_redundant("Fri 27 Nov", "Fri"));
    assert!(!super::clock_weekday_is_redundant("27 Kas", "Cum"));
    assert!(!super::clock_weekday_is_redundant(
        "Cumartesi 28 Kas",
        "Cum"
    ));
}

#[test]
fn widget_density_override_uses_canonical_pascal_case_keys() {
    use opentaskbar_core::settings::WidgetDensityMode;

    let mut settings = DockSettings::default();
    write_density_override(&mut settings, "Clock", WidgetDensityMode::Compact);
    write_density_override(&mut settings, "SystemStats", WidgetDensityMode::Full);
    assert_eq!(
        settings.widget_density_overrides.get("Clock"),
        Some(&WidgetDensityMode::Compact)
    );
    assert_eq!(
        settings.widget_density_overrides.get("SystemStats"),
        Some(&WidgetDensityMode::Full)
    );
    assert_eq!(
        read_density_override(&settings, "Clock"),
        WidgetDensityMode::Compact
    );
    assert_eq!(
        read_density_override(&settings, "SystemStats"),
        WidgetDensityMode::Full
    );

    // Legacy lowercase keys still read cleanly and are replaced on write.
    settings
        .widget_density_overrides
        .insert("weather".to_owned(), WidgetDensityMode::Compact);
    assert_eq!(
        read_density_override(&settings, "Weather"),
        WidgetDensityMode::Compact
    );
    write_density_override(&mut settings, "Weather", WidgetDensityMode::Auto);
    assert!(!settings.widget_density_overrides.contains_key("weather"));
    assert!(!settings.widget_density_overrides.contains_key("Weather"));
}

#[test]
fn settings_surface_matches_canvas_opacity() {
    use gpui::WindowBackgroundAppearance::{Opaque, Transparent};
    use opentaskbar_core::settings::SurfaceBackground::{Glass, None, Solid, TrueBlack};
    let settings = super::DockSettings::default();
    for (background, opacity, expected) in [
        (Glass, 0.72, Transparent),
        (Glass, 1.0, Opaque),
        (Solid, 1.0, Opaque),
        (Solid, 0.75, Transparent),
        (TrueBlack, 1.0, Opaque),
        (TrueBlack, 0.75, Transparent),
        (None, 0.75, Opaque),
    ] {
        let glass =
            super::SpatialGlassConfig::from_settings(&settings, background, opacity, true, false);
        let transparent = super::needs_transparent_surface(glass.enabled, background, opacity);
        assert_eq!(
            settings_window_background(transparent),
            expected,
            "{background:?} at {opacity}"
        );
    }
}

#[test]
fn settings_window_is_transparent_and_fits_small_work_areas() {
    assert_eq!(
        settings_window_options(None, true).window_background,
        gpui::WindowBackgroundAppearance::Transparent
    );
    assert_eq!(
        settings_window_options(None, false).window_background,
        gpui::WindowBackgroundAppearance::Opaque
    );

    // Unknown work area keeps the default dialog size.
    assert_eq!(fit_settings_size(None), size(px(WIN_W), px(WIN_H)));
    // 1080p work area scales proportionally (~72% width × 80% height).
    let fhd = fit_settings_size(Some(size(px(1920.0), px(1040.0))));
    assert!(fhd.width > px(WIN_W) && fhd.width <= px(1560.0));
    assert!(fhd.height > px(WIN_H) && fhd.height <= px(980.0));
    // Large 1440p work area caps at the upper design bounds (1560×980).
    assert_eq!(
        fit_settings_size(Some(size(px(2560.0), px(1400.0)))),
        size(px(1560.0), px(980.0))
    );
    // 1080p at 150% with a 48 px taskbar ≈ 1280×688 DIP: the height must shrink.
    let fitted = fit_settings_size(Some(size(px(1280.0), px(688.0))));
    assert_eq!(fitted.width, px(WIN_W));
    assert!(fitted.height <= px(688.0 - 32.0));
    // Pathologically tiny work areas never produce a window larger than the work area.
    let tiny = fit_settings_size(Some(size(px(300.0), px(200.0))));
    assert!(tiny.width <= px(300.0) && tiny.height <= px(200.0));
    assert!(tiny.width > px(0.0) && tiny.height > px(0.0));

    // A clamped initial size lowers the minimum size with it (min == initial).
    let bounds = gpui::Bounds {
        origin: gpui::point(px(0.0), px(0.0)),
        size: fitted,
    };
    let clamped = settings_window_options(Some(WindowBounds::Windowed(bounds)), false);
    let minimum = clamped.window_min_size.expect("minimum size");
    assert_eq!(minimum, fitted);
    assert!(!clamped.is_resizable);
}

#[test]
fn settings_chrome_draws_exactly_one_rounded_border() {
    assert_eq!(settings_corner_radius(true), 8.0);
    assert_eq!(settings_corner_radius(false), 0.0);
    // Active glass rim → GPUI root draws no border (no double outline).
    assert!(!settings_root_draws_border(true));
    // Solid / True Black / None, or Glass with OLED glow reduction → GPUI border.
    assert!(settings_root_draws_border(false));
}

#[test]
fn every_catalog_widget_has_a_non_fallback_glyph() {
    for widget in opentaskbar_widgets_ui::catalog_widgets() {
        assert_ne!(
            widget_glyph(widget.id.as_ref()),
            FALLBACK_WIDGET_GLYPH,
            "missing glyph for catalog widget {}",
            widget.id
        );
        assert_eq!(widget_glyph(widget.id.as_ref()).chars().count(), 1);
    }
    assert_eq!(
        widget_glyph("aiusage_claude"),
        widget_glyph("aiusage_cursor")
    );
    assert_eq!(widget_glyph("unknown-widget"), FALLBACK_WIDGET_GLYPH);
}

#[test]
fn stored_zip_round_trips_entries() {
    let entries = vec![
        ("manifest.json".to_owned(), b"{\"Format\":\"x\"}".to_vec()),
        ("theme/a.json".to_owned(), vec![0u8, 1, 2, 255]),
    ];
    let bytes = zip_store(&entries);
    let read = zip_unstore(&bytes).expect("stored zip must be readable");
    assert_eq!(read.len(), 2);
    assert_eq!(read["manifest.json"], entries[0].1);
    assert_eq!(read["theme/a.json"], entries[1].1);
}

#[test]
fn zip_unstore_rejects_excessive_entry_count() {
    let at_limit: Vec<(String, Vec<u8>)> = (0..crate::backup::MAX_BACKUP_ENTRIES)
        .map(|i| (format!("e{i}"), Vec::new()))
        .collect();
    assert_eq!(
        zip_unstore(&zip_store(&at_limit)).unwrap().len(),
        crate::backup::MAX_BACKUP_ENTRIES
    );

    let mut over_limit = at_limit;
    over_limit.push(("extra".to_owned(), Vec::new()));
    assert!(zip_unstore(&zip_store(&over_limit)).is_err());
}

#[test]
fn inspect_backup_accepts_mixed_case_manifest_keys() {
    let entries = vec![
        (
            "manifest.json".to_owned(),
            br#"{"fOrMaT":"OpenTaskbarFullBackup","vErSiOn":1}"#.to_vec(),
        ),
        ("settings.json".to_owned(), br"{}".to_vec()),
    ];
    let preview = inspect_backup(&zip_store(&entries));
    assert!(preview.valid, "{:?}", preview.error);
}

#[test]
fn full_backup_includes_settings_pins_and_theme_files() {
    let mut settings = DockSettings::default();
    settings.user_pinned_apps.push("app.exe".to_owned());
    settings.weather_city = "Izmir, Turkey".to_owned();
    let bytes = build_backup(&settings);
    let preview = inspect_backup(&bytes);
    assert!(preview.valid, "{:?}", preview.error);
    assert_eq!(preview.pinned_apps, 1);
    assert_eq!(
        preview.settings.map(|s| s.weather_city),
        Some("Izmir, Turkey".to_owned())
    );
}

fn backup_with_themes(themes: &[(&str, &[u8])]) -> Vec<u8> {
    let mut entries = vec![
        (
            "manifest.json".to_owned(),
            br#"{"Format":"OpenTaskbarFullBackup","Version":1}"#.to_vec(),
        ),
        (
            "settings.json".to_owned(),
            br#"{"ThemePack":"catppuccin","ExtraFutureKey":true}"#.to_vec(),
        ),
        (
            "pins.json".to_owned(),
            br#"{"PinnedApps":["app:a"],"UnpinnedApps":[]}"#.to_vec(),
        ),
    ];
    entries.extend(
        themes
            .iter()
            .map(|(name, data)| (format!("theme/{name}"), (*data).to_vec())),
    );
    zip_store(&entries)
}

fn temp_theme_root(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("ot-import-{}-{tag}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn staging_folders(root: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(root)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".staging-"))
        .collect()
}

#[test]
fn import_backup_stages_themes_and_cleans_staging_on_success() {
    let root = temp_theme_root("success");
    let bytes = backup_with_themes(&[
        ("current.json", br#"{"Id":"catppuccin"}"#),
        ("nested/accent.json", br##"{"Accent":"#A0B0C0"}"##),
    ]);

    let imported = PreparedBackupImport::prepare(&bytes, &root)
        .and_then(PreparedBackupImport::commit_themes)
        .expect("import must succeed");
    assert_eq!(imported.theme_pack, "catppuccin");
    assert_eq!(imported.user_pinned_apps, ["app:a"]);
    assert_eq!(imported.extra["ExtraFutureKey"], serde_json::json!(true));
    assert_eq!(
        std::fs::read(root.join("current.json")).unwrap(),
        br#"{"Id":"catppuccin"}"#
    );
    assert_eq!(
        std::fs::read(root.join("nested").join("accent.json")).unwrap(),
        br##"{"Accent":"#A0B0C0"}"##
    );
    assert!(!root.join("escape.json").exists());
    assert!(
        staging_folders(&root).is_empty(),
        "staging directory must be removed after a successful import"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn import_backup_cleans_staging_when_commit_fails() {
    let root = temp_theme_root("failure");
    // A directory at the target path makes the commit pass fail after staging succeeded.
    std::fs::create_dir(root.join("blocked.json")).unwrap();
    let bytes = backup_with_themes(&[("blocked.json", b"theme payload")]);

    assert!(
        PreparedBackupImport::prepare(&bytes, &root)
            .and_then(PreparedBackupImport::commit_themes)
            .is_err()
    );
    assert!(
        staging_folders(&root).is_empty(),
        "staging directory must be removed when a theme write fails"
    );
    assert!(
        std::fs::read(root.join("blocked.json")).is_err(),
        "the commit must not turn a target directory into a file"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn prepared_backup_import_commits_themes_only_on_commit() {
    // Two-phase import: preparing (and dropping) must never touch the live
    // theme folder, so a settings save refused after preparation cannot
    // leave imported theme files behind.
    let root = temp_theme_root("prepared");
    let bytes = backup_with_themes(&[("current.json", br#"{"Id":"catppuccin"}"#)]);

    let prepared = PreparedBackupImport::prepare(&bytes, &root).expect("prepare must succeed");
    assert_eq!(prepared.settings().theme_pack, "catppuccin");
    assert!(
        !root.join("current.json").exists(),
        "prepare must not commit theme files"
    );
    drop(prepared);
    assert!(
        staging_folders(&root).is_empty(),
        "dropping a prepared import must remove its staging directory"
    );
    assert!(!root.join("current.json").exists());

    let prepared = PreparedBackupImport::prepare(&bytes, &root).expect("prepare must succeed");
    let imported = prepared.commit_themes().expect("commit must succeed");
    assert_eq!(imported.theme_pack, "catppuccin");
    assert_eq!(
        std::fs::read(root.join("current.json")).unwrap(),
        br#"{"Id":"catppuccin"}"#
    );
    assert_eq!(staging_folders(&root).len(), 0);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn backup_paths_reject_traversal() {
    assert!(safe_backup_path("theme/a.json").is_some());
    assert!(safe_backup_path("../secret").is_none());
    assert!(safe_backup_path("C:\\secret").is_none());
    assert!(safe_backup_path("a/b/../../c").is_none());

    let root = temp_theme_root("reject");
    let bytes = backup_with_themes(&[("../escape.json", b"escape")]);
    assert!(PreparedBackupImport::prepare(&bytes, &root).is_err());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn utc_stamp_day_conversion_matches_unix_epoch() {
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    assert_eq!(civil_from_days(10_957), (2000, 1, 1));
}

#[test]
fn city_picker_uses_platform_country_city_api() {
    assert_eq!(city_list("Turkey").len(), 81);
    assert!(city_list("Turkey").iter().any(|c| c == "İstanbul"));
    assert_eq!(weather_country_for("İzmir, Turkey"), "Turkey");
    assert_eq!(weather_country_for("Istanbul"), "Turkey");
}

#[test]
fn ai_cli_sign_in_wiring_maps_cli_providers_only() {
    assert_eq!(
        ai_cli_sign_in_command("aiusage_claude"),
        Some(("claude", vec!["claude", "auth", "login"]))
    );
    assert_eq!(
        ai_cli_sign_in_command("aiusage_opencode"),
        Some(("opencode", vec!["opencode", "auth", "login"]))
    );
    // API-key providers have no CLI sign-in command.
    assert!(ai_cli_sign_in_command("aiusage_deepseek").is_none());
    assert!(ai_cli_sign_in_command("aiusage_ollama").is_none());
    assert!(ai_cli_sign_in_command("aiusage_kimi").is_none());
    assert!(ai_cli_sign_in_command("aiusage_cursor").is_none());
}

#[test]
fn saved_brush_token_reaches_live_palette() {
    let _guard = theme_test_guard();
    apply_token_overrides(TokenMap::new());
    let color = Rgba::from_rgb(7, 8, 9);
    let brush = build_brush(BrushMode::Solid, Hsv::from(color), color.a, 90.0, &[color]);
    let mut map = Map::new();
    map.insert("AccentBrush".to_owned(), brush_to_json(&brush));
    let mut settings = DockSettings::default();
    persist_theme_tokens(&mut settings, map.clone());
    assert_eq!(
        opentaskbar_design::theme::ThemeManager::resolve("AccentBrush"),
        Some(TokenValue::Solid(color))
    );
    // The gradient shape round-trips through the JSON parser used at startup.
    let gradient = build_brush(
        BrushMode::Gradient,
        Hsv::from(color),
        0x80,
        45.0,
        &[color, Rgba::from_rgb(40, 50, 60)],
    );
    map.insert("DockMaterial".to_owned(), brush_to_json(&gradient));
    let parsed = token_overrides_from_json(&map);
    assert!(matches!(
        parsed.get("DockMaterial"),
        Some(TokenValue::Gradient(_))
    ));
    apply_token_overrides(TokenMap::new());
}

#[test]
fn settings_window_uses_the_fixed_dialog_size_and_disables_resize() {
    assert_eq!(WIN_W, 1040.0);
    assert_eq!(WIN_H, 740.0);
    let options = settings_window_options(None, false);
    let minimum = options
        .window_min_size
        .expect("the dialog must have a minimum size");
    assert_eq!(minimum.width, px(WIN_W));
    assert_eq!(minimum.height, px(WIN_H));
    assert!(!options.is_resizable);
    assert!(options.titlebar.is_some());
    // The retired folder-stack row must not be reachable from the search catalogue.
    let catalog = settings_search::catalog(
        &DockSettings::default(),
        true,
        &crate::search_widget_refs(),
        opentaskbar_platform::uri_protocol::is_supported(),
    );
    assert!(
        catalog
            .iter()
            .all(|entry| !entry.row_id.contains("StackFolders"))
    );
    // Both dock hide switches stay discoverable through the live catalogue.
    for field in [
        "ShowSearchButton",
        "ShowTaskViewButton",
        "ShowNotificationCenterButton",
    ] {
        assert!(
            catalog.iter().any(|entry| entry.row_id == field),
            "{field} must be discoverable from the settings search catalogue"
        );
    }
}

#[test]
fn settings_navigation_switches_to_an_icon_rail_at_the_design_breakpoints() {
    assert_eq!(settings_layout_mode(900.0), SettingsLayoutMode::FullSidebar);
    assert_eq!(settings_layout_mode(899.0), SettingsLayoutMode::IconRail);
    assert_eq!(settings_layout_mode(720.0), SettingsLayoutMode::IconRail);
    assert_eq!(
        settings_layout_mode(719.0),
        SettingsLayoutMode::CompactIconRail
    );
    assert_eq!(
        settings_layout_mode(f32::NAN),
        SettingsLayoutMode::FullSidebar
    );
    assert_eq!(SettingsPage::TOP.len() + SettingsPage::BOTTOM.len(), 9);
}

#[test]
fn dock_hide_toggle_setting_rows_match_search_row_ids() {
    // Search results jump to a rendered row by `row_id`; a mismatch silently lands nowhere.
    // The Settings module tree is scanned as one combined source string.
    let source = concat!(
        include_str!("lib.rs"),
        include_str!("a11y.rs"),
        include_str!("backup.rs"),
        include_str!("icon_previews.rs"),
        include_str!("model.rs"),
        include_str!("model/actions.rs"),
        include_str!("model/fields.rs"),
        include_str!("model/font_download.rs"),
        include_str!("model/helpers.rs"),
        include_str!("model/state.rs"),
        include_str!("plainui_theme.rs"),
        include_str!("preview_studio.rs"),
        include_str!("render.rs"),
        include_str!("search_motion.rs"),
        include_str!("group_editor/catalog.rs"),
        include_str!("group_editor/layout.rs"),
        include_str!("group_editor/mod.rs"),
        include_str!("group_editor/model.rs"),
        include_str!("group_editor/persist.rs"),
        include_str!("group_editor/view.rs"),
        include_str!("theme_editor.rs"),
        include_str!("widget_cards.rs"),
        include_str!("widget_cards/ai_drawer.rs"),
        include_str!("widget_cards/analytics_drawer.rs"),
        include_str!("widget_cards/appearance_pickers.rs"),
        include_str!("widget_cards/card.rs"),
        include_str!("widget_cards/developer_drawer.rs"),
        include_str!("widget_cards/drawer.rs"),
        include_str!("widget_cards/helpers.rs"),
        include_str!("widget_cards/insights.rs"),
        include_str!("widget_cards/media_style_picker.rs"),
        include_str!("widget_cards/net_speed.rs"),
        include_str!("widget_cards/opencode_drawer.rs"),
        include_str!("widget_cards/personalize.rs"),
        include_str!("widget_cards/preview.rs"),
        include_str!("widget_cards/resource_pickers.rs"),
        include_str!("widget_cards/screen_time.rs"),
        include_str!("widget_cards/weather_appearance.rs"),
        include_str!("widget_cards/git_status.rs"),
        include_str!("widget_cards/github_activity.rs"),
        include_str!("widget_cards/email.rs"),
        include_str!("widget_cards/stock_market.rs"),
        include_str!("window_chrome.rs"),
        include_str!("pages/mod.rs"),
        include_str!("pages/about.rs"),
        include_str!("pages/ai_auth.rs"),
        include_str!("pages/backup_ui.rs"),
        include_str!("pages/displays.rs"),
        include_str!("pages/dock.rs"),
        include_str!("pages/island.rs"),
        include_str!("pages/prayer.rs"),
        include_str!("pages/preferences.rs"),
        include_str!("pages/search.rs"),
        include_str!("pages/themes.rs"),
        include_str!("pages/themes/accent.rs"),
        include_str!("pages/themes/animations.rs"),
        include_str!("pages/themes/brush_picker.rs"),
        include_str!("pages/themes/cards.rs"),
        include_str!("pages/themes/icon_appearance.rs"),
        include_str!("pages/themes/page.rs"),
        include_str!("pages/themes/share.rs"),
        include_str!("pages/themes/studio.rs"),
        include_str!("pages/troubleshooting.rs"),
        include_str!("pages/weather.rs"),
        include_str!("pages/widget_profiles.rs"),
        include_str!("pages/widgets.rs"),
        include_str!("components.rs"),
        include_str!("components/buttons.rs"),
        include_str!("components/cards.rs"),
        include_str!("components/dropdown.rs"),
        include_str!("components/focus.rs"),
        include_str!("components/layout.rs"),
        include_str!("components/search.rs"),
        include_str!("components/text.rs"),
    );
    let rendered_ids: Vec<&str> = source
        .match_indices("self.setting_row(")
        .filter_map(|(offset, _)| {
            let after = &source[offset + "self.setting_row(".len()..];
            let first_arg = after.split(',').next()?.trim();
            let first_arg = first_arg.strip_prefix("Some(")?.trim();
            first_arg.strip_prefix('"')?.split('"').next()
        })
        .collect();
    let catalog = settings_search::catalog(
        &DockSettings::default(),
        true,
        &crate::search_widget_refs(),
        opentaskbar_platform::uri_protocol::is_supported(),
    );
    for row_id in [
        "ShowSearchButton",
        "ShowTaskViewButton",
        "ShowNotificationCenterButton",
    ] {
        assert!(
            rendered_ids.contains(&row_id),
            "{row_id} is not a rendered setting_row id"
        );
        let hits: Vec<_> = catalog
            .iter()
            .filter(|entry| entry.row_id == row_id)
            .collect();
        assert_eq!(hits.len(), 1, "expected one search entry for {row_id}");
        assert!(matches!(hits[0].page, SettingsPage::Dock));
        assert_eq!(hits[0].title, loc::t(row_id));
        assert_eq!(hits[0].section, loc::t(loc::Key::SectionInteractions));
    }
    for row_id in [
        "LauncherHotkey",
        "DockHotkey",
        "HotkeyIslandToggle",
        "SettingShowDesktopMode",
    ] {
        assert!(
            rendered_ids.contains(&row_id),
            "{row_id} is not a rendered setting_row id"
        );
        let hits: Vec<_> = catalog
            .iter()
            .filter(|entry| entry.row_id == row_id)
            .collect();
        assert_eq!(hits.len(), 1, "expected one search entry for {row_id}");
        assert!(matches!(hits[0].page, SettingsPage::Preferences));
        assert_eq!(hits[0].title, loc::t(row_id));
        assert_eq!(hits[0].section, loc::t(loc::Key::SectionHotkeys));
    }
}

#[test]
fn settings_window_is_closed_when_the_dock_exits() {
    // Closing with no Settings spawned yet is a no-op and never panics; the registry is left
    // empty so a later shutdown cannot post WM_CLOSE to a recycled PID.
    close_spawned_settings_windows();
    close_spawned_settings_windows();
    assert!(
        super::SETTINGS_CHILDREN
            .lock()
            .is_ok_and(|children| children.is_empty())
    );
}

#[test]
fn sweep_drops_only_exited_children() {
    use std::process::{Command, Stdio};
    let spawn = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .stdout(Stdio::null())
            .spawn()
            .expect("system tool starts")
    };
    let mut exited = spawn("cmd", &["/c", "exit"]);
    exited.wait().expect("short-lived child exits");
    let live = spawn("ping", &["-n", "30", "127.0.0.1"]);
    let live_pid = live.id();
    let mut children = vec![exited, live];
    crate::retain_live_children(&mut children);
    let kept: Vec<u32> = children.iter().map(std::process::Child::id).collect();
    for child in &mut children {
        let _ = child.kill();
        let _ = child.wait();
    }
    assert_eq!(kept, vec![live_pid]);
}

#[test]
fn color_field_maps_cells_to_saturation_and_value() {
    let top_left = field_cell_hsv(210.0, 0, 0, 20, 10);
    let bottom_right = field_cell_hsv(210.0, 19, 9, 20, 10);
    assert!((top_left.h - 210.0).abs() < f64::EPSILON);
    assert!(top_left.s < 0.1 && top_left.v > 0.9);
    assert!(bottom_right.s > 0.9 && bottom_right.v < 0.1);
    assert_eq!(field_cell_hsv(0.0, 0, 0, 0, 0), Hsv::new(0.0, 0.0, 1.0));
}

#[test]
fn gradient_stop_drag_is_bounded_and_keeps_all_stops() {
    let mut stops: Vec<Rgba> = (0..16).map(|i| Rgba::from_rgb(i as u8, 0, 0)).collect();
    let target = reorder_gradient_stop(&mut stops, 2, 9);
    assert_eq!(target, 9);
    assert_eq!(stops.len(), 16);
    assert_eq!(stops[9].r, 2);
    assert_eq!(reorder_gradient_stop(&mut stops, 4, 99), 15);
    assert_eq!(gradient_stop_at(0.0, 16), 0);
    assert_eq!(gradient_stop_at(1.0, 16), 15);
    assert_eq!(gradient_stop_at(0.5, 16), 8);
}

#[test]
fn retired_ai_provider_ui_is_gone() {
    // Split needle so this regression test does not reintroduce the token it forbids.
    let needle = concat!("antig", "ravity");
    assert!(
        settings_search::catalog(
            &DockSettings::default(),
            true,
            &crate::search_widget_refs(),
            opentaskbar_platform::uri_protocol::is_supported(),
        )
        .iter()
        .all(|entry| {
            !entry.row_id.to_ascii_lowercase().contains(needle)
                && !entry.title.to_ascii_lowercase().contains(needle)
                && !entry.keywords.to_ascii_lowercase().contains(needle)
        })
    );
    assert!(ai_cli_sign_in_command(&format!("aiusage_{needle}")).is_none());
}

#[test]
fn runtime_settings_round_trip_through_the_persisted_schema() {
    let defaults = serde_json::to_value(DockSettings::default()).unwrap();
    for key in [
        "MagnificationExpandsDock",
        "ContentAlignment",
        "PreviewsEnabled",
        "FocusMinutes",
        "FocusBreakMinutes",
        "FocusSessions",
        "AwakeKeepDisplay",
        "AwakeDefaultMinutes",
        "WidgetDensityOverrides",
        "AiUsageRing",
        "DockWidthMode",
        "DockHeightMode",
        "DockTopGapUnit",
    ] {
        assert!(defaults.get(key).is_some(), "missing persisted key {key}");
    }

    let settings = DockSettings {
        focus_minutes: 42,
        focus_break_minutes: 9,
        focus_sessions: 6,
        awake_keep_display: false,
        awake_default_minutes: 180,
        dynamic_island_background_color: Some("#010203".to_owned()),
        ..Default::default()
    };
    let value = serde_json::to_value(&settings).unwrap();
    assert_eq!(value["FocusMinutes"], 42);
    assert_eq!(value["FocusBreakMinutes"], 9);
    assert_eq!(value["FocusSessions"], 6);
    assert_eq!(value["AwakeKeepDisplay"], false);
    assert_eq!(value["AwakeDefaultMinutes"], 180);
    assert_eq!(value["DynamicIslandBackgroundColor"], "#010203");
    assert_eq!(settings.dynamic_island_background_hex(), Some("#010203"));

    assert_eq!(super::FOCUS_MINUTES_MAX, 90);
    assert_eq!(super::FOCUS_BREAK_MINUTES_MAX, 30);
    assert_eq!(super::FOCUS_SESSIONS_MAX, 8);
}

#[test]
fn profile_snapshot_covers_full_field_contract() {
    use opentaskbar_core::settings::{DockPosition, DockWidthMode};

    let settings = DockSettings {
        position: DockPosition::Right,
        enabled_widgets: vec!["clock".to_owned()],
        user_unpinned_apps: vec!["hidden.exe".to_owned()],
        dock_width_mode: DockWidthMode::Pixels,
        dock_width_pixels: 240,
        theme_pack: "catppuccin".to_owned(),
        ..Default::default()
    };
    let profile = super::snapshot_profile(&settings, "Work".to_owned());
    assert_eq!(profile.position, DockPosition::Right);
    assert_eq!(profile.hidden_apps, ["hidden.exe"]);
    assert_eq!(profile.dock_width_pixels, Some(240));
    assert_eq!(profile.theme_pack.as_deref(), Some("catppuccin"));
    assert!(profile.launcher_hotkey.is_some() && profile.dock_hotkey.is_some());
    assert_eq!(profile.dock_item_order, [] as [std::string::String; 0]);

    let mut target = DockSettings::default();
    opentaskbar_core::settings::apply_full_profile(&mut target, &profile);
    assert_eq!(target.position, DockPosition::Right);
    assert!(target.is_widget_enabled("clock"));
    assert_eq!(target.dock_width_pixels, 240);
}

#[test]
fn update_startup_and_theme_use_wired_apis() {
    // Compile-time wiring checks: the Settings view calls these exact crate APIs. No source
    // text is inspected; an API rename fails to compile here.
    let _guard: fn() -> Result<Option<opentaskbar_platform::update::Release>, ()> =
        opentaskbar_platform::update::find_newer_packaged_guard;
    let _apply: fn(
        &opentaskbar_platform::update::DetailedRelease,
    ) -> opentaskbar_platform::update::UpdateOutcome =
        opentaskbar_platform::update::apply_with_elevation;
    let _set_enabled: fn(bool) -> Option<&'static str> =
        opentaskbar_platform::startup_registration::set_enabled;

    // Persisted theme tokens reach the live palette.
    let _guard = theme_test_guard();
    apply_token_overrides(TokenMap::new());
    let color = Rgba::from_rgb(11, 22, 33);
    let brush = build_brush(BrushMode::Solid, Hsv::from(color), color.a, 90.0, &[color]);
    let mut tokens = Map::new();
    tokens.insert("AccentBrush".to_owned(), brush_to_json(&brush));
    let mut settings = DockSettings::default();
    persist_theme_tokens(&mut settings, tokens);
    assert_eq!(
        opentaskbar_design::theme::ThemeManager::resolve("AccentBrush"),
        Some(TokenValue::Solid(color))
    );
    apply_token_overrides(TokenMap::new());

    // Startup toggles use set_enabled, verify with read(), and surface the error key.
    assert_eq!(
        resolve_startup_toggle(true, None, (true, None)),
        (true, None)
    );
    assert_eq!(
        resolve_startup_toggle(true, Some("StartupWriteError"), (false, None)),
        (false, Some("StartupWriteError"))
    );
    assert_eq!(
        resolve_startup_toggle(false, None, (true, Some("StartupReadError"))),
        (false, Some("StartupReadError"))
    );
    assert_eq!(
        resolve_startup_toggle(true, None, (false, None)),
        (false, Some("StartupWriteError")),
        "an unconfirmed write must not leave the switch in the requested position"
    );
}

#[test]
fn persist_theme_tokens_preserves_active_theme_pack_layer() {
    use opentaskbar_design::theme::apply_pack_tokens_to_palette;

    let _guard = theme_test_guard();
    apply_pack_tokens_to_palette(TokenMap::new());
    apply_token_overrides(TokenMap::new());

    let pack_surface = Rgba::from_rgb(24, 34, 44);
    let mut pack_tokens = TokenMap::new();
    pack_tokens.insert(
        "SurfaceBackground".to_owned(),
        TokenValue::Solid(pack_surface),
    );
    apply_pack_tokens_to_palette(pack_tokens);

    let accent = Rgba::from_rgb(99, 120, 240);
    let brush = build_brush(
        BrushMode::Solid,
        Hsv::from(accent),
        accent.a,
        90.0,
        &[accent],
    );
    let mut user_tokens = Map::new();
    user_tokens.insert("AccentBrush".to_owned(), brush_to_json(&brush));
    let mut settings = DockSettings::default();
    persist_theme_tokens(&mut settings, user_tokens);

    assert_eq!(
        opentaskbar_design::theme::ThemeManager::resolve("SurfaceBackground"),
        Some(TokenValue::Solid(pack_surface)),
        "persisting user token overrides must not wipe the active theme pack layer"
    );
    assert_eq!(
        opentaskbar_design::theme::ThemeManager::resolve("AccentBrush"),
        Some(TokenValue::Solid(accent))
    );

    apply_token_overrides(TokenMap::new());
    apply_pack_tokens_to_palette(TokenMap::new());
}

#[test]
fn parse_hex_color_accepts_rgb_and_argb() {
    assert_eq!(super::parse_hex_color("#112233"), Some(0x1122_33FF));
    assert_eq!(super::parse_hex_color("#80112233"), Some(0x1122_3380));
    assert_eq!(super::parse_hex_color("  #AA010203  "), Some(0x0102_03AA));
    assert_eq!(super::parse_hex_color("112233"), Some(0x1122_33FF));
    assert_eq!(super::parse_hex_color("#12345"), None);
    assert_eq!(super::parse_hex_color("#GGGGGG"), None);
}

#[test]
fn widget_has_card_drawer_matches_registry_settings_flag() {
    // Widgets whose drawer renders no widget-specific rows (the `_ => Vec::new()`
    // arm in `render_widget_inline_settings`): no gear button may be shown.
    // A new drawer arm must be added here as filled, never as empty.
    const EMPTY_DRAWER_WIDGETS: &[&str] = &["powermode", "stickynotes", "todo"];
    assert_eq!(opentaskbar_widgets::telemetry::AI_PROVIDERS.len(), 9);
    for provider in opentaskbar_widgets::telemetry::AI_PROVIDERS {
        assert!(
            super::widget_has_card_drawer(provider.id),
            "missing card drawer for AI provider {}",
            provider.id
        );
    }
    assert_eq!(opentaskbar_widgets::telemetry::ANALYTICS_PROVIDERS.len(), 3);
    for provider in opentaskbar_widgets::telemetry::ANALYTICS_PROVIDERS {
        assert!(
            super::widget_has_card_drawer(provider.id),
            "missing card drawer for analytics provider {}",
            provider.id
        );
    }
    assert_ne!(
        super::category_label("Developer"),
        "WidgetCategoryDeveloper"
    );
    for widget in opentaskbar_widgets_ui::catalog_widgets() {
        let expect_drawer = !EMPTY_DRAWER_WIDGETS.contains(&widget.id.as_ref())
            && !opentaskbar_widgets_ui::custom_widgets::is_custom(widget.id.as_ref());
        assert_eq!(
            super::widget_has_card_drawer(widget.id.as_ref()),
            expect_drawer,
            "drawer/gear mismatch for catalog widget {}",
            widget.id
        );
        assert_eq!(
            opentaskbar_widgets_ui::descriptor_for(widget.id.as_ref())
                .is_some_and(|w| w.has_settings),
            expect_drawer,
            "has_settings flag out of alignment for catalog widget {}",
            widget.id
        );
    }
    for id in EMPTY_DRAWER_WIDGETS {
        assert!(
            !super::widget_has_card_drawer(id),
            "{id} has an empty drawer and must not show a gear"
        );
    }
    // Custom widgets expose no built-in drawer rows either.
    assert!(!super::widget_has_card_drawer("custom_missing_widget"));
}

#[test]
fn sizing_ranges_match_core_validation() {
    use opentaskbar_core::settings::dock_metrics::{
        MAX_DOCK_SCALE, MAX_ICON_SCALE, MIN_DOCK_SCALE, MIN_ICON_SCALE,
    };

    for (dock_scale, dock_icon_scale) in [
        (MIN_DOCK_SCALE, MIN_ICON_SCALE),
        (MAX_DOCK_SCALE, MAX_ICON_SCALE),
    ] {
        let settings = DockSettings {
            dock_scale,
            dock_icon_scale,
            ..Default::default()
        };
        assert!(settings.validate().is_empty(), "{:?}", settings.validate());
    }
    let outside = DockSettings {
        dock_scale: MIN_DOCK_SCALE - 0.01,
        dock_icon_scale: MAX_ICON_SCALE + 0.01,
        ..Default::default()
    };
    let errors = outside.validate();
    assert!(errors.contains(&"DockScaleOutOfRange"), "{errors:?}");
    assert!(errors.contains(&"DockIconScaleOutOfRange"), "{errors:?}");
}

#[test]
fn size_controls_take_the_height_back_from_a_fixed_value() {
    use opentaskbar_core::settings::DockHeightMode;

    for mode in [
        DockHeightMode::Pixels,
        DockHeightMode::Percent,
        DockHeightMode::Fill,
    ] {
        let mut settings = DockSettings {
            dock_height_mode: mode,
            ..Default::default()
        };
        super::let_size_controls_set_height(&mut settings);
        assert_eq!(settings.dock_height_mode, DockHeightMode::Auto);
    }
}

#[test]
fn animation_sliders_cover_their_whole_range() {
    use crate::pages::themes::range_slider_position;
    use opentaskbar_core::settings::animation_limits as limits;

    for ((min, max), step) in [
        (limits::MAGNIFY_SIZE, 1),
        (limits::MAGNIFY_RANGE, 5),
        (limits::MAGNIFY_SPEED, 5),
        (limits::MAGNIFY_LIFT, 1),
        (limits::PRESS_DEPTH, 1),
        (limits::STRENGTH, 5),
        (limits::SPIN_STRENGTH, 100),
        (limits::EVENT_DURATION_MS, 20),
        (limits::TRANSITION_DURATION_MS, 20),
    ] {
        let (low, steps) = range_slider_position(min, (min, max), step);
        let (high, _) = range_slider_position(max, (min, max), step);
        assert_eq!((low, high), (0.0, 1.0), "{min}..{max}");
        // The last step lands exactly on the maximum.
        assert_eq!(
            min + (steps as i32 - 1) * step,
            max,
            "{min}..{max} by {step}"
        );
    }
}

#[test]
fn displays_page_sits_below_dynamic_island_in_top_navigation() {
    let di_pos = SettingsPage::TOP
        .iter()
        .position(|p| *p == SettingsPage::DynamicIsland)
        .expect("DynamicIsland must be in TOP");
    let displays_pos = SettingsPage::TOP
        .iter()
        .position(|p| *p == SettingsPage::Displays)
        .expect("Displays must be in TOP");
    assert_eq!(displays_pos, di_pos + 1);
    assert_ne!(SettingsPage::Displays.title(), "");
    assert_ne!(SettingsPage::Displays.description(), "");
    assert_eq!(
        SettingsPage::Displays.icon(),
        opentaskbar_design::icons::AppIcon::Monitor
    );
}

#[test]
fn unified_display_roles_selection_and_disconnect_fallback() {
    use crate::pages::displays::{resolve_selected_display_index, saved_target_disconnected};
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
        right: 4480,
        bottom: 1440,
        dpi_scale: 1.5,
        is_primary: false,
    };
    let monitors = vec![m1.clone(), m2.clone()];

    // Selecting m2 in the UI does not change target_display or dock role.
    let mut settings = DockSettings {
        target_display: None,
        show_on_all_monitors: false,
        mirror_main_dock: true,
        ..Default::default()
    };
    assert_eq!(
        resolve_selected_display_index(Some(r"\\.\DISPLAY2"), &monitors, &settings),
        Some(1)
    );
    assert_eq!(settings.target_display, None);
    // Assigning m2 as main dock while show_on_all_monitors is true.
    settings.target_display = Some(r"\\.\DISPLAY2".to_owned());
    settings.show_on_all_monitors = true;
    // Turning off mirror while preserving both monitors stays valid.
    settings.mirror_main_dock = false;
    // Disconnecting m2 falls back to primary m1 without erasing target_display.
    let single = vec![m1.clone()];
    assert_eq!(
        resolve_selected_display_index(Some(r"\\.\DISPLAY2"), &single, &settings),
        Some(0)
    );
    assert_eq!(
        saved_target_disconnected(&single, &settings).as_deref(),
        Some("DISPLAY2")
    );
    assert_eq!(settings.target_display.as_deref(), Some(r"\\.\DISPLAY2"));
    // Reconnecting m2 restores it as the main dock automatically.
    assert_eq!(saved_target_disconnected(&monitors, &settings), None);
}

#[test]
fn monitor_layout_handles_negative_coords_portrait_and_many_monitors() {
    use crate::pages::displays::compute_monitor_layout;
    use opentaskbar_platform::monitors::MonitorInfo;

    let left_portrait = MonitorInfo {
        handle: 1,
        device_name: r"\\.\DISPLAY1".to_owned(),
        stable_id: None,
        left: -1080,
        top: -420,
        right: 0,
        bottom: 1500,
        dpi_scale: 1.25,
        is_primary: false,
    };
    let center_primary = MonitorInfo {
        handle: 2,
        device_name: r"\\.\DISPLAY2".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
        dpi_scale: 1.0,
        is_primary: true,
    };
    let top_stacked = MonitorInfo {
        handle: 3,
        device_name: r"\\.\DISPLAY3".to_owned(),
        stable_id: None,
        left: 320,
        top: -1080,
        right: 2240,
        bottom: 0,
        dpi_scale: 1.5,
        is_primary: false,
    };
    let right_ultrawide = MonitorInfo {
        handle: 4,
        device_name: r"\\.\DISPLAY4".to_owned(),
        stable_id: None,
        left: 2560,
        top: 180,
        right: 6000,
        bottom: 1620,
        dpi_scale: 1.0,
        is_primary: false,
    };
    let monitors = vec![left_portrait, center_primary, top_stacked, right_ultrawide];
    let layout = compute_monitor_layout(&monitors, 680.0, 280.0);
    assert_eq!(layout.rects.len(), 4);

    // Every monitor stays inside the canvas and preserves its exact physical aspect ratio.
    for (mon, rect) in monitors.iter().zip(&layout.rects) {
        assert!(rect.width > 0.0 && rect.height > 0.0);
        assert!(rect.x >= 0.0 && rect.x + rect.width <= 680.0 + 0.5);
        assert!(rect.y >= 0.0 && rect.y + rect.height <= layout.canvas_height + 0.5);
        let mon_aspect = mon.width() as f32 / mon.height() as f32;
        let rect_aspect = rect.width / rect.height;
        assert!(
            (mon_aspect - rect_aspect).abs() < 0.01,
            "aspect ratio drifted for {}: expected {mon_aspect}, got {rect_aspect}",
            mon.device_name
        );
    }

    // Non-overlapping Windows monitor rects must never overlap in the preview.
    for i in 0..layout.rects.len() {
        for j in (i + 1)..layout.rects.len() {
            let a = layout.rects[i];
            let b = layout.rects[j];
            let overlaps = a.x < b.x + b.width - 0.1
                && a.x + a.width > b.x + 0.1
                && a.y < b.y + b.height - 0.1
                && a.y + a.height > b.y + 0.1;
            assert!(
                !overlaps,
                "preview rects {i} ({a:?}) and {j} ({b:?}) must not overlap"
            );
        }
    }

    // Relative geometry is preserved.
    assert!(layout.rects[0].x + layout.rects[0].width <= layout.rects[1].x + 0.5);
    assert!(layout.rects[2].y + layout.rects[2].height <= layout.rects[1].y + 0.5);
    assert!(layout.rects[1].x + layout.rects[1].width <= layout.rects[3].x + 0.5);

    // Single monitor and empty snapshots stay well-formed.
    assert_eq!(
        compute_monitor_layout(&[], 680.0, 280.0).rects,
        [] as [crate::pages::displays::MonitorPreviewRect; 0]
    );
    let single = compute_monitor_layout(&monitors[1..2], 680.0, 280.0);
    assert_eq!(single.rects.len(), 1);
    assert!(single.rects[0].width <= 320.5);
}

#[test]
fn dynamic_island_position_drag_presets_reset_and_legacy_compat() {
    use crate::pages::displays::{
        effective_island_horizontal_ratio, island_grab_offset_on_capsule, island_ratio_from_drag,
        preview_dock_bar_fraction,
    };
    use opentaskbar_core::settings::{DockEdge, DockWidthMode};
    use opentaskbar_platform::monitors::MonitorInfo;

    let mon = MonitorInfo {
        handle: 1,
        device_name: r"\\.\DISPLAY2".to_owned(),
        stable_id: None,
        left: 1920,
        top: 0,
        right: 4480,
        bottom: 1440,
        dpi_scale: 1.25,
        is_primary: false,
    };

    let mut settings = DockSettings::default();
    assert_eq!(effective_island_horizontal_ratio(&settings, &mon), 0.5);

    // Legacy custom position (dx without horizontalRatio) is honored.
    settings.set_dynamic_island_custom_position(&mon.device_name, &mon.device_name, 0.0, 0.0);
    assert_eq!(effective_island_horizontal_ratio(&settings, &mon), 0.0);

    // Explicit ratio overrides legacy offset and survives preset changes + reset.
    settings.set_dynamic_island_horizontal_ratio(&mon.device_name, &mon.device_name, 1.0);
    assert_eq!(effective_island_horizontal_ratio(&settings, &mon), 1.0);
    settings.clear_dynamic_island_custom_position(&mon.device_name);
    assert_eq!(effective_island_horizontal_ratio(&settings, &mon), 0.5);

    // Grabbing inside the capsule preserves the grab offset (no initial jump).
    let track_left = 100.0;
    let track_w = 240.0;
    let capsule_w = 60.0;
    let inset = 6.0;
    let grab = island_grab_offset_on_capsule(205.0, track_left, track_w, capsule_w, inset, 0.5);
    assert_eq!(grab, Some(15.0));
    assert_eq!(
        island_ratio_from_drag(205.0, track_left, track_w, capsule_w, inset, 15.0),
        0.5
    );
    assert_eq!(
        island_grab_offset_on_capsule(120.0, track_left, track_w, capsule_w, inset, 0.5),
        None
    );

    // Drag bounds clamp cleanly to [0.0, 1.0] accounting for capsule width & inset.
    assert_eq!(
        island_ratio_from_drag(20.0, track_left, track_w, capsule_w, inset, 30.0),
        0.0
    );
    assert_eq!(
        island_ratio_from_drag(220.0, track_left, track_w, capsule_w, inset, 30.0),
        0.5
    );
    assert_eq!(
        island_ratio_from_drag(500.0, track_left, track_w, capsule_w, inset, 30.0),
        1.0
    );
    assert_eq!(
        island_ratio_from_drag(f32::NAN, track_left, track_w, capsule_w, inset, 30.0),
        0.5
    );

    // Dock preview bar fraction reflects real DockWidthMode settings.
    settings.dock_width_mode = DockWidthMode::Auto;
    assert_eq!(
        preview_dock_bar_fraction(&settings, &mon, DockEdge::Bottom),
        0.56
    );
    settings.dock_width_mode = DockWidthMode::Fill;
    assert_eq!(
        preview_dock_bar_fraction(&settings, &mon, DockEdge::Bottom),
        0.92
    );
    settings.dock_width_mode = DockWidthMode::Percent;
    settings.dock_width_percent = 70;
    assert_eq!(
        preview_dock_bar_fraction(&settings, &mon, DockEdge::Bottom),
        0.70
    );
    settings.dock_width_mode = DockWidthMode::Fill;
    assert_eq!(
        preview_dock_bar_fraction(&settings, &mon, DockEdge::Left),
        0.92
    );
}

#[test]
fn widget_placement_targets_persist_with_canonical_widget_ids() {
    use std::collections::HashMap;

    let targets = [
        None,
        Some("dock:\\\\.\\DISPLAY2"),
        Some(opentaskbar_core::settings::DYNAMIC_ISLAND_ALL_DISPLAYS),
        Some("\\\\.\\DISPLAY2"),
        Some("both"),
        Some("both:\\\\.\\DISPLAY2"),
    ];
    for target in targets {
        let mut settings = DockSettings::default();
        settings.set_widget_enabled("clock", true);
        assert!(super::apply_widget_island_placement(
            &mut settings,
            "clock",
            target,
        ));
        let canonical = opentaskbar_core::settings::canonical_widget_setting_id("clock");
        let saved: DockSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(
            saved
                .dynamic_island_placements
                .get(&canonical)
                .map(String::as_str),
            target
        );
    }

    let unavailable = super::unavailable_widget_placement_label("both:\\\\.\\DISPLAY2");
    assert!(unavailable.contains("DISPLAY2"));
    assert!(unavailable.contains(loc::t(loc::Key::DynamicIslandDisplayDisconnected)));
    let uppercase_prefix = super::unavailable_widget_placement_label("BOTH:\\\\.\\DISPLAY2");
    assert_eq!(uppercase_prefix, unavailable);
    assert!(super::widget_placement_matches("all", "*"));

    let monitor1 = opentaskbar_platform::monitors::MonitorInfo {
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
    let monitors = vec![monitor1.clone()];
    let mut choices = super::widget_placement_choices(&monitors, &HashMap::new());
    super::preserve_unavailable_widget_placement(&mut choices, Some("all"));
    assert!(!choices.iter().any(|(value, label)| {
        value.as_deref() == Some("all")
            && label.contains(loc::t(loc::Key::DynamicIslandDisplayDisconnected))
    }));
    super::preserve_unavailable_widget_placement(&mut choices, Some(r"both:\\.\DISPLAY2"));
    assert!(choices.iter().any(|(value, label)| {
        value.as_deref() == Some(r"both:\\.\DISPLAY2") && label == &unavailable
    }));

    let reconnected = vec![
        monitor1,
        opentaskbar_platform::monitors::MonitorInfo {
            handle: 2,
            device_name: r"\\.\DISPLAY2".to_owned(),
            stable_id: None,
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
            dpi_scale: 1.0,
            is_primary: false,
        },
    ];
    let mut choices = super::widget_placement_choices(&reconnected, &HashMap::new());
    super::preserve_unavailable_widget_placement(&mut choices, Some(r"both:\\.\DISPLAY2"));
    assert_eq!(
        choices
            .iter()
            .filter(|(value, _)| value.as_deref() == Some(r"both:\\.\DISPLAY2"))
            .count(),
        1
    );
}

#[test]
fn display_snapshot_updates_independently_and_prefers_friendly_names() {
    use std::collections::HashMap;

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

    let mut current_monitors = vec![m1.clone()];
    let mut current_names = HashMap::new();
    assert!(!super::apply_display_snapshot(
        &mut current_monitors,
        &mut current_names,
        vec![m1.clone()],
        HashMap::new(),
    ));

    let mut names = HashMap::new();
    names.insert(r"\\.\display1".to_owned(), "DELL U2723QE".to_owned());
    assert!(super::apply_display_snapshot(
        &mut current_monitors,
        &mut current_names,
        vec![m1.clone(), m2.clone()],
        names,
    ));
    assert_eq!(current_monitors.len(), 2);
    assert_eq!(
        super::monitor_display_name(&m1, &current_names),
        "DELL U2723QE"
    );
    assert_eq!(super::monitor_display_name(&m2, &current_names), "DISPLAY2");
}

#[test]
fn final_review_fixes_drag_persistence_async_signal_disambiguation_full_width_and_redirect_parity()
{
    use std::collections::HashMap;
    use std::task::{Context, Poll, Waker};

    use crate::pages::displays::{
        island_grab_offset_on_capsule, island_ratio_from_drag, preview_dock_bar_fraction,
        resolve_drag_grab_offset,
    };
    use opentaskbar_core::settings::{DockEdge, DockShellStyle, DockWidthMode};
    use opentaskbar_platform::monitors::MonitorInfo;
    use opentaskbar_platform::monitors::resolve_effective_dynamic_island_displays;

    let m1 = MonitorInfo {
        handle: 1,
        device_name: r"\\.\DISPLAY1".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
        dpi_scale: 1.0,
        is_primary: true,
    };
    let m2 = MonitorInfo {
        handle: 2,
        device_name: r"\\.\DISPLAY2".to_owned(),
        stable_id: None,
        left: 2560,
        top: 0,
        right: 5120,
        bottom: 1440,
        dpi_scale: 1.0,
        is_primary: false,
    };
    let monitors = vec![m1.clone(), m2.clone()];

    // (1) Edge-grab offset persists across multiple simulated rerenders during drag.
    let track_left = 100.0;
    let track_w = 240.0;
    let capsule_w = 60.0;
    let inset = 6.0;
    // At ratio 0.5: capsule sits at [190..250]; grabbing near left edge (x = 194) gives offset 4.
    let edge_offset =
        island_grab_offset_on_capsule(194.0, track_left, track_w, capsule_w, inset, 0.5)
            .expect("edge grab must land inside capsule");
    assert_eq!(edge_offset, 4.0);
    let persisted_state = Some((m2.device_name.clone(), edge_offset));
    // Simulate 3 rerenders + drag moves: resolved grab offset stays 4.0 (never resets to 30.0).
    for (pointer_x, expected_ratio) in [(194.0, 0.5), (210.8, 0.6), (110.0, 0.0)] {
        let grab = resolve_drag_grab_offset(persisted_state.as_ref(), &m2.device_name, capsule_w);
        assert_eq!(grab, 4.0);
        assert_eq!(
            island_ratio_from_drag(pointer_x, track_left, track_w, capsule_w, inset, grab),
            expected_ratio
        );
    }

    // (2) Non-blocking native window signal coalesces independent changes and exits on close.
    use crate::window_chrome::{
        DeepLink, WindowChanges, clear_window_change_subscriber, next_window_change,
        notify_window_change, reset_window_change_signal, settings_view_test_guard,
    };
    let _window_guard = settings_view_test_guard();
    reset_window_change_signal();
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut fut = std::pin::pin!(next_window_change());
    assert_eq!(fut.as_mut().poll(&mut cx), Poll::Pending);
    let display = WindowChanges {
        display: true,
        theme: false,
        deep_link: None,
    };
    let theme = WindowChanges {
        display: false,
        theme: true,
        deep_link: None,
    };
    notify_window_change(display.clone());
    notify_window_change(display);
    notify_window_change(theme.clone());
    assert_eq!(
        fut.as_mut().poll(&mut cx),
        Poll::Ready(Some(WindowChanges {
            display: true,
            theme: true,
            deep_link: None,
        }))
    );
    let mut theme_future = std::pin::pin!(next_window_change());
    assert_eq!(theme_future.as_mut().poll(&mut cx), Poll::Pending);
    notify_window_change(theme.clone());
    assert_eq!(
        theme_future.as_mut().poll(&mut cx),
        Poll::Ready(Some(theme.clone()))
    );
    let mut deep_link_future = std::pin::pin!(next_window_change());
    assert_eq!(deep_link_future.as_mut().poll(&mut cx), Poll::Pending);
    let first_link = DeepLink::for_widget("clock").expect("clock widget must exist in catalog");
    let second_link = DeepLink::for_widget("crypto").expect("crypto widget must exist in catalog");
    notify_window_change(WindowChanges {
        display: false,
        theme: false,
        deep_link: Some(first_link),
    });
    notify_window_change(WindowChanges {
        display: true,
        theme: false,
        deep_link: Some(second_link.clone()),
    });
    notify_window_change(theme.clone());
    assert_eq!(
        deep_link_future.as_mut().poll(&mut cx),
        Poll::Ready(Some(WindowChanges {
            display: true,
            theme: true,
            deep_link: Some(second_link),
        }))
    );
    let mut fut2 = std::pin::pin!(next_window_change());
    assert_eq!(fut2.as_mut().poll(&mut cx), Poll::Pending);
    clear_window_change_subscriber();
    assert_eq!(fut2.as_mut().poll(&mut cx), Poll::Ready(None));
    reset_window_change_signal();

    // (3) Identical EDID model names produce distinct dropdown labels while keeping device_name IDs.
    let mut same_edid = HashMap::new();
    same_edid.insert(r"\\.\display1".to_owned(), "DELL U2723QE".to_owned());
    same_edid.insert(r"\\.\display2".to_owned(), "DELL U2723QE".to_owned());
    let choices = super::widget_placement_choices(&monitors, &same_edid);
    assert!(choices.iter().any(|(value, _)| value.is_none()));
    assert!(choices.iter().any(|(value, _)| {
        value.as_deref() == Some(opentaskbar_core::settings::DYNAMIC_ISLAND_ALL_DISPLAYS)
    }));
    assert!(
        choices
            .iter()
            .any(|(value, _)| value.as_deref() == Some("both"))
    );
    let m1_label = choices
        .iter()
        .find(|(val, _)| val.as_deref() == Some(r"\\.\DISPLAY1"))
        .map(|(_, lbl)| lbl.clone())
        .expect("m1 choice must exist");
    let m2_label = choices
        .iter()
        .find(|(val, _)| val.as_deref() == Some(r"\\.\DISPLAY2"))
        .map(|(_, lbl)| lbl.clone())
        .expect("m2 choice must exist");
    assert_ne!(m1_label, m2_label);
    assert!(m1_label.contains("DISPLAY1") && m1_label.contains("DELL U2723QE"));
    assert!(m2_label.contains("DISPLAY2") && m2_label.contains("DELL U2723QE"));
    // Each display also exposes a taskbar-only placement that stores `dock:<device>`.
    for monitor in &monitors {
        let dock_id = format!(
            "{}:{}",
            opentaskbar_core::dynamic_island::DOCK_DISPLAY_PLACEMENT_PREFIX,
            monitor.device_name
        );
        let dock_choice = choices
            .iter()
            .find(|(val, _)| val.as_deref() == Some(dock_id.as_str()))
            .map(|(_, lbl)| lbl.clone())
            .expect("per-dock placement choice must exist");
        assert!(dock_choice.contains(&monitor.display_label()));

        let both_id = format!("both:{}", monitor.device_name);
        assert!(
            choices
                .iter()
                .any(|(value, _)| value.as_deref() == Some(both_id.as_str()))
        );
    }

    // (4) Dock preview bar reflects DockShellStyle::FullWidthBar and shared effective_width.
    let mut full_bar_settings = DockSettings {
        dock_width_mode: DockWidthMode::Auto,
        dock_shell_style: DockShellStyle::FullWidthBar,
        ..Default::default()
    };
    assert_eq!(
        preview_dock_bar_fraction(&full_bar_settings, &m1, DockEdge::Bottom),
        0.92
    );
    full_bar_settings.dock_shell_style = DockShellStyle::FloatingPill;
    full_bar_settings.dock_width_mode = DockWidthMode::Pixels;
    full_bar_settings.dock_width_pixels = 1280;
    assert_eq!(
        preview_dock_bar_fraction(&full_bar_settings, &m1, DockEdge::Bottom),
        0.5
    );

    // (5) Effective Dynamic Island display resolution includes legacy redirects consistently.
    let mut redirect_settings = DockSettings {
        dynamic_island_enable: true,
        show_on_all_monitors: false,
        ..Default::default()
    };
    redirect_settings.set_dynamic_island_custom_position(
        &m1.device_name.to_ascii_lowercase(),
        &m2.device_name,
        40.0,
        0.0,
    );
    let effective = resolve_effective_dynamic_island_displays(&monitors, &redirect_settings, &[]);
    assert_eq!(effective.len(), 1);
    assert_eq!(effective[0].1.device_name, m2.device_name);
}

#[test]
fn widget_grid_columns_and_widths_adapt_to_viewport_and_font_scale() {
    use crate::pages::widgets::widget_grid_columns;
    for (width, columns) in [
        (470.0, 1),
        (471.0, 2),
        (718.0, 2),
        (719.0, 3),
        (1059.0, 3),
        (1060.0, 4),
    ] {
        assert_eq!(widget_grid_columns(width, 1.0), columns);
        assert_eq!(widget_grid_columns(width * 2.0, 2.0), columns);
    }
    assert_eq!(widget_grid_columns(f32::NAN, 1.0), 1);
    assert_eq!(widget_grid_columns(f32::INFINITY, 1.0), 1);
    assert_eq!(widget_grid_columns(732.0, 1.8), 1);
    assert_eq!(widget_grid_columns(1000.0, 1.8), 2);
}

#[test]
fn widget_cards_use_the_same_slot_width_for_every_row() {
    use crate::pages::widgets::widget_grid_layout;

    assert_eq!(widget_grid_layout(748.0, 1.25, false), (2, 367.0));
    assert_eq!(widget_grid_layout(748.0, 1.0, false), (3, 240.0));
    assert_eq!(widget_grid_layout(748.0, 1.8, false), (1, 748.0));
    assert_eq!(widget_grid_layout(748.0, 1.0, true), (1, 748.0));
    assert_eq!(widget_grid_layout(f32::INFINITY, 1.0, false), (1, 0.0));
}

#[test]
fn social_youtube_widget_exposes_glyph_search_entries_and_descriptions() {
    assert_ne!(widget_glyph("social_youtube"), FALLBACK_WIDGET_GLYPH);
    for key in ["SocialYoutubeChannelLabel", "SocialYoutubeApiKeyLabel"] {
        assert!(
            super::setting_description_key(key).is_some(),
            "missing description key for {key}"
        );
    }
    let entries = settings_search::catalog(
        &DockSettings::default(),
        true,
        &crate::search_widget_refs(),
        opentaskbar_platform::uri_protocol::is_supported(),
    );
    let yt_hits = settings_search::search(&entries, "youtube");
    assert!(
        yt_hits
            .iter()
            .any(|e| e.expand_widget.as_deref() == Some("social_youtube")
                || e.row_id == "widget-social_youtube"),
        "expected youtube search hit"
    );
}

#[test]
fn settings_section_deep_link_maps_every_section_to_its_page() {
    use opentaskbar_core::external_command::SettingsSection;

    assert_eq!(
        super::settings_page_for_section(SettingsSection::Dock),
        SettingsPage::Dock
    );
    assert_eq!(
        super::settings_page_for_section(SettingsSection::Widgets),
        SettingsPage::Widgets
    );
    assert_eq!(
        super::settings_page_for_section(SettingsSection::DynamicIsland),
        SettingsPage::DynamicIsland
    );
    assert_eq!(
        super::settings_page_for_section(SettingsSection::Preferences),
        SettingsPage::Preferences
    );
    // The `shortcuts` slug is a deep-link alias: Shortcuts is now a section
    // inside Preferences, so the alias must land there.
    assert_eq!(
        super::settings_page_for_section(SettingsSection::Shortcuts),
        SettingsPage::Preferences
    );
    assert_eq!(SettingsSection::Shortcuts.slug(), "shortcuts");
    assert_eq!(
        super::settings_page_for_section(SettingsSection::About),
        SettingsPage::About
    );
}

#[test]
fn finance_widgets_expose_category_glyph_and_drawer_targets() {
    // Pack 7 retired every fin_* widget: no finance setting rows are
    // rendered or searchable, and none of them expose a card drawer.
    // Retired ids fall back to the generic widget glyph.
    for id in [
        "fin_total_revenue",
        "fin_stripe",
        "fin_polar",
        "fin_lemon_squeezy",
        "fin_paddle",
        "fin_gumroad",
        "fin_dodo",
        "fin_shopify",
    ] {
        assert_eq!(widget_glyph(id), crate::FALLBACK_WIDGET_GLYPH);
        assert!(
            !crate::widget_has_card_drawer(id),
            "retired finance widget `{id}` must not expose a card drawer"
        );
    }
}

#[test]
fn ime_composition_updates_replace_the_marked_range_in_place() {
    use crate::SettingsView;
    // No composition yet: the update replaces the current selection.
    assert_eq!(SettingsView::ime_replacement_range(None, None, 3..3), 3..3);
    // GPUI passes None for every composition update; the tracked marked
    // range (previous composition text) is what gets replaced, so updates
    // like t -> ti -> tianqi never accumulate.
    assert_eq!(
        SettingsView::ime_replacement_range(None, Some(0..2), 2..2),
        0..2
    );
    // An explicit range from the platform wins over the tracked one.
    assert_eq!(
        SettingsView::ime_replacement_range(Some(1..4), Some(0..2), 2..2),
        1..4
    );
    // After inserting "tianqi" (6 units) at 0, the marked range covers it;
    // committing "天气" (2 UTF-16 units) replaces exactly that range.
    let marked = SettingsView::ime_marked_after(0, &(0..0), 6, 6).expect("marked range");
    assert_eq!(marked, 0..6);
    assert_eq!(
        SettingsView::ime_replacement_range(None, Some(marked.clone()), 6..6),
        marked
    );
    // A rejected edit (stepper validation) leaves no marked range behind.
    assert_eq!(SettingsView::ime_marked_after(3, &(0..0), 2, 3), None);
}

// Search-catalog <-> rendered-row parity (relocated from ui crate's
// settings_search tests; the scan reads app settings sources).
/// Collects every row id the settings UI can render: literal
/// `setting_row(Some(..))` / `highlight_target` first arguments across the
/// settings tree (plus the AI drawer's conditional `then_some` first-provider
/// row ids), the surface helpers' delegated ids, the Animations
/// event-card table and slider tuples, plus the dynamic developer/finance
/// field keys and per-widget card anchors.
fn rendered_row_ids() -> std::collections::HashSet<String> {
    fn collect(dir: &std::path::Path, src: &mut String) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                // `components/` is the GPUI design system, not rendered
                // settings rows; the original scan root was the settings
                // subtree only (now the crate root minus components/lib).
                if path.file_name().is_some_and(|name| name == "components") {
                    continue;
                }
                collect(&path, src);
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && path
                    .file_name()
                    .is_some_and(|name| name != "tests.rs" && name != "lib.rs")
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                src.push_str(&text);
                src.push('\n');
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut src = String::new();
    collect(&root, &mut src);
    assert!(
        !src.is_empty(),
        "settings sources must be found for the scan"
    );

    let mut ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let first_quoted = |rest: &str| -> Option<String> {
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('"')?;
        let id = rest.split('"').next()?;
        Some(id.to_owned())
    };
    for (offset, _) in src.match_indices("highlight_target(") {
        if let Some(id) = first_quoted(&src[offset + "highlight_target(".len()..]) {
            ids.insert(id);
        }
    }
    // Searchable rows pass `Some("RowId")` (or a conditional `then_some("RowId")`
    // for the AI drawer's first-provider-only rows) as the first argument; the
    // `Some(` may sit on the next line after `setting_row(` once formatted.
    for (offset, _) in src.match_indices("setting_row(") {
        let after = src[offset + "setting_row(".len()..].trim_start();
        let Some(after) = after.strip_prefix("Some(") else {
            continue;
        };
        if let Some(id) = first_quoted(after) {
            ids.insert(id);
        }
    }
    for (offset, _) in src.match_indices(".then_some(") {
        if let Some(id) = first_quoted(&src[offset + ".then_some(".len()..]) {
            ids.insert(id);
        }
    }
    // `list_editor_rows` delegates its header row to `setting_row`; the
    // header id is its third argument (`Some("RowId")` or `None`).
    for (offset, _) in src.match_indices("list_editor_rows(") {
        let after = &src[offset + "list_editor_rows(".len()..];
        if let Some(arg) = after.split(',').nth(2)
            && let Some(arg) = arg.trim_start().strip_prefix("Some(")
            && let Some(id) = first_quoted(arg)
        {
            ids.insert(id);
        }
    }
    for (marker, arg_index) in [("surface_row(", 3usize), ("surface_opacity_row(", 2usize)] {
        for (offset, _) in src.match_indices(marker) {
            let after = &src[offset + marker.len()..];
            if let Some(arg) = after.split(',').nth(arg_index)
                && let Some(id) = first_quoted(arg)
            {
                ids.insert(id);
            }
        }
    }
    for marker in [
        "effect_row: \"",
        "strength_row: \"",
        "duration_row: \"",
        "repeat_row: \"",
    ] {
        for (offset, _) in src.match_indices(marker) {
            let after = &src[offset + marker.len()..];
            if let Some(id) = after.split('"').next()
                && !id.is_empty()
            {
                ids.insert(id.to_owned());
            }
        }
    }
    // Social follower handle rows bind their per-widget ids through a
    // `match wid` row_id variable instead of a literal Some(...) argument.
    for (offset, _) in src.match_indices("=> \"SocialHandleLabel") {
        let after = &src[offset + 4..];
        if let Some(id) = after.split('"').next()
            && !id.is_empty()
        {
            ids.insert(id.to_owned());
        }
    }
    // Border rows bind through the `border_target` match on the loop index.
    for (offset, _) in src.match_indices("\"SurfaceBorder") {
        let after = &src[offset + 1..];
        if let Some(id) = after.split('"').next()
            && !id.is_empty()
        {
            ids.insert(id.to_owned());
        }
    }
    for (offset, _) in src.match_indices("self.animation_slider(") {
        let after = &src[offset + "self.animation_slider(".len()..];
        if let Some(id) = after
            .trim_start()
            .strip_prefix('(')
            .map(str::trim_start)
            .and_then(|s| s.strip_prefix('"'))
            .and_then(|s| s.split('"').next())
            && !id.is_empty()
        {
            ids.insert(id.to_owned());
        }
    }
    for widget in opentaskbar_widgets::telemetry::DeveloperWidget::ALL {
        if let Some(key) = widget.secret_key() {
            ids.insert(key.to_owned());
        }
    }
    for id in crate::DEVELOPER_ACCOUNT_FIELDS {
        ids.insert(id.to_owned());
    }
    for widget in opentaskbar_widgets_ui::catalog_widgets() {
        ids.insert(format!("widget-{}", widget.id));
    }
    // Widget extras bind their rows through `insight_row_id`.
    for insight in opentaskbar_core::settings::WidgetInsight::ALL {
        ids.insert(insight.key().to_owned());
    }
    ids.insert("FinancePriceAlerts:Stock".to_owned());
    ids
}

/// Settings under which every conditionally rendered row is on screen
/// (side dock with explicit sizes, in-widgets start button, general density
/// scope with an active widget, and non-empty animation effects).
#[allow(clippy::field_reassign_with_default)] // fixture builder: tweak fields on the default
fn search_test_settings() -> DockSettings {
    use opentaskbar_core::settings::{
        AppearEffect, DockEdge, DockHeightMode, DockWidthMode, IconEffect, StartButtonPlacement,
        VanishEffect,
    };
    let mut settings = DockSettings::default();
    settings.edge = DockEdge::Left;
    settings.dock_width_mode = DockWidthMode::Pixels;
    settings.dock_height_mode = DockHeightMode::Pixels;
    settings.start_placement = StartButtonPlacement::InWidgets;
    settings.set_widget_enabled("clock", true);
    settings.icon_animations.mouseover.effect = IconEffect::Hop;
    settings.icon_animations.launch.effect = IconEffect::Bounce;
    settings.icon_animations.restore.effect = IconEffect::Pulse;
    settings.icon_animations.attention.effect = IconEffect::Shake;
    settings.icon_animations.appear.effect = AppearEffect::GrowRise;
    settings.icon_animations.vanish.effect = VanishEffect::ShrinkFade;
    settings.icon_animations.mouseover_loops = false;
    settings
}

#[test]
fn catalog_matches_rendered_rows() {
    // Rendered anchors that are intentionally not catalogued: duplicate
    // wrappers around a row the catalog already jumps to, and the
    // DisplayCare heading strip (a label, not a setting).
    const RENDER_ONLY: &[&str] = &[
        "DockOpacity",
        "SurfaceOpacityLabel:Menu",
        "SurfaceTrueBlack",
    ];
    // Packaging-gated update/URI rows are catalogued under the same gate the
    // renderer uses, so exactly one side of each pair is allowlisted here.
    let packaged = opentaskbar_platform::app_identity::is_packaged();
    let mut render_only: Vec<&str> = RENDER_ONLY.to_vec();
    if packaged {
        render_only.extend(["CheckUpdatesSetting", "AutoUpdateSetting"]);
    } else {
        render_only.push("StoreUpdates");
    }
    if !(opentaskbar_platform::uri_protocol::is_supported() || packaged) {
        render_only.push("UriProtocolRegistration");
    }
    let entries = settings_search::catalog(
        &search_test_settings(),
        true,
        &crate::search_widget_refs(),
        opentaskbar_platform::uri_protocol::is_supported(),
    );
    let mut catalog_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for entry in &entries {
        assert!(
            catalog_ids.insert(entry.row_id.as_str()),
            "duplicate search catalog row_id '{}'",
            entry.row_id
        );
    }
    let rendered = rendered_row_ids();
    for entry in &entries {
        assert!(
            rendered.contains(&entry.row_id),
            "catalog row_id '{}' is never rendered",
            entry.row_id
        );
    }
    for id in &rendered {
        assert!(
            catalog_ids.contains(id.as_str()) || render_only.contains(&id.as_str()),
            "rendered row_id '{id}' has no search catalog entry"
        );
    }
    // The retired Themes-side animation duplicates must not resurface.
    for retired in ["Animations", "Magnification", "AnimationFpsCap"] {
        assert!(
            !catalog_ids.contains(retired),
            "retired duplicate catalog row_id '{retired}' is back"
        );
    }
    let fps: Vec<_> = entries
        .iter()
        .filter(|entry| entry.row_id == "AnimationFps")
        .collect();
    assert_eq!(fps.len(), 1, "exactly one FPS catalog entry may exist");
    assert!(matches!(fps[0].page, SettingsPage::Themes));
}

#[test]
fn deep_link_payload_round_trip_and_validation() {
    use crate::window_chrome::{
        DeepLink, MAX_DEEP_LINK_UTF16_UNITS, encode_deep_link_payload, parse_deep_link_bytes,
        parse_deep_link_payload,
    };
    use opentaskbar_core::external_command::SettingsSection;

    let to_utf16 = |s: &str| -> Vec<u16> { s.encode_utf16().collect() };
    let to_le_bytes = |units: &[u16]| -> Vec<u8> {
        let mut bytes = Vec::with_capacity(units.len() * 2);
        for &u in units {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        bytes
    };

    // Empty link encodes to empty buffer and rejects empty inputs.
    assert_eq!(
        encode_deep_link_payload(&DeepLink::default()),
        Vec::<u16>::new()
    );
    assert_eq!(parse_deep_link_payload(&[]), None);
    assert_eq!(parse_deep_link_bytes(&[]), None);

    // Oversized (> 512 UTF-16 code units / > 1024 bytes) rejected.
    let oversized_str = format!(
        "v1\nwidget=clock\npad={}",
        "a".repeat(MAX_DEEP_LINK_UTF16_UNITS)
    );
    let oversized_units = to_utf16(&oversized_str);
    assert!(oversized_units.len() > MAX_DEEP_LINK_UTF16_UNITS);
    assert_eq!(parse_deep_link_payload(&oversized_units), None);
    assert_eq!(parse_deep_link_bytes(&to_le_bytes(&oversized_units)), None);

    // Odd byte length rejected.
    let widget_only = DeepLink::for_widget("crypto").expect("crypto widget must exist");
    let valid_units = encode_deep_link_payload(&widget_only);
    let mut odd_bytes = to_le_bytes(&valid_units);
    odd_bytes.push(0x00);
    assert_eq!(parse_deep_link_bytes(&odd_bytes), None);

    // Embedded NUL and wrong version header rejected.
    let mut with_nul = valid_units.clone();
    with_nul.push(0);
    assert_eq!(parse_deep_link_payload(&with_nul), None);
    assert_eq!(parse_deep_link_payload(&to_utf16("v2\nwidget=clock")), None);

    // Unknown keys and unknown widget IDs safely ignored -> None when nothing valid remains.
    assert_eq!(parse_deep_link_payload(&to_utf16("v1\nfoo=bar")), None);
    assert_eq!(
        parse_deep_link_payload(&to_utf16("v1\nwidget=does_not_exist")),
        None
    );
    assert_eq!(
        parse_deep_link_payload(&to_utf16("v1\nsection=not_a_section")),
        None
    );

    // Unknown keys alongside a valid widget are ignored without dropping the valid target.
    assert_eq!(
        parse_deep_link_payload(&to_utf16("v1\nextra=ignored\nwidget=Weather\nfoo=bar")),
        Some(DeepLink {
            widget: Some("weather".to_owned()),
            section: None,
        })
    );

    // Widget-only round-trip.
    assert_eq!(
        parse_deep_link_payload(&valid_units),
        Some(widget_only.clone())
    );
    assert_eq!(
        parse_deep_link_bytes(&to_le_bytes(&valid_units)),
        Some(widget_only.clone())
    );

    // Section-only round-trip.
    let section_only = DeepLink::for_section(SettingsSection::Animations);
    let section_units = encode_deep_link_payload(&section_only);
    assert_eq!(
        parse_deep_link_payload(&section_units),
        Some(section_only.clone())
    );
    assert_eq!(
        parse_deep_link_bytes(&to_le_bytes(&section_units)),
        Some(section_only.clone())
    );

    // Both widget and section together round-trip.
    let both = DeepLink {
        widget: Some("crypto".to_owned()),
        section: Some(SettingsSection::Widgets),
    };
    let both_units = encode_deep_link_payload(&both);
    assert_eq!(parse_deep_link_payload(&both_units), Some(both.clone()));
    assert_eq!(
        parse_deep_link_bytes(&to_le_bytes(&both_units)),
        Some(both.clone())
    );

    // CLI parser handles both `--settings-widget` and `--settings-section`.
    assert_eq!(
        DeepLink::from_cli_args(["--settings", "--settings-widget", "Crypto"]),
        widget_only
    );
    assert_eq!(
        DeepLink::from_cli_args([
            "--settings",
            "--settings-widget=crypto",
            "--settings-section=widgets",
        ]),
        both
    );
}

#[test]
fn chip_preview_renderer_is_dropped_before_d2d_and_spatial_glass_teardown() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct MockChipPreviewRenderer {
        dropped: Arc<AtomicBool>,
    }

    impl Drop for MockChipPreviewRenderer {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    impl super::ChipPreviewRenderer for MockChipPreviewRenderer {
        fn paint_widget_chip(
            &self,
            _spec: &opentaskbar_ui::chip_spec::WidgetChipSpec,
            _data: &opentaskbar_ui::chip_spec::ChipPaintData,
            _width: f32,
            _height: f32,
            _scale: f32,
            _is_dark: bool,
            _border_color: Option<opentaskbar_design::Rgb>,
            _border_thickness: f32,
            _chrome: opentaskbar_ui::chip_spec::ChipChrome,
        ) -> windows::core::Result<image::RgbaImage> {
            Ok(image::RgbaImage::new(1, 1))
        }
    }

    let dropped = Arc::new(AtomicBool::new(false));
    super::install_chip_preview_renderer(Arc::new(MockChipPreviewRenderer {
        dropped: Arc::clone(&dropped),
    }));
    assert!(super::chip_preview_renderer().is_some());

    super::release_chip_preview_renderer();
    assert!(super::chip_preview_renderer().is_none());
    assert!(
        dropped.load(Ordering::SeqCst),
        "chip preview renderer must be dropped immediately on release"
    );

    let lib_source = include_str!("lib.rs");
    let drop_pos = lib_source.find("impl Drop for SettingsTeardownGuard");
    assert!(drop_pos.is_some());
    if let Some(start) = drop_pos {
        let drop_body = &lib_source[start..];
        let renderer_pos = drop_body.find("release_chip_preview_renderer();");
        let d2d_pos = drop_body.find("opentaskbar_design::d2d::release_thread_resources();");
        let glass_thread_pos =
            drop_body.find("opentaskbar_design::spatial_glass::release_thread_resources();");
        let glass_shared_pos =
            drop_body.find("opentaskbar_design::spatial_glass::release_shared_resources();");
        assert!(renderer_pos.is_some() && d2d_pos.is_some());
        assert!(glass_thread_pos.is_some() && glass_shared_pos.is_some());
        assert!(renderer_pos < d2d_pos);
        assert!(d2d_pos < glass_thread_pos);
        assert!(glass_thread_pos < glass_shared_pos);
    }
    assert!(
        lib_source.contains("let _teardown_guard = SettingsTeardownGuard;"),
        "run_settings_window must arm SettingsTeardownGuard"
    );
}

#[test]
fn floating_save_bar_pill_occludes_only_when_visible() {
    let src = include_str!("render.rs");
    let pill_start = src
        .find("let pill = div()")
        .expect("floating save bar `pill` must exist in render.rs");
    let after_pill = &src[pill_start..];
    let wrapper_rel = after_pill
        .find("let wrapper = div()")
        .expect("floating save bar `wrapper` must follow `pill`");
    let pill_block = &after_pill[..wrapper_rel];
    assert!(
        pill_block.contains("btn-settings-save") && pill_block.contains("btn-settings-cancel"),
        "expected `pill` block to host Save and Cancel buttons"
    );
    assert!(
        pill_block.contains(".when(want_bar, |bar| bar.occlude())"),
        "floating save bar `pill` must gate `.occlude()` on `want_bar` so underlying `inert()` rows do not swallow Save/Cancel clicks while visible"
    );

    let after_wrapper = &after_pill[wrapper_rel..];
    let floating_rel = after_wrapper
        .find("let floating =")
        .expect("floating save bar `floating` must follow `wrapper`");
    let wrapper_block = &after_wrapper[..floating_rel];
    assert!(
        !wrapper_block.contains(".occlude()"),
        "full-width save bar `wrapper` must not occlude underlying controls outside the pill"
    );
}
#[gpui::test]
fn floating_save_bar_occlude_blocks_inert_capture_only_when_visible(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{Context, Modifiers, Window, div, point};

    struct SaveBarOverlayHarness {
        want_bar: bool,
        inert_background: bool,
        save_clicks: usize,
        underneath_clicks: usize,
    }

    impl gpui::Render for SaveBarOverlayHarness {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let want_bar = self.want_bar;
            let background = if self.inert_background {
                div()
                    .size_full()
                    .capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
                    .capture_any_mouse_up(|_, _, cx| cx.stop_propagation())
                    .into_any_element()
            } else {
                div()
                    .id("underneath-control")
                    .size_full()
                    .on_click(cx.listener(|this, _, _, _| {
                        this.underneath_clicks += 1;
                    }))
                    .into_any_element()
            };

            let pill = div()
                .w(px(200.0))
                .h(px(48.0))
                .when(want_bar, gpui::InteractiveElement::occlude)
                .child(
                    div()
                        .id("btn-settings-save")
                        .size_full()
                        .when(want_bar, |btn| {
                            btn.on_click(cx.listener(|this, _, _, _| {
                                this.save_clicks += 1;
                            }))
                        }),
                );

            div()
                .relative()
                .w(px(300.0))
                .h(px(120.0))
                .child(background)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(16.0))
                        .flex()
                        .justify_center()
                        .child(pill),
                )
        }
    }

    let (harness, cx) = cx.add_window_view(|_, _| SaveBarOverlayHarness {
        want_bar: true,
        inert_background: true,
        save_clicks: 0,
        underneath_clicks: 0,
    });
    cx.run_until_parked();

    // Center of the pill (x=150, y=120 - 16 - 24 = 80).
    let pill_center = point(px(150.0), px(80.0));

    // When visible over an `inert()` row, `.occlude()` prevents the underlying
    // capture_any_mouse_down/up listeners from swallowing the Save click.
    cx.simulate_click(pill_center, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| harness.read(app).save_clicks),
        1,
        "visible save bar pill must receive Save click even over an inert() background"
    );

    // When hidden (`want_bar == false`), the unoccluded pill must not block
    // clicks to interactive controls underneath.
    harness.update(cx, |this, cx| {
        this.want_bar = false;
        this.inert_background = false;
        cx.notify();
    });
    cx.run_until_parked();

    cx.simulate_click(pill_center, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| harness.read(app).save_clicks),
        1,
        "hidden save bar pill must not trigger Save"
    );
    assert_eq!(
        cx.update(|_, app| harness.read(app).underneath_clicks),
        1,
        "hidden save bar pill must not occlude underlying controls"
    );
}

#[gpui::test]
fn settings_button_helper_fires_clicks_only_when_enabled(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{Context, Modifiers, Window, div, point, px};
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::components::{ButtonVariant, UiTheme, button_with_state};

    struct ButtonStateHarness {
        theme: UiTheme,
        enabled_clicks: Rc<Cell<usize>>,
        disabled_clicks: Rc<Cell<usize>>,
    }

    impl gpui::Render for ButtonStateHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = self.theme;
            let enabled_clicks = self.enabled_clicks.clone();
            let disabled_clicks = self.disabled_clicks.clone();
            let enabled = button_with_state(
                "btn-state-enabled",
                &theme,
                "Save settings",
                ButtonVariant::Primary,
                true,
                move |_, _, _| enabled_clicks.set(enabled_clicks.get() + 1),
            );
            let disabled = button_with_state(
                "btn-state-disabled",
                &theme,
                "Save settings",
                ButtonVariant::Secondary,
                false,
                move |_, _, _| disabled_clicks.set(disabled_clicks.get() + 1),
            );
            div()
                .size_full()
                .child(
                    div()
                        .id("enabled-slot")
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(240.0))
                        .h(px(32.0))
                        .child(enabled),
                )
                .child(
                    div()
                        .id("disabled-slot")
                        .absolute()
                        .left_0()
                        .top(px(40.0))
                        .w(px(240.0))
                        .h(px(32.0))
                        .child(disabled),
                )
        }
    }

    let (harness, cx) = cx.add_window_view(|_, _| ButtonStateHarness {
        theme: UiTheme::new(false),
        enabled_clicks: Rc::new(Cell::new(0)),
        disabled_clicks: Rc::new(Cell::new(0)),
    });
    cx.run_until_parked();

    cx.simulate_click(point(px(60.0), px(16.0)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| harness.read(app).enabled_clicks.get()),
        1,
        "production enabled button helper must fire its on_click handler"
    );

    cx.simulate_click(point(px(60.0), px(56.0)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| harness.read(app).disabled_clicks.get()),
        0,
        "production disabled button helper must swallow clicks without firing on_click"
    );
    assert_eq!(
        cx.update(|_, app| harness.read(app).enabled_clicks.get()),
        1,
        "clicking the disabled button must not leak onto the enabled one"
    );
}

#[gpui::test]
fn settings_button_with_focus_activates_on_enter_and_space_keyboard_clicks(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::prelude::*;
    use gpui::{Context, Window, div, px};
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::components::{ButtonVariant, UiTheme, button_with_focus};

    struct ButtonFocusHarness {
        theme: UiTheme,
        enabled_handle: gpui::FocusHandle,
        enabled_clicks: Rc<Cell<usize>>,
        disabled_handle: gpui::FocusHandle,
        disabled_clicks: Rc<Cell<usize>>,
    }

    impl gpui::Render for ButtonFocusHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = self.theme;
            let enabled_clicks = self.enabled_clicks.clone();
            let disabled_clicks = self.disabled_clicks.clone();
            let enabled = button_with_focus(
                "btn-focus-enabled",
                &theme,
                "Apply",
                ButtonVariant::Primary,
                true,
                self.enabled_handle.clone(),
                move |_, _, _| enabled_clicks.set(enabled_clicks.get() + 1),
            );
            let disabled = button_with_focus(
                "btn-focus-disabled",
                &theme,
                "Apply",
                ButtonVariant::Secondary,
                false,
                self.disabled_handle.clone(),
                move |_, _, _| disabled_clicks.set(disabled_clicks.get() + 1),
            );
            div()
                .size_full()
                .child(
                    div()
                        .id("focus-enabled-slot")
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(240.0))
                        .h(px(32.0))
                        .child(enabled),
                )
                .child(
                    div()
                        .id("focus-disabled-slot")
                        .absolute()
                        .left_0()
                        .top(px(40.0))
                        .w(px(240.0))
                        .h(px(32.0))
                        .child(disabled),
                )
        }
    }

    // GPUI turns Enter/Space into a click on key release, and
    // `simulate_keystrokes` only sends key down, so send the full press.
    fn press_activation_key(cx: &mut gpui::VisualTestContext, key: &'static str) {
        let keystroke = gpui::Keystroke {
            key: key.into(),
            ..Default::default()
        };
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(gpui::KeyUpEvent { keystroke });
    }

    let (harness, cx) = cx.add_window_view(|_, cx| ButtonFocusHarness {
        theme: UiTheme::new(false),
        enabled_handle: cx.focus_handle(),
        enabled_clicks: Rc::new(Cell::new(0)),
        disabled_handle: cx.focus_handle(),
        disabled_clicks: Rc::new(Cell::new(0)),
    });
    cx.run_until_parked();

    let enabled_handle = cx.update(|_, app| harness.read(app).enabled_handle.clone());
    cx.update(|window, cx| window.focus(&enabled_handle, cx));
    cx.run_until_parked();

    press_activation_key(cx, "enter");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| harness.read(app).enabled_clicks.get()),
        1,
        "focused production button must activate on Enter"
    );

    press_activation_key(cx, "space");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| harness.read(app).enabled_clicks.get()),
        2,
        "focused production button must activate on Space"
    );

    let disabled_handle = cx.update(|_, app| harness.read(app).disabled_handle.clone());
    cx.update(|window, cx| window.focus(&disabled_handle, cx));
    cx.run_until_parked();

    press_activation_key(cx, "enter");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| harness.read(app).disabled_clicks.get()),
        0,
        "disabled production button must not activate from keyboard focus"
    );
}

#[gpui::test]
fn settings_dropdown_enter_selection_fires_only_the_highlighted_option(
    cx: &mut gpui::TestAppContext,
) {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::prelude::*;
    use gpui::{Context, FocusHandle, Window, div};

    use crate::components::{
        DropdownOption, SearchableDropdownHandlers, SearchableDropdownState, UiTheme,
        searchable_dropdown,
    };

    let counters: Vec<_> = (0..4).map(|_| Rc::new(Cell::new(0usize))).collect();
    let options: Vec<DropdownOption> = [
        ("Istanbul", 0),
        ("Ankara", 1),
        ("Izmir", 2),
        ("Istanbul Airport", 3),
    ]
    .into_iter()
    .map(|(label, index)| {
        let counter = counters[index].clone();
        DropdownOption {
            label: label.into(),
            flag_path: None,
            glyph: None,
            selected: index == 0,
            on_select: Rc::new(move |_, _| counter.set(counter.get() + 1)),
        }
    })
    .collect();

    let mut state = SearchableDropdownState::new();
    state.set_query("istanbul".to_string());
    let filtered = state.filtered_indices(&options);
    assert_eq!(filtered, vec![0, 3], "query must match both Istanbul rows");

    // Arrow navigation moves inside the *filtered* list and clamps at both ends.
    state.move_active(5, filtered.len());
    assert_eq!(state.active, 1);
    state.move_active(-9, filtered.len());
    assert_eq!(state.active, 0);

    struct DropdownEnterHarness {
        theme: UiTheme,
        state: SearchableDropdownState,
        focus: FocusHandle,
        options: Vec<DropdownOption>,
    }

    impl gpui::Render for DropdownEnterHarness {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let entity = cx.entity();
            let handlers = SearchableDropdownHandlers {
                on_toggle: Rc::new(|_, _| {}),
                on_key_down: Rc::new(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                    let delta = match event.keystroke.key.as_str() {
                        "up" => -1,
                        "down" => 1,
                        _ => return,
                    };
                    let len = this.state.filtered_indices(&this.options).len();
                    this.state.move_active(delta, len);
                    cx.notify();
                })),
                on_close: Rc::new(|_, _| {}),
                active: Rc::new(move |app: &mut gpui::App| entity.read(app).state.active),
            };
            div().size_full().child(searchable_dropdown(
                "test-ddl-enter",
                &self.theme,
                true,
                &self.state,
                &self.focus,
                &self.options,
                "Search",
                "No results",
                handlers,
            ))
        }
    }

    let (harness, cx) = cx.add_window_view(|_, cx| DropdownEnterHarness {
        theme: UiTheme::new(false),
        state,
        focus: cx.focus_handle(),
        options: options.clone(),
    });
    cx.run_until_parked();

    // Real event path: focus the search input, press Enter, and the component
    // must fire only the highlighted filtered option's on_select.
    let focus = cx.update(|_, app| harness.read(app).focus.clone());
    cx.update(|window, cx| window.focus(&focus, cx));
    cx.run_until_parked();

    for (key, expected) in [("down", 1), ("up", 0), ("down", 1)] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(cx.update(|_, app| harness.read(app).state.active), expected);
        assert!(counters.iter().all(|counter| counter.get() == 0));
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let highlighted = 3; // filtered[active] with active == 1
    assert_eq!(
        counters[highlighted].get(),
        1,
        "Enter must fire the highlighted filtered option's on_select"
    );
    assert_eq!(
        counters.iter().map(|c| c.get()).sum::<usize>(),
        1,
        "Enter selection must fire exactly one option handler"
    );

    // A fresh query resets the highlight to the first filtered row.
    harness.update(cx, |this, cx| {
        this.state.set_query("ankara".to_string());
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        let this = harness.read(app);
        assert_eq!(this.state.active, 0);
        assert_eq!(
            this.state.filtered_indices(&this.options),
            vec![1],
            "a fresh query must re-filter to only the matching rows"
        );
    });
}

/// Regression for the plainui `Slider` keyboard path: `setting_slider` wraps the
/// step callback in an `Rc` that the `on_change` closure reuses, so a key held
/// across frames (or several arrow presses) must invoke `on_step` once per
/// step without moving out of the captured callback (E0507).
#[gpui::test]
fn settings_slider_keyboard_repeat_fires_on_step_for_every_arrow_press(
    cx: &mut gpui::TestAppContext,
) {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::prelude::*;
    use gpui::{Entity, FocusHandle, div, px};

    use crate::SettingsView;
    use crate::components::UiTheme;

    const SLIDER_ID: &str = "test-slider-kb";
    let _window_guard = crate::window_chrome::settings_view_test_guard();

    struct SliderHost {
        view: Entity<SettingsView>,
        focus: FocusHandle,
        steps: Rc<RefCell<Vec<usize>>>,
        ratio: Rc<std::cell::Cell<f32>>,
    }

    impl gpui::Render for SliderHost {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let steps = self.steps.clone();
            let ratio = self.ratio.clone();
            let slider = self.view.update(cx, |view, cx| {
                let t = UiTheme::for_settings_background(
                    false,
                    view.settings.settings_background,
                    view.settings.settings_opacity,
                );
                let steps = steps.clone();
                // The slider is controlled: like a real setting, the handler
                // stores the new value so the next render starts from it.
                let current = ratio.get();
                let ratio = ratio.clone();
                view.setting_slider(
                    SLIDER_ID,
                    &t,
                    current,
                    4,
                    "Opacity",
                    move |_, index, _, cx| {
                        steps.borrow_mut().push(index);
                        ratio.set(index as f32 / 3.0);
                        cx.notify();
                    },
                    cx,
                )
            });
            div().size_full().track_focus(&self.focus).child(slider)
        }
    }

    let steps = Rc::new(RefCell::new(Vec::new()));
    let (host, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| {
            SettingsView::new_with_recovery(
                DockSettings::default(),
                None,
                gpui::size(px(960.0), px(720.0)),
                window,
                cx,
            )
        });
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        SliderHost {
            view,
            focus,
            steps: steps.clone(),
            ratio: Rc::new(std::cell::Cell::new(0.0)),
        }
    });
    cx.run_until_parked();

    // The cached focus handle keeps the slider a stable, direct focus target.
    let slider_focus = cx.update(|_, app| {
        let view = host.read(app).view.read(app);
        view.switch_focus.borrow()
            [&gpui::ElementId::from(gpui::SharedString::from(format!("{SLIDER_ID}-slider")))]
            .clone()
    });
    cx.update(|window, cx| window.focus(&slider_focus, cx));
    cx.run_until_parked();
    assert!(
        cx.update(|window, _| slider_focus.is_focused(window)),
        "the slider must be focusable"
    );

    // The controlled slider captures its value during render. Draining the
    // executor alone doesn't guarantee a frame between consecutive inputs.
    for (press, expected) in [1, 2, 3, 3, 3].into_iter().enumerate() {
        cx.update(|window, app| {
            window.refresh();
            window.draw(app).clear(app);
            assert!(slider_focus.is_focused(window));
        });
        cx.simulate_keystrokes("right");
        let observed = steps.borrow();
        assert_eq!(observed.len(), press + 1, "one callback per press");
        assert_eq!(observed[press], expected, "step after press {}", press + 1);
    }

    // Drop the window-change waker while this test's scheduler is alive.
    crate::window_chrome::reset_window_change_signal();
}

#[gpui::test]
fn theme_preset_swatch_and_tool_button_activate_once_per_keypress(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{Context, Modifiers, Window, div, point};
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::components::UiTheme;
    use crate::pages::themes::{theme_accent_swatch, theme_preset_card, theme_tool_button};

    struct ThemeControlsHarness {
        clicks: [Rc<Cell<usize>>; 3],
    }

    impl gpui::Render for ThemeControlsHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = UiTheme::new(false);
            let [preset, swatch, tool] = self.clicks.clone();
            let slot = |top: f32| {
                div()
                    .absolute()
                    .left_0()
                    .top(px(top))
                    .w(px(200.0))
                    .h(px(50.0))
                    .flex()
                    .items_start()
            };
            div()
                .size_full()
                .child(slot(0.0).child(theme_preset_card(
                    &theme,
                    "minimal",
                    "Minimal".into(),
                    0x1a1d_24ff,
                    move |_, _, _| preset.set(preset.get() + 1),
                )))
                .child(slot(60.0).child(theme_accent_swatch(
                    &theme,
                    "nord",
                    "#FF88C0D0",
                    0x88c0_d0ff,
                    true,
                    move |_, _, _| swatch.set(swatch.get() + 1),
                )))
                .child(slot(120.0).child(theme_tool_button(
                    &theme,
                    "theme-edit-test".to_owned(),
                    "\u{E70F}",
                    theme.text_secondary,
                    "Edit".to_owned(),
                    move |_, _, _| tool.set(tool.get() + 1),
                )))
        }
    }

    let (harness, cx) = cx.add_window_view(|_, _| ThemeControlsHarness {
        clicks: Default::default(),
    });
    cx.run_until_parked();

    for (index, top) in [0.0, 60.0, 120.0].into_iter().enumerate() {
        let clicks = cx.update(|_, app| harness.read(app).clicks[index].clone());
        // A pointer click focuses the control, so the keys below reach it.
        cx.simulate_click(point(px(10.0), px(top + 10.0)), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(clicks.get(), 1, "control {index} must be clickable");
        for (expected, key) in [(2, "enter"), (3, "space")] {
            let keystroke = gpui::Keystroke {
                key: key.into(),
                ..Default::default()
            };
            cx.simulate_event(gpui::KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            cx.simulate_event(gpui::KeyUpEvent { keystroke });
            cx.run_until_parked();
            assert_eq!(clicks.get(), expected, "control {index} on {key}");
        }
    }
}

#[gpui::test]
fn theme_surface_tabs_follow_arrow_keys(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{Context, Window, div};

    use crate::ThemeSurfaceTab;
    use crate::components::UiTheme;
    use crate::pages::themes::theme_surface_tabs;

    struct TabsHarness {
        selected: ThemeSurfaceTab,
        focus: gpui::FocusHandle,
    }

    impl gpui::Render for TabsHarness {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let select = cx.listener(|this, tab: &ThemeSurfaceTab, _, cx| {
                this.selected = *tab;
                cx.notify();
            });
            div().size_full().child(theme_surface_tabs(
                &UiTheme::new(false),
                false,
                self.selected,
                self.focus.clone(),
                move |tab, window, app| select(&tab, window, app),
            ))
        }
    }

    let (harness, cx) = cx.add_window_view(|_, cx| TabsHarness {
        selected: ThemeSurfaceTab::Dock,
        focus: cx.focus_handle().tab_stop(true),
    });
    cx.run_until_parked();

    let focus = cx.update(|_, app| harness.read(app).focus.clone());
    cx.update(|window, cx| window.focus(&focus, cx));
    cx.run_until_parked();

    for (key, expected) in [
        ("right", ThemeSurfaceTab::Menu),
        ("end", ThemeSurfaceTab::Settings),
        ("left", ThemeSurfaceTab::Widget),
        ("home", ThemeSurfaceTab::Dock),
    ] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert!(
            cx.update(|_, app| harness.read(app).selected == expected),
            "{key}"
        );
    }
}

#[gpui::test]
fn hotkey_clear_and_banner_action_activate_independently(cx: &mut gpui::TestAppContext) {
    use crate::components::{StatusBannerKind, UiTheme, status_banner};
    use crate::pages::preferences::hotkey_clear_button;
    use gpui::prelude::*;
    use gpui::{Context, Modifiers, Window, div, point};

    #[derive(Default)]
    struct Controls {
        clears: usize,
        actions: usize,
    }
    impl gpui::Render for Controls {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = UiTheme::new(false);
            let action = div()
                .id("banner-action")
                .w(px(120.0))
                .h(px(32.0))
                .on_click(cx.listener(|this, _, _, _| this.actions += 1))
                .child("Retry");
            div()
                .size_full()
                .child(div().absolute().top_0().left_0().child(hotkey_clear_button(
                    "clear-test",
                    &theme,
                    "Shortcut",
                    cx.listener(|this, _, _, _| this.clears += 1),
                )))
                .child(
                    div()
                        .absolute()
                        .top(px(60.0))
                        .left_0()
                        .w(px(300.0))
                        .child(status_banner(
                            &theme,
                            StatusBannerKind::Error,
                            "Error",
                            Some(action.into_any_element()),
                        )),
                )
        }
    }
    let (view, cx) = cx.add_window_view(|_, _| Controls::default());
    cx.run_until_parked();
    cx.simulate_click(point(px(12.0), px(12.0)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cx.update(|_, app| view.read(app).clears), 1);
    let keystroke = gpui::Keystroke {
        key: "enter".into(),
        ..Default::default()
    };
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(gpui::KeyUpEvent { keystroke });
    cx.run_until_parked();
    assert_eq!(cx.update(|_, app| view.read(app).clears), 2);
    cx.simulate_click(point(px(100.0), px(80.0)), Modifiers::none());
    cx.run_until_parked();
    cx.update(|_, app| {
        let controls = view.read(app);
        assert_eq!((controls.clears, controls.actions), (2, 1));
    });
}

#[gpui::test]
fn island_presets_follow_arrows_and_ignore_input_when_disabled(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{Context, Window, div};
    struct Presets {
        ratio: f32,
        enabled: bool,
        focus: gpui::FocusHandle,
    }
    impl gpui::Render for Presets {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let select = cx.listener(|this, ratio: &f32, _, cx| {
                this.ratio = *ratio;
                cx.notify();
            });
            div()
                .size_full()
                .child(crate::pages::displays::island_presets(
                    &crate::components::UiTheme::new(false),
                    false,
                    self.ratio,
                    self.enabled,
                    self.focus.clone(),
                    move |ratio, win, app| select(&ratio, win, app),
                ))
        }
    }
    let (host, cx) = cx.add_window_view(|window, cx| {
        let focus = cx.focus_handle().tab_stop(true);
        window.focus(&focus, cx);
        Presets {
            ratio: 0.0,
            enabled: true,
            focus,
        }
    });
    cx.run_until_parked();
    for (key, expected) in [("right", 0.5), ("right", 1.0), ("left", 0.5)] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert!(cx.update(|_, app| (host.read(app).ratio - expected).abs() < f32::EPSILON));
    }
    cx.update(|_, app| {
        host.update(app, |this, cx| {
            this.ratio = 0.01;
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.simulate_click(
        gpui::point(gpui::px(12.0), gpui::px(12.0)),
        gpui::Modifiers::none(),
    );
    cx.run_until_parked();
    assert!(cx.update(|_, app| host.read(app).ratio.abs() < f32::EPSILON));
    cx.update(|_, app| {
        host.update(app, |this, cx| {
            this.ratio = 0.5;
            this.enabled = false;
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("left");
    cx.simulate_click(
        gpui::point(gpui::px(12.0), gpui::px(12.0)),
        gpui::Modifiers::none(),
    );
    cx.run_until_parked();
    assert!(cx.update(|_, app| (host.read(app).ratio - 0.5).abs() < f32::EPSILON));
}

#[gpui::test]
fn provider_and_widget_card_activate_once_per_press(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{Context, Window, div, px};
    use std::cell::Cell;
    use std::rc::Rc;

    struct Controls {
        focus: gpui::FocusHandle,
        clicks: [Rc<Cell<usize>>; 2],
    }
    impl gpui::Render for Controls {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let t = crate::components::UiTheme::new(false);
            let [row, tile] = self.clicks.clone();
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(60.0))
                        .child(crate::pages::ai_auth::provider_button(
                            &t,
                            "sample",
                            "Sample".to_owned(),
                            true,
                            None,
                            div(),
                            move |_, _, _| row.set(row.get() + 1),
                        )),
                )
                .child(crate::widget_cards::widget_card_button(
                    &t,
                    "sample-tile".into(),
                    self.focus.clone(),
                    t.border,
                    None,
                    "Sample".into(),
                    plainui::components::Card::new().child(div().h(px(40.0))),
                    move |_, _| tile.set(tile.get() + 1),
                ))
        }
    }
    let (host, cx) = cx.add_window_view(|_, cx| Controls {
        focus: cx.focus_handle().tab_stop(true),
        clicks: Default::default(),
    });
    cx.run_until_parked();
    for (index, y) in [10.0, 70.0].into_iter().enumerate() {
        let clicks = cx.update(|_, app| host.read(app).clicks[index].clone());
        cx.simulate_click(gpui::point(px(10.0), px(y)), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(clicks.get(), 1, "click {index}");
        for (expected, key) in [(2, "enter"), (3, "space")] {
            let keystroke = gpui::Keystroke {
                key: key.into(),
                ..Default::default()
            };
            cx.simulate_event(gpui::KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            cx.simulate_event(gpui::KeyUpEvent { keystroke });
            cx.run_until_parked();
            assert_eq!(clicks.get(), expected, "control {index} on {key}");
        }
    }
}

#[gpui::test]
fn display_tile_arrows_wrap_and_activation_selects_focused_display(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{Context, Window, div};
    use plainui::accessibility::{AccessibilityInfo, SemanticRole};
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Tile {
        focus: gpui::FocusHandle,
        selections: Rc<RefCell<Vec<usize>>>,
    }
    impl gpui::Render for Tile {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let selections = self.selections.clone();
            crate::pages::displays::display_tile(
                div().id("monitor").size_full(),
                plainui::components::Card::new(),
                AccessibilityInfo::for_role(SemanticRole::RadioButton),
                self.focus.clone(),
                0,
                3,
                move |index, _, _| selections.borrow_mut().push(index),
            )
        }
    }
    let selections = Rc::new(RefCell::new(Vec::new()));
    let (_, cx) = cx.add_window_view(|window, cx| {
        let focus = cx.focus_handle().tab_stop(true);
        window.focus(&focus, cx);
        Tile {
            focus,
            selections: selections.clone(),
        }
    });
    cx.run_until_parked();
    for key in ["left", "right", "up", "down", "enter", "space"] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
    }
    assert_eq!(*selections.borrow(), [2, 1, 2, 1, 0, 0]);
}

#[test]
fn brush_track_slider_values_map_to_whole_degrees_and_alpha() {
    use crate::pages::themes::{brush_alpha_from_slider, brush_hue_from_slider};

    assert!((brush_hue_from_slider(120.4) - 120.0).abs() < f64::EPSILON);
    assert!((brush_hue_from_slider(359.6) - 359.0).abs() < f64::EPSILON);
    assert!(brush_hue_from_slider(-3.0).abs() < f64::EPSILON);
    assert_eq!(brush_alpha_from_slider(127.5), 128);
    assert_eq!(brush_alpha_from_slider(300.0), 255);
    assert_eq!(brush_alpha_from_slider(-1.0), 0);
}

/// The brush picker's hue and opacity pills take their input from an invisible
/// PlainUI `Slider`: each arrow press steps one unit and End jumps to the top.
#[gpui::test]
fn brush_track_slider_steps_hue_and_alpha_by_keyboard(cx: &mut gpui::TestAppContext) {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use gpui::prelude::*;
    use gpui::{FocusHandle, div};

    use crate::pages::themes::{BRUSH_ALPHA_MAX, BRUSH_HUE_MAX, brush_track_slider};

    struct TrackHost {
        focus: FocusHandle,
        max: f32,
        value: Rc<Cell<f32>>,
        seen: Rc<RefCell<Vec<f32>>>,
    }

    impl gpui::Render for TrackHost {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let value = self.value.clone();
            let seen = self.seen.clone();
            div()
                .relative()
                .w(px(312.0))
                .h(px(14.0))
                .child(div().absolute().inset_0().child(brush_track_slider(
                    "test-brush-track",
                    self.max,
                    self.value.get(),
                    self.focus.clone(),
                    None,
                    move |next, _, _| {
                        seen.borrow_mut().push(next);
                        value.set(next);
                    },
                )))
        }
    }

    for (max, start, expected) in [
        (BRUSH_HUE_MAX, 120.0, [121.0, 122.0, 121.0, BRUSH_HUE_MAX]),
        (BRUSH_ALPHA_MAX, 10.0, [11.0, 12.0, 11.0, BRUSH_ALPHA_MAX]),
    ] {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (host, window_cx) = cx.add_window_view(|window, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            focus.focus(window, cx);
            TrackHost {
                focus,
                max,
                value: Rc::new(Cell::new(start)),
                seen: seen.clone(),
            }
        });
        window_cx.run_until_parked();
        let focus = window_cx.update(|_, app| host.read(app).focus.clone());
        for key in ["right", "right", "left", "end"] {
            // The slider is controlled, so draw a frame before each press to
            // pick up the value the previous press stored.
            window_cx.update(|window, app| {
                window.refresh();
                window.draw(app).clear(app);
                assert!(focus.is_focused(window), "the slider keeps keyboard focus");
            });
            window_cx.simulate_keystrokes(key);
        }
        assert_eq!(*seen.borrow(), expected, "steps for a 0..={max} track");
    }
}

/// Closing the theme studio (close button or backdrop) hands focus back to the
/// control that held it before the studio opened, and clears the saved opener.
#[gpui::test]
fn closing_theme_studio_restores_focus_to_the_opener(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{FocusHandle, div};

    use crate::pages::themes::restore_overlay_focus;

    struct OpenerHost {
        opener: FocusHandle,
        dialog: FocusHandle,
        saved: Option<FocusHandle>,
    }

    impl gpui::Render for OpenerHost {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            div()
                .size_full()
                .child(
                    div()
                        .id("opener")
                        .track_focus(&self.opener)
                        .w(px(40.0))
                        .h(px(20.0)),
                )
                .child(
                    div()
                        .id("dialog")
                        .track_focus(&self.dialog)
                        .w(px(40.0))
                        .h(px(20.0)),
                )
        }
    }

    let (host, cx) = cx.add_window_view(|window, cx| {
        let opener = cx.focus_handle().tab_stop(true);
        let dialog = cx.focus_handle().tab_stop(true);
        dialog.focus(window, cx);
        OpenerHost {
            saved: Some(opener.clone()),
            opener,
            dialog,
        }
    });
    cx.run_until_parked();
    let (opener, dialog) = cx.update(|_, app| {
        let host = host.read(app);
        (host.opener.clone(), host.dialog.clone())
    });
    assert!(cx.update(|window, _| dialog.is_focused(window)));

    cx.update(|window, app| {
        host.update(app, |host, cx| {
            restore_overlay_focus(&mut host.saved, window, cx);
        });
    });
    cx.run_until_parked();
    assert!(
        cx.update(|window, _| opener.is_focused(window)),
        "focus returns to the opener"
    );
    assert!(cx.update(|_, app| host.read(app).saved.is_none()));

    // A second close with nothing saved leaves focus where it is.
    cx.update(|window, app| {
        dialog.focus(window, app);
        host.update(app, |host, cx| {
            restore_overlay_focus(&mut host.saved, window, cx);
        });
    });
    assert!(cx.update(|window, _| dialog.is_focused(window)));
}

#[gpui::test]
fn typing_anywhere_starts_centered_search_filters_and_escape_restores_page(
    cx: &mut gpui::TestAppContext,
) {
    use crate::SettingsView;
    let _window_guard = crate::window_chrome::settings_view_test_guard();

    let (view, cx) = cx.add_window_view(|window, cx| {
        let settings = DockSettings {
            animations_enabled: true,
            ..Default::default()
        };
        let mut view = SettingsView::new_with_recovery(
            settings,
            None,
            gpui::size(px(WIN_W), px(WIN_H)),
            window,
            cx,
        );
        view.page = SettingsPage::Preferences;
        view
    });
    cx.run_until_parked();

    // Typing a printable character anywhere in the settings window starts centered search.
    cx.simulate_keystrokes("a");
    cx.run_until_parked();
    let started = cx.update(|window, app| {
        let state = view.read(app);
        assert!(
            state.search_transition.active,
            "typing a printable character must activate centered search"
        );
        assert_eq!(state.search_text, "a");
        assert!(
            state.search_focus.is_focused(window),
            "search input must take focus on type-anywhere trigger"
        );
        assert!(
            !state.current_search_matches().is_empty(),
            "live filtering must return matches for 'a'"
        );
        state.search_transition.started
    });

    // Subsequent keystrokes filter live without restarting the transition clock.
    for ch in ["u", "t", "o"] {
        cx.simulate_keystrokes(ch);
        cx.run_until_parked();
    }
    let filtered_count = cx.update(|_, app| {
        let state = view.read(app);
        assert_eq!(state.search_text, "auto");
        assert!(
            state.search_transition.started.is_none() || state.search_transition.started == started,
            "typing more characters must not restart the search transition"
        );
        let matches = state.current_search_matches();
        assert!(!matches.is_empty(), "'auto' must match settings entries");
        assert!(
            matches.iter().any(|entry| entry.row_id == "AutoHide"),
            "'auto' must include AutoHide in filtered results"
        );
        matches.len()
    });

    // Down/Up move keyboard selection within the filtered results.
    if filtered_count > 1 {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        assert_eq!(cx.update(|_, app| view.read(app).search_selected_index), 1);
        cx.simulate_keystrokes("up");
        cx.run_until_parked();
        assert_eq!(cx.update(|_, app| view.read(app).search_selected_index), 0);
    }

    // Escape clears search, animates back, and keeps the previous page intact.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, app| {
        let state = view.read(app);
        assert_eq!(state.search_text, "");
        assert!(!state.search_transition.active);
        assert_eq!(state.page, SettingsPage::Preferences);
        assert!(
            !state.search_focus.is_focused(window),
            "Escape must return focus out of the search input"
        );
    });

    crate::window_chrome::reset_window_change_signal();
}

#[gpui::test]
fn deleting_all_search_text_restores_page_and_enter_opens_selected_result(
    cx: &mut gpui::TestAppContext,
) {
    use crate::SettingsView;
    let _window_guard = crate::window_chrome::settings_view_test_guard();

    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut view = SettingsView::new_with_recovery(
            DockSettings::default(),
            None,
            gpui::size(px(WIN_W), px(WIN_H)),
            window,
            cx,
        );
        view.page = SettingsPage::About;
        view
    });
    cx.run_until_parked();

    // Typing starts search; deleting the only character via Backspace animates it back.
    cx.simulate_keystrokes("d");
    cx.run_until_parked();
    assert!(cx.update(|_, app| view.read(app).search_transition.active));

    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    cx.update(|_, app| {
        let state = view.read(app);
        assert_eq!(state.search_text, "");
        assert!(
            !state.search_transition.active,
            "deleting all search text must close centered search"
        );
        assert_eq!(
            state.page,
            SettingsPage::About,
            "previous page must remain active after clearing search"
        );
    });

    // Typing a query and pressing Enter opens the selected result and closes search.
    for ch in ["a", "u", "t", "o"] {
        cx.simulate_keystrokes(ch);
        cx.run_until_parked();
    }
    let expected_page = cx.update(|_, app| {
        let state = view.read(app);
        let matches = state.current_search_matches();
        assert!(!matches.is_empty(), "'auto' must match a setting");
        matches[0].page
    });

    let enter = gpui::Keystroke {
        key: "enter".into(),
        ..Default::default()
    };
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: enter.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
    cx.run_until_parked();

    cx.update(|_, app| {
        let state = view.read(app);
        assert_eq!(state.page, expected_page);
        assert_eq!(state.search_text, "");
        assert!(!state.search_transition.active);
    });

    crate::window_chrome::reset_window_change_signal();
}

#[gpui::test]
fn type_to_search_ignores_shortcuts_sliders_other_inputs_and_dialogs(
    cx: &mut gpui::TestAppContext,
) {
    use crate::SettingsView;
    let _window_guard = crate::window_chrome::settings_view_test_guard();

    let (view, cx) = cx.add_window_view(|window, cx| {
        let settings = DockSettings {
            dock_width_mode: opentaskbar_core::settings::DockWidthMode::Pixels,
            ..Default::default()
        };
        SettingsView::new_with_recovery(
            settings,
            None,
            gpui::size(px(WIN_W), px(WIN_H)),
            window,
            cx,
        )
    });
    cx.run_until_parked();

    // Modified shortcuts and Space must not start search.
    for keystroke in [
        gpui::Keystroke {
            modifiers: gpui::Modifiers {
                control: true,
                ..gpui::Modifiers::none()
            },
            key: "c".into(),
            key_char: Some("c".into()),
        },
        gpui::Keystroke {
            modifiers: gpui::Modifiers {
                alt: true,
                ..gpui::Modifiers::none()
            },
            key: "a".into(),
            key_char: Some("a".into()),
        },
        gpui::Keystroke {
            modifiers: gpui::Modifiers::none(),
            key: "space".into(),
            key_char: Some(" ".into()),
        },
    ] {
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(gpui::KeyUpEvent { keystroke });
        cx.run_until_parked();
        cx.update(|_, app| {
            let state = view.read(app);
            assert!(!state.search_transition.active);
            assert_eq!(state.search_text, "");
        });
    }

    // Focusing a slider on the Dock page prevents type-to-search from stealing keys.
    let slider_focus = cx.update(|_, app| {
        view.read(app)
            .switch_focus
            .borrow()
            .iter()
            .find_map(|(id, handle)| {
                matches!(id, gpui::ElementId::Name(name) if name.ends_with("-slider"))
                    .then(|| handle.clone())
            })
            .expect("Dock page renders at least one slider")
    });
    cx.update(|window, app| window.focus(&slider_focus, app));
    cx.run_until_parked();
    cx.simulate_keystrokes("d");
    cx.run_until_parked();
    cx.update(|_, app| {
        let state = view.read(app);
        assert!(!state.search_transition.active);
        assert_eq!(state.search_text, "");
    });

    // Focusing another mounted text input (an active stepper edit) prevents
    // type-to-search from stealing keys.
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.begin_stepper_edit(
                crate::StepperEdit {
                    id: "dock-width-value",
                    value: this.settings.dock_width_pixels.to_string(),
                    selection: 0..0,
                    min: 72,
                    max: 5000,
                    suffix: " px".to_owned(),
                    read: std::rc::Rc::new(|s| s.dock_width_pixels),
                    write: std::rc::Rc::new(|s, v| s.dock_width_pixels = v),
                },
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    cx.update(|_, app| {
        let state = view.read(app);
        assert!(!state.search_transition.active);
        assert_eq!(state.search_text, "");
    });
    cx.update(|_, app| {
        view.update(app, SettingsView::cancel_stepper_edit);
    });
    cx.run_until_parked();

    // Open dialogs/overlays block type-to-search even when root is focused.
    let root_focus = cx.update(|_, app| view.read(app).focus.clone());
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.brush_picker_open = true;
            cx.notify();
        });
        window.focus(&root_focus, app);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("z");
    cx.run_until_parked();
    cx.update(|_, app| {
        let state = view.read(app);
        assert!(!state.search_transition.active);
        assert_eq!(state.search_text, "");
    });

    crate::window_chrome::reset_window_change_signal();
}

#[test]
fn dock_position_drag_snap_clamp_keyboard_nudge_and_reset() {
    use crate::pages::displays::{
        DOCK_KEYBOARD_FINE_STEP, DOCK_KEYBOARD_STEP, dock_grab_offset_on_bar, dock_ratio_from_drag,
        nudge_dock_horizontal_ratio, reset_display_dock_horizontal_position,
        snap_dock_horizontal_ratio,
    };
    use opentaskbar_core::settings::DockPosition;

    // Small magnet snaps near Left (0.0), Center (0.5), Right (1.0); outside magnet quantizes to 1%.
    assert_eq!(snap_dock_horizontal_ratio(-0.4), 0.0);
    assert_eq!(snap_dock_horizontal_ratio(0.02), 0.0);
    assert_eq!(snap_dock_horizontal_ratio(0.04), 0.04);
    assert_eq!(snap_dock_horizontal_ratio(0.475), 0.5);
    assert_eq!(snap_dock_horizontal_ratio(0.525), 0.5);
    assert_eq!(snap_dock_horizontal_ratio(0.54), 0.54);
    assert_eq!(snap_dock_horizontal_ratio(0.98), 1.0);
    assert_eq!(snap_dock_horizontal_ratio(1.5), 1.0);
    assert_eq!(snap_dock_horizontal_ratio(f32::NAN), 0.5);

    // Grabbing inside the dock bar preserves the grab point; dragging clamps and snaps.
    let track_left = 100.0;
    let track_w = 240.0;
    let bar_w = 100.0;
    let inset = 4.0;
    // At ratio=0.5, usable = 240 - 100 - 8 = 132, bar_left = 100 + 4 + 66 = 170.
    assert_eq!(
        dock_grab_offset_on_bar(195.0, track_left, track_w, bar_w, inset, 0.5),
        Some(25.0)
    );
    assert_eq!(
        dock_grab_offset_on_bar(120.0, track_left, track_w, bar_w, inset, 0.5),
        None
    );
    assert_eq!(
        dock_ratio_from_drag(195.0, track_left, track_w, bar_w, inset, 25.0),
        0.5
    );
    assert_eq!(
        dock_ratio_from_drag(20.0, track_left, track_w, bar_w, inset, 50.0),
        0.0
    );
    assert_eq!(
        dock_ratio_from_drag(500.0, track_left, track_w, bar_w, inset, 50.0),
        1.0
    );
    assert_eq!(
        dock_ratio_from_drag(f32::NAN, track_left, track_w, bar_w, inset, 50.0),
        0.5
    );

    // Keyboard nudge steps cleanly away from center/edges without snapping back.
    assert_eq!(nudge_dock_horizontal_ratio(0.5, DOCK_KEYBOARD_STEP), 0.55);
    assert_eq!(nudge_dock_horizontal_ratio(0.5, -DOCK_KEYBOARD_STEP), 0.45);
    assert_eq!(
        nudge_dock_horizontal_ratio(0.5, DOCK_KEYBOARD_FINE_STEP),
        0.51
    );
    assert_eq!(nudge_dock_horizontal_ratio(0.0, -DOCK_KEYBOARD_STEP), 0.0);
    assert_eq!(nudge_dock_horizontal_ratio(1.0, DOCK_KEYBOARD_STEP), 1.0);
    assert_eq!(nudge_dock_horizontal_ratio(f32::NAN, 0.05), 0.5);

    // Reset returns to center on single-dock and leaves sibling displays intact on multi-dock.
    let mut single = DockSettings {
        position: DockPosition::Left,
        show_on_all_monitors: false,
        ..Default::default()
    };
    single.set_display_dock_horizontal_ratio(r"\\.\DISPLAY1", 0.2);
    reset_display_dock_horizontal_position(&mut single, r"\\.\DISPLAY1");
    assert_eq!(single.position, DockPosition::Center);
    assert_eq!(single.display_dock_horizontal_ratio(r"\\.\DISPLAY1"), None);
    assert_eq!(single.effective_dock_horizontal_ratio(r"\\.\DISPLAY1"), 0.5);

    let mut multi = DockSettings {
        show_on_all_monitors: true,
        ..Default::default()
    };
    multi.set_display_dock_horizontal_ratio(r"\\.\DISPLAY1", 0.2);
    multi.set_display_dock_horizontal_ratio(r"\\.\DISPLAY2", 0.8);
    reset_display_dock_horizontal_position(&mut multi, r"\\.\DISPLAY1");
    assert_eq!(multi.effective_dock_horizontal_ratio(r"\\.\DISPLAY1"), 0.5);
    assert_eq!(multi.effective_dock_horizontal_ratio(r"\\.\DISPLAY2"), 0.8);
}

#[gpui::test]
fn displays_dock_bar_drag_and_keyboard_update_horizontal_ratio(cx: &mut gpui::TestAppContext) {
    let _guard = crate::window_chrome::settings_view_test_guard();
    use gpui::prelude::*;
    use gpui::{Entity, FocusHandle, Modifiers, MouseButton, div, point, px};
    use opentaskbar_platform::monitors::MonitorInfo;

    use crate::SettingsView;
    use crate::components::UiTheme;

    struct DisplaysHost {
        view: Entity<SettingsView>,
        focus: FocusHandle,
    }

    impl gpui::Render for DisplaysHost {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let cards = self.view.update(cx, |view, cx| {
                let t = UiTheme::for_settings_background(
                    false,
                    view.settings.settings_background,
                    view.settings.settings_opacity,
                );
                view.render_displays(&t, 760.0, cx)
            });
            div()
                .w(px(760.0))
                .h(px(720.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .track_focus(&self.focus)
                .children(cards)
        }
    }

    let mon1 = MonitorInfo {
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
    let mon2 = MonitorInfo {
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

    let (host, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| {
            let mut v = SettingsView::new_with_recovery(
                DockSettings {
                    show_on_all_monitors: false,
                    ..Default::default()
                },
                None,
                gpui::size(px(960.0), px(760.0)),
                window,
                cx,
            );
            v.page = crate::SettingsPage::Displays;
            v.display_monitors = vec![mon1.clone(), mon2.clone()];
            v.selected_display = Some(mon1.device_name.clone());
            v
        });
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        DisplaysHost { view, focus }
    });
    cx.run_until_parked();

    // Only the main dock card gets a draggable dock track when show_on_all_monitors is off.
    let (dock_focus, has_secondary_track, track_bounds) = cx.update(|_, app| {
        let view = host.read(app).view.read(app);
        let handles = view.switch_focus.borrow();
        let main = handles
            .get(&gpui::ElementId::from(gpui::SharedString::from(
                "display-dock-track-0",
            )))
            .cloned()
            .expect("main dock track must be focusable");
        let secondary = handles.contains_key(&gpui::ElementId::from(gpui::SharedString::from(
            "display-dock-track-1",
        )));
        let bounds = view
            .dock_track_test_bounds
            .borrow()
            .get(&0)
            .copied()
            .expect("main dock track bounds must be recorded");
        (main, secondary, bounds)
    });
    assert!(
        !has_secondary_track,
        "secondary display without a dock must not expose a draggable dock track"
    );

    // Keyboard arrow nudging updates the persisted ratio on the focused dock bar.
    cx.update(|window, cx| window.focus(&dock_focus, cx));
    cx.run_until_parked();
    assert!(cx.update(|window, _| dock_focus.is_focused(window)));

    cx.simulate_keystrokes("right");
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| {
            host.read(app)
                .view
                .read(app)
                .settings
                .effective_dock_horizontal_ratio(r"\\.\DISPLAY1")
        }),
        0.60
    );

    cx.simulate_keystrokes("shift-left");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| {
            host.read(app)
                .view
                .read(app)
                .settings
                .effective_dock_horizontal_ratio(r"\\.\DISPLAY1")
        }),
        0.59
    );

    cx.simulate_keystrokes("delete");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| {
            host.read(app)
                .view
                .read(app)
                .settings
                .effective_dock_horizontal_ratio(r"\\.\DISPLAY1")
        }),
        0.50
    );

    // Dragging the dock bar horizontally updates the ratio live and clamps within the monitor.
    let mid_y = track_bounds.origin.y + track_bounds.size.height * 0.5;
    let start_x = track_bounds.origin.x + track_bounds.size.width * 0.5;
    let nudge_x = start_x - px(8.0);
    let drag_left_x = track_bounds.origin.x + px(4.0);
    cx.simulate_mouse_down(point(start_x, mid_y), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    // First move past threshold starts the GPUI drag; subsequent move dispatches on_drag_move.
    cx.simulate_mouse_move(
        point(nudge_x, mid_y),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    cx.run_until_parked();
    cx.simulate_mouse_move(
        point(drag_left_x, mid_y),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    cx.run_until_parked();
    cx.simulate_mouse_up(
        point(drag_left_x, mid_y),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.run_until_parked();
    let dragged_ratio = cx.update(|_, app| {
        host.read(app)
            .view
            .read(app)
            .settings
            .effective_dock_horizontal_ratio(r"\\.\DISPLAY1")
    });
    assert!(
        dragged_ratio < 0.25,
        "dragging the dock bar left must decrease the ratio, got {dragged_ratio}"
    );

    // Segmented preset keyboard activation fires on key up and updates the ratio to Right (1.0).
    let right_preset_focus = cx.update(|_, app| {
        let view = host.read(app).view.read(app);
        view.switch_focus
            .borrow()
            .get(&gpui::ElementId::from(gpui::SharedString::from(
                "display-dock-preset-Right",
            )))
            .cloned()
            .expect("Right dock preset button must be focusable")
    });
    cx.update(|window, cx| window.focus(&right_preset_focus, cx));
    cx.run_until_parked();
    let enter_key = gpui::Keystroke {
        key: "enter".into(),
        ..Default::default()
    };
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: enter_key.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: enter_key,
    });
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| {
            host.read(app)
                .view
                .read(app)
                .settings
                .effective_dock_horizontal_ratio(r"\\.\DISPLAY1")
        }),
        1.0
    );
}

#[gpui::test]
fn wireless_appearance_picker_roving_tabindex_keyboard_and_a11y(cx: &mut gpui::TestAppContext) {
    use crate::{SettingsView, UiTheme};
    use gpui::prelude::*;
    use gpui::{Entity, FocusHandle, div, px};
    use opentaskbar_core::settings::WirelessBatteryAppearance as Look;
    use plainui::accessibility::{SemanticRole, accessibility_tree};
    let _window_guard = crate::window_chrome::settings_view_test_guard();

    struct PickerHost {
        view: Entity<SettingsView>,
        after: FocusHandle,
    }

    impl gpui::Render for PickerHost {
        fn render(
            &mut self,
            window: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let picker = self.view.update(cx, |view, cx| {
                let t = UiTheme::for_settings_background(
                    true,
                    view.settings.settings_background,
                    view.settings.settings_opacity,
                );
                view.sync_widget_previews(true, true, window);
                view.render_widget_inline_settings("bluetoothbattery", &t, window, cx)
                    .into_iter()
                    .next()
                    .expect(
                        "bluetoothbattery inline settings must start with the appearance picker",
                    )
            });
            div()
                .w(px(529.0))
                .h(px(640.0))
                .flex()
                .flex_col()
                .child(picker)
                .child(div().id("after-picker").track_focus(&self.after))
        }
    }

    let (host, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| {
            SettingsView::new_with_recovery(
                DockSettings::default(),
                None,
                gpui::size(px(565.0), px(640.0)),
                window,
                cx,
            )
        });
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        let after = cx.focus_handle().tab_stop(true);
        PickerHost { view, after }
    });
    cx.run_until_parked();

    let keys = [
        "WirelessBatteryClassic",
        "WirelessBatteryRingPercent",
        "WirelessBatterySingleFocus",
        "WirelessBatteryCompactColumns",
    ];
    let handles: Vec<FocusHandle> = cx.update(|_, app| {
        let view = host.read(app).view.read(app);
        let map = view.switch_focus.borrow();
        keys.iter()
            .map(|key| {
                map.get(&gpui::ElementId::from(*key))
                    .cloned()
                    .expect("every appearance card must register a focus handle")
            })
            .collect()
    });
    let after = cx.update(|_, app| host.read(app).after.clone());

    // Accessibility tree exposes one required-selection RadioGroup with four RadioButtons.
    let tree = cx.update(|window, _| accessibility_tree(window.window_handle().window_id()));
    let groups: Vec<_> = tree
        .iter()
        .filter(|n| n.info.role == SemanticRole::RadioGroup)
        .collect();
    assert_eq!(groups.len(), 1);
    assert!(groups[0].info.selection_required);
    let radios: Vec<_> = tree
        .iter()
        .filter(|n| n.info.role == SemanticRole::RadioButton)
        .collect();
    assert_eq!(radios.len(), 4);
    assert_eq!(
        radios
            .iter()
            .filter(|n| n.info.checked == Some(true) && n.info.selected == Some(true))
            .count(),
        1
    );

    // Roving tabindex: Tab from the selected card skips all 5 unselected cards.
    cx.update(|window, app| window.focus(&handles[0], app));
    cx.run_until_parked();
    cx.update(gpui::Window::focus_next);
    cx.run_until_parked();
    assert!(
        cx.update(|window, _| after.is_focused(window)),
        "Tab must leave the radio group instead of stepping through unselected cards"
    );

    // Arrow/Home/End navigation updates both focus and setting; modified keys are ignored.
    cx.update(|window, app| window.focus(&handles[0], app));
    cx.run_until_parked();
    cx.simulate_keystrokes("alt-left");
    cx.simulate_keystrokes("ctrl-right");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| host
            .read(app)
            .view
            .read(app)
            .settings
            .wireless_battery_appearance),
        Look::Classic
    );

    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| host
            .read(app)
            .view
            .read(app)
            .settings
            .wireless_battery_appearance),
        Look::RingPercent
    );
    assert!(cx.update(|window, _| handles[1].is_focused(window)));

    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| host
            .read(app)
            .view
            .read(app)
            .settings
            .wireless_battery_appearance),
        Look::CompactColumns
    );
    assert!(cx.update(|window, _| handles[3].is_focused(window)));

    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| host
            .read(app)
            .view
            .read(app)
            .settings
            .wireless_battery_appearance),
        Look::CompactColumns
    );
    assert!(cx.update(|window, _| handles[3].is_focused(window)));

    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, app| host
            .read(app)
            .view
            .read(app)
            .settings
            .wireless_battery_appearance),
        Look::Classic
    );
    assert!(cx.update(|window, _| handles[0].is_focused(window)));
}

#[test]
fn icon_appearance_app_list_deduplicates_filters_unpinned_adds_groups_and_orphan_overrides() {
    use crate::icon_previews::build_app_list;
    use opentaskbar_core::settings::{AppIconStyle, DockAppGroup, IconStyle};
    use opentaskbar_platform::pins::PinnedApp;

    let make_pin = |name: &str, path: &str, exe: Option<&str>| PinnedApp {
        name: name.to_owned(),
        launch_path: path.to_owned(),
        target_exe: exe.map(str::to_owned),
        aumid: None,
        icon_source: path.to_owned(),
    };

    let system_pins = vec![
        make_pin("Alpha", r"C:\Pins\Alpha.lnk", Some(r"C:\Apps\Alpha.exe")),
        make_pin("Beta", r"C:\Pins\Beta.lnk", Some(r"C:\Apps\Beta.exe")),
        make_pin(
            "Alpha Duplicate",
            r"C:\Pins\AlphaCopy.lnk",
            Some(r"C:\Apps\Alpha.exe"),
        ),
    ];

    let settings = DockSettings {
        user_unpinned_apps: vec![r"C:\Apps\Beta.exe".to_owned()],
        user_pinned_apps: vec![
            r"C:\Apps\Alpha.exe".to_owned(),
            r"C:\Apps\Gamma.exe".to_owned(),
        ],
        app_groups: vec![DockAppGroup {
            id: "dev".to_owned(),
            name: "Dev".to_owned(),
            executable_paths: vec![
                r"C:\Apps\Gamma.exe".to_owned(),
                r"C:\Apps\Delta.exe".to_owned(),
            ],
        }],
        app_icon_styles: vec![
            AppIconStyle {
                app: r"C:\Apps\Alpha.exe".to_owned(),
                style: IconStyle::Neon,
            },
            AppIconStyle {
                app: r"C:\Apps\Orphan.exe".to_owned(),
                style: IconStyle::Round,
            },
        ],
        ..Default::default()
    };

    let rows = build_app_list(system_pins, &settings, |path| match path {
        r"C:\Apps\Alpha.exe" => Some(make_pin("Alpha", path, Some(path))),
        r"C:\Apps\Gamma.exe" => Some(make_pin("Gamma", path, Some(path))),
        r"C:\Apps\Delta.exe" => Some(make_pin("Delta", path, Some(path))),
        _ => None,
    });

    let specs: Vec<&str> = rows.iter().map(|row| row.spec.as_str()).collect();
    assert_eq!(
        specs,
        vec![
            r"C:\Apps\Alpha.exe",
            r"C:\Apps\Gamma.exe",
            r"C:\Apps\Delta.exe",
            r"C:\Apps\Orphan.exe",
        ]
    );
    assert_eq!(rows[0].name, "Alpha");
    assert_eq!(rows[3].name, "Orphan");
}

#[test]
fn icon_appearance_effective_look_uses_override_or_global_and_resolves_unknown() {
    use crate::icon_previews::effective_app_style;
    use opentaskbar_core::settings::IconStyle;

    let mut settings = DockSettings {
        icon_style: IconStyle::LiquidGlass,
        ..Default::default()
    };
    assert_eq!(
        effective_app_style(&settings, r"C:\Apps\Code.exe"),
        IconStyle::LiquidGlass
    );

    assert!(settings.set_app_icon_style(r"C:\Apps\Code.exe", IconStyle::Original));
    assert_eq!(
        effective_app_style(&settings, r"C:\Apps\Code.exe"),
        IconStyle::Original
    );

    assert!(settings.reset_app_icon_style(r"C:\Apps\Code.exe"));
    assert_eq!(
        effective_app_style(&settings, r"C:\Apps\Code.exe"),
        IconStyle::LiquidGlass
    );

    settings.icon_style = IconStyle::Unknown;
    assert_eq!(
        effective_app_style(&settings, r"C:\Apps\Code.exe"),
        IconStyle::Original
    );
}

#[test]
fn icon_appearance_preview_requests_deduplicate_and_re_request_only_tone_dependent_looks() {
    use std::collections::HashSet;
    use std::sync::Arc;

    use crate::icon_previews::{
        AppIconRow, PreviewCache, PreviewKey, PreviewSource, desired_preview_keys,
        raw_icon_to_render_image,
    };
    use opentaskbar_core::settings::IconStyle;
    use opentaskbar_platform::icon_cache::RawIcon;

    let apps = vec![
        AppIconRow {
            spec: "a.exe".to_owned(),
            name: "A".to_owned(),
            icon_candidates: vec!["a.exe".to_owned()],
        },
        AppIconRow {
            spec: "b.exe".to_owned(),
            name: "B".to_owned(),
            icon_candidates: vec!["b.exe".to_owned()],
        },
    ];
    let card_sources = vec![
        PreviewSource::App("a.exe".to_owned()),
        PreviewSource::App("b.exe".to_owned()),
    ];
    let available: HashSet<String> = ["a.exe".to_owned(), "b.exe".to_owned()]
        .into_iter()
        .collect();
    let settings = DockSettings::default();

    let desired_light = desired_preview_keys(&apps, &card_sources, &available, &settings, false);
    assert_eq!(desired_light.len(), IconStyle::ALL.len() * 2);

    let mut cache = PreviewCache::default();
    let first = cache.sync_requests(&desired_light);
    assert_eq!(first.len(), IconStyle::ALL.len() * 2);
    // In-flight keys must not be requested a second time.
    assert_eq!(
        cache.sync_requests(&desired_light),
        Vec::<PreviewKey>::new()
    );

    let dummy_icon = RawIcon {
        width: 1,
        height: 1,
        pixels: Arc::from([255u8, 255, 255, 255]),
    };
    let dummy_image = raw_icon_to_render_image(&dummy_icon).expect("1x1 image");
    for key in first {
        cache.complete(key, Some(Arc::clone(&dummy_image)));
    }
    // Finished keys must not be requested again either.
    assert_eq!(
        cache.sync_requests(&desired_light),
        Vec::<PreviewKey>::new()
    );

    // Switching light -> dark must only request tone-dependent looks and keep the rest cached.
    let desired_dark = desired_preview_keys(&apps, &card_sources, &available, &settings, true);
    let tone_requests = cache.sync_requests(&desired_dark);
    assert_eq!(tone_requests.len(), 4 * 2);
    for key in &tone_requests {
        assert!(
            matches!(
                key.look.style(),
                IconStyle::Monochrome
                    | IconStyle::FrostedGlass
                    | IconStyle::LiquidGlass
                    | IconStyle::MinimalLine
            ),
            "unexpected theme-change request for {:?}",
            key.look.style()
        );
    }
    // The 4 tone-independent looks (x 2 apps) remain finished; the 4 old-tone looks were pruned.
    assert_eq!(cache.finished.len(), 4 * 2);
}

#[test]
fn icon_appearance_search_catalog_pairs_with_rendered_rows_and_descriptions() {
    let entries = settings_search::catalog(
        &DockSettings::default(),
        true,
        &crate::search_widget_refs(),
        opentaskbar_platform::uri_protocol::is_supported(),
    );
    let rendered = rendered_row_ids();
    for (row_id, desc_key) in [
        ("IconStyle", "SettingDescIconStyle"),
        ("AppIconStyles", "SettingDescAppIconStyles"),
    ] {
        assert!(
            rendered.contains(row_id),
            "{row_id} must be rendered with a literal setting_row(Some(...))"
        );
        assert_eq!(super::setting_description_key(row_id), Some(desc_key));
        let hits: Vec<_> = entries
            .iter()
            .filter(|entry| entry.row_id == row_id)
            .collect();
        assert_eq!(hits.len(), 1, "expected one search entry for {row_id}");
        assert_eq!(hits[0].page, SettingsPage::Themes);
        assert_eq!(hits[0].section, loc::t("SectionIconAppearance"));
    }
}
