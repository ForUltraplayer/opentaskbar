//! `settings.json` compatibility checks against the public core API.
// Integration tests exercise failure paths by design: `unwrap`/`expect`/`panic!`
// keep assertions terse, and `let _ = ...` is best-effort cleanup of temp files.
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::let_underscore_must_use,
        clippy::let_underscore_untyped
    )
)]

use std::fs;
use std::path::PathBuf;

use opentaskbar_core::hotkey::HotkeyChoice;
use opentaskbar_core::paths;
use opentaskbar_core::settings::{
    AiUsageRing, AppTheme, AppearEffect, AutoHideMode, DockAppGroup, DockGapUnit, DockHeightMode,
    DockPosition, DockProfile, DockSettings, DockSize, DockWidthMode, IconEffect,
    SurfaceBackground, TemperatureUnit, VanishEffect, WidgetDensityMode, apply_full_profile,
    canonical_widget_setting_id, dock_metrics, effective_bottom_gap, effective_bottom_gap_for,
    effective_height, effective_height_for, effective_top_gap, effective_top_gap_for,
    effective_width, is_supported_widget_id, load_from, location_slug, normalize_legacy_json,
    resolve_widget_density, save_to, widget_density_for, widget_shrink_priority,
};

fn temp_settings(name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("ot-cfg-compat-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    (dir.clone(), dir.join("settings.json"))
}

#[test]
fn reference_settings_file_survives_load_save_load() {
    let (dir, path) = temp_settings("roundtrip");
    let raw = r#"{
  "Position": "Center",
  "Edge": "Bottom",
  "Theme": "Dark",
  "Language": "tr-TR",
  "AnimationsEnabled": true,
  "PreviewsEnabled": true,
  "NotificationBadgesEnabled": true,
  "SurfaceOpacity": 0.9,
  "DockBackground": "Glass",
  "DockOpacity": 0.9,
  "DockBorderThickness": 1.0,
  "MenuBackground": "Solid",
  "MenuOpacity": 0.85,
  "WidgetOpacity": 0.8,
  "SettingsOpacity": 0.95,
  "Widgets": ["Clock", "Media"],
  "InstalledWidgets": ["Clock", "Media", "Focus"],
  "Layout": "FullWidth",
  "ContentAlignment": "Right",
  "Size": "Compact",
  "MagnificationEnabled": true,
  "ShowClock": true,
  "ShowMedia": true,
  "ShowSystemStats": false,
  "ShowFocus": false,
  "ShowAudio": false,
  "ShowQuickSettings": false,
  "FocusMinutes": 25,
  "FocusBreakMinutes": 5,
  "FocusSessions": 4,
  "ShowRecycleBin": true,
  "LauncherHotkey": "AltSpace",
  "DockHotkey": "CtrlAltD",
  "StartAction": "WindowsStart",
  "StartPlacement": "Start",
  "StartWidgetIndex": 0,
  "WheelVolumeEnabled": false,
  "ShowWeather": true,
  "WeatherCity": "Ankara",
  "CurrentDesktopOnly": false,
  "ShowOnAllMonitors": true,
  "TargetDisplay": "DISPLAY2",
  "SecondaryApps": "AllMonitors",
  "SecondaryWidgets": true,
  "StackFolders": ["C:\\Downloads"],
  "Profiles": [{
    "Name": "Work",
    "HiddenApps": ["old.exe"],
    "Widgets": ["Clock"],
    "InstalledWidgets": ["Clock", "Media"],
    "WidgetOrder": ["Clock", "Media"],
    "DockItemOrder": ["start", "widget:Clock"],
    "DockWidthMode": "Percent",
    "DockWidthPixels": 800,
    "DockWidthPercent": 50,
    "Theme": "Light",
    "ThemePack": "nord",
    "ThemeApplicationIcons": false,
    "LauncherHotkey": "CtrlSpace",
    "DockHotkey": "CtrlAltD",
    "AutoHide": "Smart",
    "CustomLauncherHotkey": "Ctrl+Alt+L",
    "CustomDockHotkey": "Ctrl+Alt+K",
    "ProfileSpecificFutureKey": 42
  }],
  "ActiveProfile": "Work",
  "DockScale": 1.0,
  "WidgetOrder": ["Clock", "Media"],
  "Clock24Hour": true,
  "ClockShowSeconds": false,
  "DateStyle": "DayAndShortDate",
  "StatsMeters": "Cpu, Memory, Gpu, GpuTemperature",
  "ThemePack": null,
  "ThemeApplicationIcons": true,
  "WidgetDensityOverrides": {"Clock": "Compact"},
  "DockItemOrder": ["start", "search", "widget:Clock"],
  "DockCornerRadius": null,
  "AiUsageProviders": "None",
  "AiUsageRing": "Highest",
  "MagnificationExpandsDock": false,
  "AppGroups": null,
  "ShowSearchButton": true,
  "ShowTaskViewButton": true,
  "ShowTrayButton": true,
  "ShowDesktopButton": true,
  "DockWidthMode": "Auto",
  "DockWidthPixels": 900,
  "DockWidthPercent": 60,
  "DockTopGapUnit": "Pixels",
  "DockTopGapPixels": 0,
  "DockTopGapPercent": 0,
  "DockBottomGapUnit": "Pixels",
  "DockBottomGapPixels": 6,
  "DockBottomGapPercent": 0,
  "DockIconPadding": 0,
  "FocusModeEnabled": false,
  "CustomLauncherHotkey": null,
  "CustomDockHotkey": null,
  "PinnedTrayIcons": ["guid:{12345678-1234-1234-1234-123456789ABC}"],
  "DockHeightMode": "Auto",
  "DockHeightPixels": 48,
  "DockHeightPercent": 7,
  "WirelessBatteryPollSeconds": 30,
  "WirelessBatteryLowThreshold": 0,
  "IgnoredWirelessDevices": null,
  "WirelessDeviceAliases": {"mouse": "Mouse"},
  "WirelessBatteryListenOnly": false,
  "WeatherUnit": "Celsius",
  "DateFormat": "System",
  "DynamicIslandPlacements": {"Clock": "*"},
  "RevealDockOnWinKey": true,
  "ClockDateLayout": "Beside",
  "MirrorMainDock": false,
  "DynamicIslandVisibility": "Always",
  "DynamicIslandHideInFullscreen": true,
  "DynamicIslandWidgetOrders": null,
  "FutureReferenceOnlySetting": {"enabled": true}
}
"#;
    fs::write(&path, raw).unwrap();

    let first = load_from(&path);
    assert_eq!(first.theme, AppTheme::Dark);
    assert_eq!(first.dock_width_mode, DockWidthMode::Fill);
    assert_eq!(first.enabled_widgets, ["Clock", "Media"]);
    assert_eq!(first.installed_widgets, ["Clock", "Media", "Focus"]);
    assert_eq!(first.content_alignment as i32, 2); // Right
    assert_eq!(first.launcher_hotkey, HotkeyChoice::AltSpace);
    assert!(
        !first.extra.contains_key("Layout") && !first.extra.contains_key("FullWidth"),
        "retired full-width keys must not survive load"
    );
    assert!(!first.magnification_expands_dock);
    assert_eq!(
        first.widget_density_overrides.get("Clock"),
        Some(&WidgetDensityMode::Compact)
    );
    assert_eq!(
        first
            .wireless_device_aliases
            .get("mouse")
            .map(String::as_str),
        Some("Mouse")
    );
    assert_eq!(first.weather_city, "Ankara");
    assert_eq!(first.user_pinned_background_apps.len(), 1);
    assert_eq!(first.profiles[0].name, "Work");
    assert_eq!(
        first.profiles[0].dock_width_mode,
        Some(DockWidthMode::Percent)
    );
    assert_eq!(
        first.profiles[0].launcher_hotkey,
        Some(HotkeyChoice::CtrlSpace)
    );
    assert_eq!(
        first.profiles[0]
            .extra
            .get("ProfileSpecificFutureKey")
            .and_then(serde_json::Value::as_u64),
        Some(42)
    );
    assert!(first.extra.get("FutureReferenceOnlySetting").is_some());
    // The retired application-icon toggle must not round-trip via `extra` (root or profile).
    assert!(!first.extra.contains_key("ThemeApplicationIcons"));
    assert!(
        !first.profiles[0]
            .extra
            .contains_key("ThemeApplicationIcons")
    );
    assert!(first.validate().is_empty(), "{:?}", first.validate());

    save_to(&path, &first).unwrap();
    let second = load_from(&path);
    assert_eq!(second, first);
    assert!(
        second.extra.get("FutureReferenceOnlySetting").is_some(),
        "unknown reference keys must survive a save/load cycle"
    );
    assert!(
        second.profiles[0]
            .extra
            .get("ProfileSpecificFutureKey")
            .is_some()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn enabling_a_widget_installs_it_and_uses_reference_ids() {
    let mut settings = DockSettings::default();

    // The settings page passes its snake_case catalog IDs; reference validates PascalCase IDs.
    settings.set_widget_enabled("aiusage_claude", true);
    assert!(settings.is_widget_enabled("aiusage_claude"));
    assert!(settings.is_widget_enabled("AiUsageClaude"));
    assert_eq!(settings.enabled_widgets, ["AiUsageClaude"]);
    assert_eq!(settings.installed_widgets, ["AiUsageClaude"]);
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());

    // Repeated toggles must not create case-insensitive duplicates.
    settings.set_widget_enabled("AiUsageClaude", true);
    settings.set_widget_enabled("aiusage_claude", true);
    assert_eq!(settings.enabled_widgets, ["AiUsageClaude"]);
    assert_eq!(settings.installed_widgets, ["AiUsageClaude"]);

    // Turning the switch off deactivates but never uninstalls (reference keeps `InstalledWidgets`).
    settings.set_widget_enabled("aiusage_claude", false);
    assert!(!settings.is_widget_enabled("aiusage_claude"));
    assert_eq!(settings.enabled_widgets, [] as [std::string::String; 0]);
    assert_eq!(settings.installed_widgets, ["AiUsageClaude"]);
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn clock_and_stats_toggles_keep_special_flags_consistent() {
    let mut settings = DockSettings::default();

    settings.set_widget_enabled("stats", true);
    assert!(settings.show_system_stats_widget);
    assert!(settings.is_widget_enabled("stats"));
    assert_eq!(settings.enabled_widgets, ["SystemStats"]);
    assert_eq!(settings.installed_widgets, ["SystemStats"]);
    settings.set_widget_enabled("stats", false);
    assert!(!settings.show_system_stats_widget);
    assert!(!settings.is_widget_enabled("stats"));
    assert_eq!(settings.installed_widgets, ["SystemStats"]);

    settings.set_widget_enabled("clock", true);
    assert!(settings.show_clock_widget);
    assert!(settings.is_widget_enabled("clock"));
    assert_eq!(settings.enabled_widgets, ["Clock"]);
    assert!(settings.installed_widgets.iter().any(|id| id == "Clock"));
    settings.set_widget_enabled("clock", false);
    assert!(!settings.show_clock_widget);
    assert!(!settings.is_widget_enabled("clock"));
    assert!(
        settings
            .installed_widgets
            .iter()
            .any(|id| id.eq_ignore_ascii_case("Clock"))
    );
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn legacy_settings_with_missing_installed_widgets_are_repaired_not_reset() {
    let (dir, path) = temp_settings("repair-subset");
    fs::write(
        &path,
        r#"{
          "Theme": "Dark",
          "WeatherCity": "Izmir",
          "Widgets": ["Clock", "Media", "Focus"],
          "InstalledWidgets": ["Clock"]
        }"#,
    )
    .unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.theme, AppTheme::Dark);
    assert_eq!(loaded.weather_city, "Izmir");
    assert_eq!(loaded.enabled_widgets, ["Clock", "Media", "Focus"]);
    for id in ["Clock", "Media", "Focus"] {
        assert!(
            loaded
                .installed_widgets
                .iter()
                .any(|installed| installed.eq_ignore_ascii_case(id)),
            "{id} must be derived into InstalledWidgets: {:?}",
            loaded.installed_widgets
        );
    }
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    assert!(
        !fs::read_dir(&dir).unwrap().flatten().any(|e| e
            .file_name()
            .to_string_lossy()
            .starts_with("settings.json.invalid-")),
        "a repairable file must not be backed up as invalid"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_lowercase_catalog_ids_are_canonicalized_on_load() {
    let (dir, path) = temp_settings("repair-ids");
    fs::write(
        &path,
        r#"{
          "Widgets": ["stats", "aiusage_claude", "keyboard"],
          "InstalledWidgets": []
        }"#,
    )
    .unwrap();

    let loaded = load_from(&path);
    assert_eq!(
        loaded.enabled_widgets,
        ["SystemStats", "AiUsageClaude", "KeyboardLayout"]
    );
    assert_eq!(loaded.installed_widgets, loaded.enabled_widgets);
    for id in ["stats", "aiusage_claude", "keyboard"] {
        assert!(loaded.is_widget_enabled(id), "{id} must stay active");
    }
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());

    save_to(&path, &loaded).unwrap();
    let reloaded = load_from(&path);
    assert_eq!(reloaded, loaded);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn adding_three_widgets_survives_a_reload() {
    let (dir, path) = temp_settings("three-widgets");
    let mut settings = DockSettings::default();
    for id in ["weather", "aiusage_claude", "media"] {
        settings.set_widget_enabled(id, true);
    }
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
    save_to(&path, &settings).unwrap();

    let loaded = load_from(&path);
    for id in ["Weather", "AiUsageClaude", "Media"] {
        assert!(
            loaded.is_widget_enabled(id),
            "{id} must be active after reload"
        );
        assert!(
            loaded
                .installed_widgets
                .iter()
                .any(|installed| installed.eq_ignore_ascii_case(id)),
            "{id} must be installed after reload"
        );
    }
    assert_eq!(loaded.enabled_widgets.len(), 3);
    assert_eq!(loaded.installed_widgets.len(), 3);
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn focus_mode_hides_widgets_like_reference() {
    let mut settings = DockSettings::default();
    settings.set_widget_enabled("weather", true);
    settings.set_widget_enabled("focus", true);

    settings.focus_mode = true;
    assert!(
        !settings.is_widget_enabled("weather"),
        "reference WidgetCoordinator deactivates widgets in Focus Mode"
    );
    assert!(
        settings.is_widget_enabled("focus"),
        "the Focus timer stays visible in this port"
    );

    settings.focus_mode = false;
    assert!(settings.is_widget_enabled("weather"));
    assert!(settings.is_widget_enabled("focus"));
}

#[test]
fn all_new_reference_properties_deserialize() {
    let raw = r#"{
        "PreviewsEnabled": false,
        "NotificationBadgesEnabled": false,
        "MenuOpacity": 0.9,
        "WidgetOpacity": 0.9,
        "SettingsOpacity": 0.9,
        "InstalledWidgets": ["Clock"],
        "ContentAlignment": "Center",
        "ShowMedia": true,
        "ShowFocus": true,
        "ShowAudio": true,
        "ShowQuickSettings": true,
        "FocusMinutes": 30,
        "FocusBreakMinutes": 10,
        "FocusSessions": 2,
        "StartAction": "Launcher",
        "StartPlacement": "InWidgets",
        "StartWidgetIndex": 3,
        "WheelVolumeEnabled": true,
        "ShowWeather": true,
        "TargetDisplay": "DISPLAY1",
        "SecondaryApps": "AllMonitors",
        "SecondaryWidgets": false,
        "WidgetOrder": ["Clock"],
        "ThemeApplicationIcons": false,
        "WidgetDensityOverrides": {"Clock": "Full"},
        "DockItemOrder": ["start"],
        "AiUsageProviders": 251,
        "AiUsageRing": "Session",
        "MagnificationExpandsDock": false,
        "ShowSearchButton": false,
        "ShowTaskViewButton": false,
        "DockWidthMode": "Fill",
        "DockWidthPixels": 1000,
        "DockWidthPercent": 75,
        "DockTopGapUnit": "Percent",
        "DockTopGapPixels": 10,
        "DockTopGapPercent": 5,
        "DockBottomGapUnit": "Percent",
        "DockBottomGapPercent": 3,
        "DockHeightMode": "Fill",
        "DockHeightPixels": 60,
        "DockHeightPercent": 10,
        "WirelessBatteryPollSeconds": 60,
        "WirelessBatteryLowThreshold": 20,
        "IgnoredWirelessDevices": ["mouse"],
        "WirelessDeviceAliases": {"mouse": "Mouse"},
        "WirelessBatteryListenOnly": true,
        "WeatherUnit": "Fahrenheit",
        "MirrorMainDock": true
    }"#;
    let mut parsed: DockSettings = serde_json::from_str(raw).unwrap();
    assert!(!parsed.previews_enabled);
    assert!(!parsed.notification_badges_enabled);
    // Retired typed keys have no field anymore: plain serde tolerates them via
    // `extra`, and the struct migration drops them without touching live fields.
    for key in [
        "ShowMedia",
        "ShowFocus",
        "ShowAudio",
        "ShowQuickSettings",
        "WheelVolumeEnabled",
        "AiUsageProviders",
        "ThemeApplicationIcons",
    ] {
        assert!(
            parsed.extra.contains_key(key),
            "{key} must survive plain serde"
        );
    }
    parsed.migrate_legacy();
    for key in [
        "ShowMedia",
        "ShowFocus",
        "ShowAudio",
        "ShowQuickSettings",
        "WheelVolumeEnabled",
        "AiUsageProviders",
        "ThemeApplicationIcons",
    ] {
        assert!(!parsed.extra.contains_key(key), "{key} must be retired");
    }
    assert_eq!(parsed.focus_minutes, 30);
    assert_eq!(parsed.start_widget_index, 3);
    assert_eq!(parsed.secondary_apps as i32, 1);
    assert!(!parsed.magnification_expands_dock);
    assert_eq!(parsed.dock_width_mode, DockWidthMode::Fill);
    assert_eq!(parsed.dock_height_percent, 10);
    assert_eq!(parsed.wireless_battery_poll_seconds, 60);
    assert!(parsed.wireless_battery_listen_only);
    assert!(parsed.mirror_main_dock);
    assert!(parsed.validate().is_empty(), "{:?}", parsed.validate());
}

#[test]
fn typed_authority_variant_spellings_migrate_on_load() {
    let (dir, path) = temp_settings("typed-authority-variants");
    // Only non-canonical spellings: serde would route these to `extra`, where
    // they used to shadow the typed fields. The per-provider AI ring override
    // map is `extra`-only by design and must survive untouched.
    fs::write(
        &path,
        r#"{
            "weather_unit": "Fahrenheit",
            "wireless_battery_listen_only": true,
            "ignored_wireless_devices": ["mouse", 7, "keyboard"],
            "ai_usage_ring": "Weekly",
            "AiUsageRingOverrides": {"aiusage_claude": "Session"}
        }"#,
    )
    .unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.weather_unit, TemperatureUnit::Fahrenheit);
    assert!(loaded.wireless_battery_listen_only);
    assert_eq!(loaded.ignored_wireless_devices, ["mouse", "keyboard"]);
    assert_eq!(loaded.ai_usage_ring, AiUsageRing::Weekly);
    for key in [
        "weather_unit",
        "wireless_battery_listen_only",
        "ignored_wireless_devices",
        "ai_usage_ring",
        "WeatherUnit",
        "WirelessBatteryListenOnly",
        "IgnoredWirelessDevices",
        "AiUsageRing",
    ] {
        assert!(
            !loaded.extra.contains_key(key),
            "migrated key {key} must not survive in extra"
        );
    }
    assert_eq!(
        loaded
            .extra
            .get("AiUsageRingOverrides")
            .and_then(|v| v.get("aiusage_claude"))
            .and_then(serde_json::Value::as_str),
        Some("Session")
    );
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());

    // The migrated values round-trip through the canonical typed keys only.
    save_to(&path, &loaded).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("\"WeatherUnit\": \"Fahrenheit\""), "{raw}");
    assert!(raw.contains("\"AiUsageRingOverrides\""), "{raw}");
    assert!(!raw.contains("weather_unit"), "{raw}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn typed_authority_canonical_key_wins_over_variant_spelling() {
    let (dir, path) = temp_settings("typed-authority-canonical-wins");
    fs::write(
        &path,
        r#"{
            "WeatherUnit": "Celsius",
            "weather_unit": "Fahrenheit",
            "WirelessBatteryListenOnly": false,
            "wireless_battery_listen_only": true,
            "IgnoredWirelessDevices": ["typed"],
            "ignored_wireless_devices": ["stale"],
            "AiUsageRing": "Session",
            "ai_usage_ring": "Weekly"
        }"#,
    )
    .unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.weather_unit, TemperatureUnit::Celsius);
    assert!(!loaded.wireless_battery_listen_only);
    assert_eq!(loaded.ignored_wireless_devices, ["typed"]);
    assert_eq!(loaded.ai_usage_ring, AiUsageRing::Session);
    for key in [
        "weather_unit",
        "wireless_battery_listen_only",
        "ignored_wireless_devices",
        "ai_usage_ring",
    ] {
        assert!(
            !loaded.extra.contains_key(key),
            "variant {key} must be dropped on load"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn typed_authority_extra_variants_migrate_over_defaults_only() {
    // Plain-serde callers bypass raw-JSON normalization; `migrate_legacy`
    // adopts a variant copy only over the typed default and drops the copy.
    let mut parsed: DockSettings = serde_json::from_str(
        r#"{
            "weather_unit": "Fahrenheit",
            "wireless_battery_listen_only": true,
            "ignored_wireless_devices": ["mouse"],
            "ai_usage_ring": "5h"
        }"#,
    )
    .unwrap();
    parsed.migrate_legacy();
    assert_eq!(parsed.weather_unit, TemperatureUnit::Fahrenheit);
    assert!(parsed.wireless_battery_listen_only);
    assert_eq!(parsed.ignored_wireless_devices, ["mouse"]);
    assert_eq!(parsed.ai_usage_ring, AiUsageRing::Session);
    assert!(
        parsed.extra.is_empty(),
        "{:?}",
        parsed.extra.keys().collect::<Vec<_>>()
    );

    // A non-default canonical value is never overwritten by a variant copy.
    let mut parsed: DockSettings = serde_json::from_str(
        r#"{
            "WeatherUnit": "Fahrenheit",
            "weather_unit": "Celsius",
            "WirelessBatteryListenOnly": true,
            "wireless_battery_listen_only": false,
            "IgnoredWirelessDevices": ["typed"],
            "ignored_wireless_devices": ["stale"],
            "AiUsageRing": "Weekly",
            "ai_usage_ring": "Session"
        }"#,
    )
    .unwrap();
    parsed.migrate_legacy();
    assert_eq!(parsed.weather_unit, TemperatureUnit::Fahrenheit);
    assert!(parsed.wireless_battery_listen_only);
    assert_eq!(parsed.ignored_wireless_devices, ["typed"]);
    assert_eq!(parsed.ai_usage_ring, AiUsageRing::Weekly);
}

#[test]
fn worldclock_and_finance_instance_lists_migrate_from_variant_spellings() {
    // Cities picked under a variant spelling landed in `extra`, not the typed
    // field; the finance lists likewise sat under spellings the exact-key
    // readers miss (or as one comma-separated string). Migration adopts them
    // so nobody has to redo the setup after upgrading.
    let mut parsed: DockSettings = serde_json::from_str(
        r#"{
            "WorldClockCities": ["tokyo", "london"],
            "currency_extra_pairs": ["EUR-TRY", "GBP-TRY"],
            "CryptoWatchlist": "SOL,ETH",
            "stockmarket_extra_symbols": ["NVDA"]
        }"#,
    )
    .unwrap();
    parsed.migrate_legacy();

    assert_eq!(parsed.worldclock_cities, ["tokyo", "london"]);
    assert_eq!(
        parsed.currency_extra_pairs(),
        [
            ("EUR".to_owned(), "TRY".to_owned()),
            ("GBP".to_owned(), "TRY".to_owned())
        ]
    );
    assert!(parsed.crypto_watchlist().contains(&"SOL".to_owned()));
    assert_eq!(parsed.stock_market_extra_symbols(), ["NVDA"]);
    for key in [
        "WorldClockCities",
        "currency_extra_pairs",
        "stockmarket_extra_symbols",
    ] {
        assert!(
            !parsed.extra.contains_key(key),
            "variant {key} must be dropped"
        );
    }
    assert!(parsed.extra.contains_key("CurrencyExtraPairs"));
    assert!(parsed.extra.contains_key("CryptoWatchlist"));
    assert!(parsed.extra.contains_key("StockMarketExtraSymbols"));

    // A canonical typed value always wins over a variant copy.
    let mut parsed: DockSettings = serde_json::from_str(
        r#"{
            "WorldclockCities": ["tokyo"],
            "WorldClockCities": ["london"],
            "CurrencyExtraPairs": ["EUR-TRY"],
            "currency_extra_pairs": ["GBP-TRY"]
        }"#,
    )
    .unwrap();
    parsed.migrate_legacy();
    assert_eq!(parsed.worldclock_cities, ["tokyo"]);
    assert_eq!(
        parsed.currency_extra_pairs(),
        [("EUR".to_owned(), "TRY".to_owned())]
    );
    assert!(!parsed.extra.contains_key("currency_extra_pairs"));

    // The raw-JSON path adopts onto the canonical keys before serde as well.
    let normalized = normalize_legacy_json(
        r#"{"worldclock_cities": ["tokyo"], "currency_extra_pairs": ["EUR-TRY"]}"#,
    );
    assert!(normalized.contains("\"WorldclockCities\""), "{normalized}");
    assert!(
        normalized.contains("\"CurrencyExtraPairs\""),
        "{normalized}"
    );
    assert!(!normalized.contains("currency_extra_pairs"), "{normalized}");
}

#[test]
fn git_instance_lists_migrate_from_variant_spellings() {
    // Extra repo paths / usernames under variant spellings (or one
    // comma-separated string) adopt onto the canonical `extra` keys.
    let mut parsed: DockSettings = serde_json::from_str(
        r#"{
            "GitStatusRepoPath": "D:\\repos\\main",
            "git_status_extra_repo_paths": ["D:\\repos\\other"],
            "GitHubActivityExtraUsernames": "octocat,hubber"
        }"#,
    )
    .unwrap();
    parsed.migrate_legacy();

    assert_eq!(parsed.git_status_extra_repo_paths(), ["D:\\repos\\other"]);
    assert_eq!(
        parsed.github_activity_extra_usernames(),
        ["octocat", "hubber"]
    );
    assert!(!parsed.extra.contains_key("git_status_extra_repo_paths"));
    assert!(parsed.extra.contains_key("GitStatusExtraRepoPaths"));
    assert!(parsed.extra.contains_key("GitHubActivityExtraUsernames"));

    // A canonical array always wins over a variant copy.
    let mut parsed: DockSettings = serde_json::from_str(
        r#"{
            "GitStatusExtraRepoPaths": ["D:\\repos\\kept"],
            "git_status_extra_repo_paths": ["D:\\repos\\dropped"]
        }"#,
    )
    .unwrap();
    parsed.migrate_legacy();
    assert_eq!(parsed.git_status_extra_repo_paths(), ["D:\\repos\\kept"]);
    assert!(!parsed.extra.contains_key("git_status_extra_repo_paths"));

    // The raw-JSON path adopts onto the canonical keys before serde as well.
    let normalized = normalize_legacy_json(
        r#"{"github_activity_extra_usernames": ["octocat"], "gitstatus_extra_repo_paths": ["D:\\repos\\x"]}"#,
    );
    assert!(
        normalized.contains("\"GitHubActivityExtraUsernames\""),
        "{normalized}"
    );
    assert!(
        normalized.contains("\"GitStatusExtraRepoPaths\""),
        "{normalized}"
    );
    assert!(
        !normalized.contains("github_activity_extra_usernames"),
        "{normalized}"
    );
}
#[test]
fn weather_and_prayer_extra_locations_round_trip_cap_and_remove() {
    let mut parsed = DockSettings {
        weather_city: "Istanbul".to_owned(),
        prayer_country: "TR".to_owned(),
        prayer_city: "Istanbul".to_owned(),
        ..Default::default()
    };
    // Primary duplicates, case duplicates and slug collisions are dropped;
    // at most 4 locations exist in total.
    parsed.set_weather_extra_cities(&[
        "istanbul".to_owned(),
        "Ankara".to_owned(),
        "ANKARA".to_owned(),
        "New York".to_owned(),
        "New-York".to_owned(),
        "Berlin".to_owned(),
        "London".to_owned(),
    ]);
    assert_eq!(
        parsed.weather_extra_cities(),
        ["Ankara", "New York", "Berlin"]
    );
    assert_eq!(
        parsed.weather_instance_ids(),
        [
            "weather",
            "weather@ankara",
            "weather@new_york",
            "weather@berlin"
        ]
    );
    assert_eq!(
        parsed
            .weather_city_for_widget("weather@new_york")
            .as_deref(),
        Some("New York")
    );
    assert_eq!(
        parsed.weather_city_for_widget("weather").as_deref(),
        Some("Istanbul")
    );
    assert!(parsed.remove_weather_instance("weather@ankara"));
    assert_eq!(parsed.weather_extra_cities(), ["New York", "Berlin"]);
    assert!(!parsed.remove_weather_instance("weather"));

    parsed.set_prayer_extra_locations(&[
        ("TR".to_owned(), "Istanbul".to_owned()),
        ("de".to_owned(), " Berlin ".to_owned()),
        ("DE".to_owned(), "berlin".to_owned()),
        ("US".to_owned(), "New York".to_owned()),
        ("FR".to_owned(), "Paris".to_owned()),
        ("GB".to_owned(), "London".to_owned()),
    ]);
    assert_eq!(
        parsed.prayer_extra_locations(),
        [
            ("DE".to_owned(), "Berlin".to_owned()),
            ("US".to_owned(), "New York".to_owned()),
            ("FR".to_owned(), "Paris".to_owned())
        ]
    );
    assert_eq!(
        parsed.prayer_instance_ids(),
        [
            "prayer",
            "prayer@de_berlin",
            "prayer@us_new_york",
            "prayer@fr_paris"
        ]
    );
    assert_eq!(
        parsed.prayer_location_for_widget("prayer@de_berlin"),
        Some(("DE".to_owned(), "Berlin".to_owned()))
    );
    assert!(parsed.remove_prayer_instance("prayer@de_berlin"));
    assert_eq!(parsed.prayer_extra_locations().len(), 2);
    assert!(!parsed.remove_prayer_instance("prayer"));

    // Slug rules: reused by both widgets, empty for non-ASCII-only names.
    assert_eq!(location_slug("  New   York! "), "new_york");
    assert_eq!(location_slug("İzmir"), "izmir");
    assert_eq!(location_slug("北京"), "");
    assert_eq!(weather_instance_id_at_fallback(), "weather@weather_1");
}

fn weather_instance_id_at_fallback() -> String {
    // A non-ASCII-only city falls back to the positional slug.
    let mut settings = DockSettings {
        weather_city: "Istanbul".to_owned(),
        ..Default::default()
    };
    settings.set_weather_extra_cities(&["北京".to_owned()]);
    settings.weather_instance_ids()[1].clone()
}

#[test]
fn weather_and_prayer_extras_migrate_from_variant_spellings() {
    let mut parsed: DockSettings = serde_json::from_str(
        r#"{
            "weather_city": "Istanbul",
            "weather_extra_cities": ["Ankara"],
            "PrayerCountry": "TR",
            "prayer_city": "Istanbul",
            "prayer_extra_locations": "DE|Berlin,FR|Paris"
        }"#,
    )
    .unwrap();
    parsed.migrate_legacy();
    assert_eq!(parsed.weather_extra_cities(), ["Ankara"]);
    assert_eq!(
        parsed.prayer_extra_locations(),
        [
            ("DE".to_owned(), "Berlin".to_owned()),
            ("FR".to_owned(), "Paris".to_owned())
        ]
    );
    assert!(parsed.extra.contains_key("WeatherExtraCities"));
    assert!(parsed.extra.contains_key("PrayerExtraLocations"));
    assert!(!parsed.extra.contains_key("weather_extra_cities"));

    let normalized = normalize_legacy_json(
        r#"{"weather_extra_cities": ["Ankara"], "prayer_extra_locations": ["DE|Berlin"]}"#,
    );
    assert!(
        normalized.contains("\"WeatherExtraCities\""),
        "{normalized}"
    );
    assert!(
        normalized.contains("\"PrayerExtraLocations\""),
        "{normalized}"
    );
}

#[test]
fn magnification_expands_dock_defaults_to_true_and_round_trips() {
    let (dir, path) = temp_settings("magnification-expands");
    assert!(DockSettings::default().magnification_expands_dock);

    let settings = DockSettings {
        magnification_expands_dock: false,
        ..DockSettings::default()
    };
    save_to(&path, &settings).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("\"MagnificationExpandsDock\": false"), "{raw}");
    let loaded = load_from(&path);
    assert!(!loaded.magnification_expands_dock);
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn search_and_task_view_button_flags_survive_reference_round_trip() {
    // Both buttons are hidden in the reference via these two PascalCase keys. A C# -> Rust ->
    // C# cycle must not turn either one back on.
    let (dir, path) = temp_settings("hide-buttons");
    fs::write(
        &path,
        r#"{
          "ShowSearchButton": false,
          "ShowTaskViewButton": false
        }"#,
    )
    .unwrap();

    let first = load_from(&path);
    assert!(!first.show_search_button);
    assert!(!first.show_task_view_button);
    assert!(first.validate().is_empty(), "{:?}", first.validate());

    save_to(&path, &first).unwrap();
    let written = fs::read_to_string(&path).unwrap();
    assert!(written.contains("\"ShowSearchButton\": false"), "{written}");
    assert!(
        written.contains("\"ShowTaskViewButton\": false"),
        "{written}"
    );
    let second = load_from(&path);
    assert!(!second.show_search_button);
    assert!(!second.show_task_view_button);
    assert_eq!(second, first);
    assert!(second.validate().is_empty(), "{:?}", second.validate());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dock_metrics_and_effective_layout_helpers_match_reference() {
    let compact = dock_metrics::for_size(DockSize::Compact, 1.0, 0);
    let medium = dock_metrics::for_size(DockSize::Medium, 1.0, 0);
    let large = dock_metrics::for_size(DockSize::Large, 1.0, 0);
    assert_eq!((compact.shelf, compact.icon), (48.0, 28.0));
    assert_eq!((medium.shelf, medium.icon), (58.0, 34.0));
    assert_eq!((large.shelf, large.icon), (66.0, 38.0));
    assert_eq!(compact.surface_height(), 44.0);

    let mut settings = DockSettings::default();
    // Auto has no saved content width: the reference minimum surface width is used.
    assert_eq!(
        effective_width(&settings, 1920.0),
        dock_metrics::MIN_DOCK_SURFACE_WIDTH
    );
    settings.dock_width_mode = DockWidthMode::Pixels;
    settings.dock_width_pixels = 900;
    assert_eq!(effective_width(&settings, 1920.0), 900.0);
    settings.dock_width_mode = DockWidthMode::Percent;
    settings.dock_width_percent = 60;
    assert_eq!(effective_width(&settings, 1920.0), 1152.0);
    settings.dock_width_mode = DockWidthMode::Fill;
    assert_eq!(effective_width(&settings, 1366.0), 1366.0);

    settings.dock_width_mode = DockWidthMode::Auto;
    assert_eq!(effective_height(&settings), 44.0);
    settings.dock_height_mode = DockHeightMode::Fill;
    assert_eq!(effective_height(&settings), 44.0);
    settings.dock_height_mode = DockHeightMode::Pixels;
    settings.dock_height_pixels = 80;
    assert_eq!(effective_height_for(&settings, 1080.0), 80.0);
    settings.dock_height_mode = DockHeightMode::Percent;
    settings.dock_height_percent = 5;
    assert_eq!(effective_height_for(&settings, 1920.0), 96.0);

    settings.dock_top_gap_unit = DockGapUnit::Pixels;
    settings.dock_top_gap_pixels = 12;
    assert_eq!(effective_top_gap(&settings), 12);
    settings.dock_top_gap_unit = DockGapUnit::Percent;
    settings.dock_top_gap_percent = 25;
    assert_eq!(effective_top_gap_for(&settings, 1920.0), 480);
    settings.dock_bottom_gap_unit = DockGapUnit::Pixels;
    settings.dock_bottom_gap_pixels = -4;
    assert_eq!(effective_bottom_gap(&settings), 0);
    settings.dock_bottom_gap_unit = DockGapUnit::Percent;
    settings.dock_bottom_gap_percent = 3;
    assert_eq!(effective_bottom_gap_for(&settings, 1920.0), 58);
}

#[test]
fn widget_density_override_and_shrink_priority_are_exposed() {
    let mut settings = DockSettings::default();
    assert_eq!(widget_density_for(&settings, "Clock"), 1.0);
    settings
        .widget_density_overrides
        .insert("clock".to_owned(), WidgetDensityMode::Compact);
    assert_eq!(
        resolve_widget_density(&settings, "CLOCK"),
        WidgetDensityMode::Compact
    );
    assert_eq!(widget_density_for(&settings, "Clock"), 0.82);
    settings.global_widget_density = WidgetDensityMode::Full;
    assert_eq!(widget_density_for(&settings, "Media"), 1.0);

    assert_eq!(widget_shrink_priority("media"), 10);
    assert_eq!(widget_shrink_priority("Weather"), 15);
    assert_eq!(widget_shrink_priority("Clock"), 80);
    assert_eq!(widget_shrink_priority("nothing-special"), 100);
}

#[test]
fn full_profile_applies_all_fifteen_scoped_fields() {
    let mut settings = DockSettings {
        theme_pack: "previous".to_owned(),
        custom_launcher_hotkey: Some("Ctrl+Alt+L".to_owned()),
        ..DockSettings::default()
    };
    let profile = DockProfile {
        name: "Work".to_owned(),
        position: DockPosition::Center,
        size: DockSize::Compact,
        hidden_apps: vec!["old.exe".to_owned()],
        enabled_widgets: vec!["clock".to_owned(), "media".to_owned()],
        installed_widgets: vec!["Clock".to_owned()],
        widget_order: vec!["media".to_owned(), "clock".to_owned()],
        dock_item_order: vec!["start".to_owned(), "widget:Clock".to_owned()],
        dock_width_mode: Some(DockWidthMode::Percent),
        dock_width_pixels: Some(1200),
        dock_width_percent: Some(70),
        theme: Some(AppTheme::Dark),
        theme_pack: Some("nord".to_owned()),
        launcher_hotkey: Some(HotkeyChoice::CtrlSpace),
        dock_hotkey: Some(HotkeyChoice::WinAltD),
        auto_hide: AutoHideMode::Smart,
        custom_launcher_hotkey: Some("Ctrl+Alt+W".to_owned()),
        custom_dock_hotkey: None,
        extra: serde_json::Map::new(),
    };

    apply_full_profile(&mut settings, &profile);

    assert_eq!(settings.active_profile.as_deref(), Some("Work"));
    assert_eq!(settings.enabled_widgets, ["Clock", "Media"]);
    assert_eq!(settings.installed_widgets, ["Clock", "Media"]);
    assert_eq!(settings.widget_order, ["Media", "Clock"]);
    assert_eq!(settings.dock_item_order, ["start", "widget:Clock"]);
    assert_eq!(settings.dock_width_mode, DockWidthMode::Percent);
    assert_eq!(settings.dock_width_pixels, 1200);
    assert_eq!(settings.dock_width_percent, 70);
    assert_eq!(settings.theme, AppTheme::Dark);
    assert_eq!(settings.theme_pack, "nord");
    assert_eq!(settings.launcher_hotkey, HotkeyChoice::CtrlSpace);
    assert_eq!(
        settings.custom_launcher_hotkey.as_deref(),
        Some("Ctrl+Alt+W")
    );
    assert_eq!(settings.dock_hotkey, HotkeyChoice::WinAltD);
    assert_eq!(settings.custom_dock_hotkey, None);
    assert_eq!(settings.auto_hide, AutoHideMode::Smart);
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn legacy_profile_only_switches_the_active_name() {
    let mut settings = DockSettings {
        theme: AppTheme::Dark,
        auto_hide: AutoHideMode::Always,
        ..DockSettings::default()
    };
    apply_full_profile(
        &mut settings,
        &DockProfile {
            name: "Legacy".to_owned(),
            ..DockProfile::default()
        },
    );
    assert_eq!(settings.active_profile.as_deref(), Some("Legacy"));
    assert_eq!(settings.theme, AppTheme::Dark);
    assert_eq!(settings.auto_hide, AutoHideMode::Always);
}

#[test]
fn old_settings_with_retired_provider_data_are_migrated() {
    // Built from parts so the retired name is not reintroduced into the source tree.
    let retired_name = "Anti".to_owned() + "Gravity";
    let retired_widget = format!("AiUsage{retired_name}");
    let retired_groups_key = format!("{retired_name}Groups");
    let raw = format!(
        r#"{{
            "Widgets": ["Clock", "{retired_widget}"],
            "InstalledWidgets": ["{retired_widget}"],
            "WidgetDensityOverrides": {{"{retired_widget}": "Compact"}},
            "AiUsageProviders": "Claude, {retired_name}",
            "{retired_groups_key}": "All"
        }}"#
    );
    let normalized = normalize_legacy_json(&raw);
    let mut settings: DockSettings = serde_json::from_str(&normalized).unwrap();
    assert_eq!(settings.enabled_widgets, ["Clock"]);
    assert_eq!(settings.installed_widgets, [] as [std::string::String; 0]);
    assert!(settings.widget_density_overrides.is_empty());
    assert!(!settings.extra.contains_key("AiUsageProviders"));
    assert!(!is_supported_widget_id(&retired_widget));
    assert!(!settings.is_widget_enabled(&retired_widget));
    settings.migrate_legacy();
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());

    // A numeric flag with the retired bit set must survive normalization as well.
    let numeric = normalize_legacy_json(r#"{"AiUsageProviders":255}"#);
    let numeric: DockSettings = serde_json::from_str(&numeric).unwrap();
    assert!(!numeric.extra.contains_key("AiUsageProviders"));
    assert!(numeric.validate().is_empty(), "{:?}", numeric.validate());
}

#[test]
fn removed_onboarding_progress_is_discarded_when_loading_settings() {
    let (dir, path) = temp_settings("removed-onboarding-progress");
    fs::write(
        &path,
        r#"{"OpenTaskbarGettingStarted":{"state":"completed"}}"#,
    )
    .unwrap();

    let loaded = load_from(&path);
    assert!(!loaded.extra.contains_key("OpenTaskbarGettingStarted"));

    save_to(&path, &loaded).unwrap();
    let serialized = fs::read_to_string(&path).unwrap();
    assert!(!serialized.contains("OpenTaskbarGettingStarted"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn struct_migration_drops_retired_provider_data() {
    let retired_widget = format!("AiUsage{}", "Anti".to_owned() + "Gravity");
    let raw = format!(r#"{{"Widgets":["Clock","{retired_widget}"],"AiUsageProviders":255}}"#);
    let mut settings: DockSettings = serde_json::from_str(&raw).unwrap();
    settings.migrate_legacy();
    assert_eq!(settings.enabled_widgets, ["Clock"]);
    assert_eq!(settings.installed_widgets, ["Clock"]);
    assert!(!settings.extra.contains_key("AiUsageProviders"));
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn shared_paths_point_at_the_reference_folder() {
    assert_eq!(paths::APP_DATA_FOLDER_NAME, "OpenTaskbar");
    assert_eq!(paths::settings_path().file_name().unwrap(), "settings.json");
    assert_eq!(paths::rust_log_path().file_name().unwrap(), "log.txt");
    assert_eq!(paths::theme_root().file_name().unwrap(), "Themes");
    assert_eq!(paths::secrets_dir().file_name().unwrap(), "secrets");
    assert_eq!(
        paths::watchdog_path().file_name().unwrap(),
        "OpenTaskbarWatchdog.exe"
    );
    assert_eq!(
        paths::render_mode_path().file_name().unwrap(),
        "render-mode.json"
    );
    assert_eq!(
        paths::journal_path("taskbar-state.txt")
            .file_name()
            .unwrap(),
        "taskbar-state.txt"
    );
    for path in [
        paths::settings_path(),
        paths::rust_log_path(),
        paths::theme_root(),
        paths::journal_path("flyout-positions.txt"),
    ] {
        assert!(
            path.to_string_lossy().contains("OpenTaskbar"),
            "{} must use the shared folder",
            path.display()
        );
    }
}

#[test]
fn reference_save_preserves_rust_only_keys_across_a_rust_round_trip() {
    // Shape of a settings.json after `[JsonExtensionData]` has written it back.
    let (dir, path) = temp_settings("reference-extension-data");
    let raw = r#"{
        "Widgets": ["Clock", "Media"],
        "InstalledWidgets": ["Clock", "Media"],
        "EnabledWidgets": ["Clock", "Media"],
        "ThemeTokens": {"shell": {"accent": "aurora"}},
        "AnimationFps": 45,
        "UiFontFamily": "Segoe UI",
        "FisheyeIntensity": "Strong",
        "MiddleClickAction": "CloseWindow",
        "UserPinnedApps": ["C:\\Apps\\a.exe"],
        "ShowStartButton": true,
        "DynamicIslandEnable": true,
        "DynamicIslandEnabled": true,
        "FutureReferenceSwitch": {"on": true}
    }"#;
    fs::write(&path, raw).unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.animation_fps, Some(45));
    assert_eq!(loaded.ui_font_family, "Segoe UI");
    assert!(loaded.extra.get("ThemeTokens").is_some());
    assert!(loaded.extra.get("FutureReferenceSwitch").is_some());

    save_to(&path, &loaded).unwrap();
    let written: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    for key in [
        "ThemeTokens",
        "AnimationFps",
        "UiFontFamily",
        "FisheyeIntensity",
        "MiddleClickAction",
        "UserPinnedApps",
        "ShowStartButton",
        "DynamicIslandEnable",
        "DynamicIslandEnabled",
        "FutureReferenceSwitch",
    ] {
        assert!(
            written.get(key).is_some(),
            "Rust dropped reference key {key}"
        );
    }
    let reloaded = load_from(&path);
    assert_eq!(reloaded, loaded);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rust_save_emits_the_keys_the_reference_loader_needs() {
    let (dir, path) = temp_settings("rust-to-reference");
    let mut settings = DockSettings::default();
    settings.set_widget_enabled("stats", true);
    settings.dock_width_mode = DockWidthMode::Fill;
    settings.focus_mode = true;
    settings.dynamic_island_enable = false;
    settings
        .dynamic_island_placements
        .insert("clock".to_owned(), "*".to_owned());
    save_to(&path, &settings).unwrap();

    let root: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(root["Widgets"], root["EnabledWidgets"]);
    assert_eq!(root["ShowClock"], root["ShowClockWidget"]);
    assert_eq!(root["ShowSystemStats"], root["ShowSystemStatsWidget"]);
    assert_eq!(root["FocusModeEnabled"], root["FocusMode"]);
    assert_eq!(root["PinnedTrayIcons"], root["UserPinnedBackgroundApps"]);
    assert_eq!(root["DockWidthMode"], "Fill");
    assert!(root.get("Layout").is_none() && root.get("FullWidth").is_none());
    assert_eq!(root["DynamicIslandEnabled"], false);
    assert_eq!(root["DynamicIslandEnable"], false);
    assert!(root["DynamicIslandPlacements"].get("Clock").is_some());

    // The reference loader repairs and validates the same object without resetting it.
    let reloaded = load_from(&path);
    assert!(reloaded.validate().is_empty(), "{:?}", reloaded.validate());
    assert!(reloaded.dock_width_mode == DockWidthMode::Fill && reloaded.focus_mode);
    assert!(!reloaded.dynamic_island_enable);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_full_width_bool_migrates_to_fill_width_mode() {
    let (dir, path) = temp_settings("legacy-full-width");
    // The retired bool spelling, with the Auto mode it was written alongside.
    fs::write(&path, r#"{"FullWidth": true, "DockWidthMode": "Auto"}"#).unwrap();
    let loaded = load_from(&path);
    assert_eq!(loaded.dock_width_mode, DockWidthMode::Fill);
    assert!(
        !loaded.extra.contains_key("FullWidth") && !loaded.extra.contains_key("Layout"),
        "retired keys must be dropped after migration"
    );

    // A legacy `false` must not clobber an explicit width mode.
    fs::write(&path, r#"{"FullWidth": false, "DockWidthMode": "Percent"}"#).unwrap();
    assert_eq!(load_from(&path).dock_width_mode, DockWidthMode::Percent);

    // Saving the migrated settings writes only the Fill mode, never the retired keys.
    save_to(&path, &loaded).unwrap();
    let root: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(root["DockWidthMode"], "Fill");
    assert!(root.get("FullWidth").is_none() && root.get("Layout").is_none());
    assert_eq!(load_from(&path).dock_width_mode, DockWidthMode::Fill);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn widget_map_keys_are_canonicalized_for_both_builds() {
    let (dir, path) = temp_settings("widget-map-keys");
    fs::write(
        &path,
        r#"{
            "Widgets": ["stats", "aiusage_claude", "keyboard"],
            "InstalledWidgets": ["stats", "aiusage_claude", "keyboard"],
            "WidgetDensityOverrides": {"stats": "Compact", "keyboard": "Full"},
            "DynamicIslandPlacements": {"stats": "*"},
            "DockItemOrder": ["start", "widget:stats", "widget:aiusage_claude"],
            "Profiles": [{"Name":"P","Widgets":["stats"],"InstalledWidgets":["stats"],"DockItemOrder":["widget:keyboard"]}]
        }"#,
    )
    .unwrap();
    let loaded = load_from(&path);
    assert_eq!(
        loaded.enabled_widgets,
        ["SystemStats", "AiUsageClaude", "KeyboardLayout"]
    );
    assert_eq!(
        loaded.widget_density_overrides.get("SystemStats"),
        Some(&WidgetDensityMode::Compact)
    );
    assert_eq!(
        loaded.widget_density_overrides.get("KeyboardLayout"),
        Some(&WidgetDensityMode::Full)
    );
    assert_eq!(
        loaded
            .dynamic_island_placements
            .get("SystemStats")
            .map(String::as_str),
        Some("*")
    );
    assert_eq!(
        loaded.dock_item_order,
        ["start", "widget:SystemStats", "widget:AiUsageClaude"]
    );
    assert_eq!(
        loaded.profiles[0].dock_item_order,
        ["widget:KeyboardLayout"]
    );
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());

    save_to(&path, &loaded).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("\"SystemStats\": \"Compact\""), "{raw}");
    assert!(raw.contains("\"SystemStats\": \"*\""), "{raw}");
    assert!(raw.contains("widget:SystemStats"), "{raw}");
    assert!(!raw.contains("\"stats\""), "{raw}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_saves_use_unique_temporary_files_and_keep_valid_json() {
    let (dir, path) = temp_settings("concurrent-writes");
    let handles: Vec<_> = (0..8)
        .map(|index| {
            let path = path.clone();
            std::thread::spawn(move || {
                let settings = DockSettings {
                    weather_city: format!("City-{index}"),
                    ..DockSettings::default()
                };
                save_to(&path, &settings)
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap().unwrap();
    }
    let raw = fs::read_to_string(&path).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(parsed.get("WeatherCity").is_some());
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("settings.json.")
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "temporary files must be renamed away: {leftovers:?}"
    );
    assert_eq!(load_from(&path).validate(), [] as [&str; 0]);
    let _ = fs::remove_dir_all(&dir);
}
#[test]
fn display_care_settings_survive_reference_load_save_load() {
    let (dir, path) = temp_settings("display-care");
    fs::write(
        &path,
        r#"{
          "DockBackground": "TrueBlack",
          "OledReduceGlowEnabled": true,
          "BurnInShiftEnabled": true,
          "BurnInShiftMinutes": 60,
          "OledAutoTriggerEnabled": true,
          "OledLowBatteryThreshold": 20,
          "OledAutoOnNightLight": true,
          "AmbientModeEnabled": true,
          "AnimationFpsCap": 60,
          "FutureDisplayCareKey": "keep-me"
        }"#,
    )
    .unwrap();

    let first = load_from(&path);
    assert_eq!(first.dock_background, SurfaceBackground::TrueBlack);
    assert!(first.oled_reduce_glow_enabled);
    assert!(first.burn_in_shift_enabled);
    assert_eq!(first.burn_in_shift_minutes, 60);
    assert!(first.oled_auto_trigger_enabled);
    assert_eq!(first.oled_low_battery_threshold, 20);
    assert!(first.oled_auto_on_night_light);
    assert!(first.ambient_mode_enabled);
    assert_eq!(first.animation_fps_cap, 60);
    assert!(first.validate().is_empty(), "{:?}", first.validate());
    assert_eq!(
        first
            .extra
            .get("FutureDisplayCareKey")
            .and_then(|value| value.as_str()),
        Some("keep-me")
    );

    save_to(&path, &first).unwrap();
    let saved = fs::read_to_string(&path).unwrap();
    for key in [
        "DockBackground",
        "OledReduceGlowEnabled",
        "BurnInShiftEnabled",
        "BurnInShiftMinutes",
        "OledAutoTriggerEnabled",
        "OledLowBatteryThreshold",
        "OledAutoOnNightLight",
        "AmbientModeEnabled",
        "AnimationFpsCap",
    ] {
        assert!(saved.contains(&format!("\"{key}\"")), "{key} was not saved");
    }

    let second = load_from(&path);
    assert_eq!(second, first);
    assert!(second.extra.contains_key("FutureDisplayCareKey"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn invalid_display_care_values_fall_back_to_defaults() {
    for (name, key, value) in [
        ("minutes-low", "BurnInShiftMinutes", "4"),
        ("minutes-high", "BurnInShiftMinutes", "121"),
        ("threshold", "OledLowBatteryThreshold", "15"),
        ("fps-cap", "AnimationFpsCap", "90"),
    ] {
        let (dir, path) = temp_settings(name);
        fs::write(&path, format!(r#"{{"Theme":"Dark","{key}":{value}}}"#)).unwrap();
        let loaded = load_from(&path);
        assert_eq!(
            loaded,
            DockSettings::default(),
            "{key}={value} was accepted"
        );
        assert!(
            fs::read_dir(&dir).unwrap().flatten().any(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with("settings.json.invalid-")),
            "an invalid {key} must back up the rejected file"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn boundary_display_care_values_are_accepted() {
    let (dir, path) = temp_settings("display-care-bounds");
    fs::write(
        &path,
        r#"{
          "BurnInShiftMinutes": 5,
          "OledLowBatteryThreshold": 50,
          "AnimationFpsCap": 120
        }"#,
    )
    .unwrap();
    let loaded = load_from(&path);
    assert_eq!(loaded.burn_in_shift_minutes, 5);
    assert_eq!(loaded.oled_low_battery_threshold, 50);
    assert_eq!(loaded.animation_fps_cap, 120);
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn comma_separated_ai_provider_flags_survive_legacy_migration() {
    let (dir, path) = temp_settings("ai-flags-csv");
    fs::write(
        &path,
        r#"{
            "Widgets": ["AiUsage"],
            "InstalledWidgets": ["AiUsage"],
            "AiUsageProviders": "Claude, Codex"
        }"#,
    )
    .unwrap();
    let loaded = load_from(&path);
    assert!(
        loaded.is_widget_enabled("AiUsageClaude"),
        "Claude was dropped: {:?}",
        loaded.enabled_widgets
    );
    assert!(
        loaded.is_widget_enabled("AiUsageCodex"),
        "Codex was dropped: {:?}",
        loaded.enabled_widgets
    );
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());

    save_to(&path, &loaded).unwrap();
    let reloaded = load_from(&path);
    assert!(reloaded.is_widget_enabled("AiUsageClaude"));
    assert!(reloaded.is_widget_enabled("AiUsageCodex"));
    assert!(reloaded.validate().is_empty(), "{:?}", reloaded.validate());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn profile_without_a_theme_pack_preserves_the_current_pack() {
    let mut settings = DockSettings {
        theme_pack: "previous".to_owned(),
        ..DockSettings::default()
    };
    let profile = DockProfile {
        name: "Partial".to_owned(),
        theme: Some(AppTheme::Light),
        enabled_widgets: vec!["Clock".to_owned()],
        installed_widgets: vec!["Clock".to_owned()],
        ..DockProfile::default()
    };
    apply_full_profile(&mut settings, &profile);
    assert_eq!(settings.theme_pack, "previous");
    assert_eq!(settings.theme, AppTheme::Light);
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn mixed_case_custom_ids_canonicalize_through_every_collection() {
    assert_eq!(
        canonical_widget_setting_id("CUSTOM:Usd-Try"),
        "custom:Usd-Try"
    );
    let mut direct = DockSettings::default();
    direct.set_widget_enabled("CUSTOM:Direct", true);
    assert!(direct.is_widget_enabled("custom:direct"));
    assert_eq!(direct.enabled_widgets, ["custom:Direct"]);

    let (dir, path) = temp_settings("custom-mixed-case");
    fs::write(
        &path,
        r#"{
            "Widgets": ["CUSTOM:Usd-Try", "Clock"],
            "InstalledWidgets": ["custom:Usd-Try", "Clock"],
            "WidgetDensityOverrides": {"CUSTOM:Usd-Try": "Compact"},
            "DynamicIslandPlacements": {"CUSTOM:Usd-Try": "*"},
            "DynamicIslandWidgetOrders": {"DISPLAY1": ["CUSTOM:Usd-Try"]},
            "Profiles": [{
                "Name": "P",
                "Widgets": ["CUSTOM:Usd-Try"],
                "InstalledWidgets": ["custom:Usd-Try"]
            }]
        }"#,
    )
    .unwrap();
    let loaded = load_from(&path);
    assert_eq!(loaded.enabled_widgets, ["custom:Usd-Try", "Clock"]);
    assert_eq!(loaded.installed_widgets, ["custom:Usd-Try", "Clock"]);
    assert_eq!(
        loaded.widget_density_overrides.get("custom:Usd-Try"),
        Some(&WidgetDensityMode::Compact)
    );
    assert_eq!(
        loaded
            .dynamic_island_placements
            .get("custom:Usd-Try")
            .map(String::as_str),
        Some("*")
    );
    assert_eq!(
        loaded.dynamic_island_widget_orders.get("DISPLAY1").unwrap(),
        &vec!["custom:Usd-Try".to_owned()]
    );
    assert_eq!(loaded.profiles[0].enabled_widgets, ["custom:Usd-Try"]);
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());

    save_to(&path, &loaded).unwrap();
    let reloaded = load_from(&path);
    assert_eq!(reloaded, loaded);
    assert!(reloaded.validate().is_empty(), "{:?}", reloaded.validate());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn density_overrides_resolve_through_legacy_id_spellings() {
    let settings = DockSettings {
        global_widget_density: WidgetDensityMode::Full,
        widget_density_overrides: std::collections::BTreeMap::from([(
            "SystemStats".to_owned(),
            WidgetDensityMode::Compact,
        )]),
        ..DockSettings::default()
    };
    assert_eq!(
        resolve_widget_density(&settings, "stats"),
        WidgetDensityMode::Compact
    );
    assert_eq!(
        resolve_widget_density(&settings, "SystemStats"),
        WidgetDensityMode::Compact
    );
    assert_eq!(
        resolve_widget_density(&settings, "Media"),
        WidgetDensityMode::Full
    );
}

#[test]
fn custom_widget_ids_are_supported_but_constrained() {
    assert!(is_supported_widget_id("custom:usd-try"));
    assert!(is_supported_widget_id("CUSTOM:Clock_2"));
    assert!(!is_supported_widget_id("custom:"));
    assert!(!is_supported_widget_id("custom:../evil"));
    assert!(!is_supported_widget_id("custom:a/b"));
    assert_eq!(
        canonical_widget_setting_id("custom:usd-try"),
        "custom:usd-try"
    );

    let mut settings = DockSettings::default();
    settings.set_widget_enabled("custom:usd-try", true);
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
    assert!(settings.is_widget_enabled("custom:usd-try"));
}

#[test]
fn dock_item_order_shell_tokens_do_not_disable_search_or_tray_buttons() {
    let raw = r#"{
        "ShowSearchButton": true,
        "ShowTaskViewButton": true,
        "ShowTrayButton": true,
        "DockItemOrder": ["start", "search", "taskview", "tray", "bin"],
        "Widgets": ["Clock"]
    }"#;
    let normalized = normalize_legacy_json(raw);
    let mut settings: DockSettings = serde_json::from_str(&normalized).unwrap();
    assert!(settings.show_search_button);
    assert!(settings.show_task_view_button);
    assert!(settings.show_tray_button);

    settings.migrate_legacy();
    assert!(settings.show_search_button);
    assert!(settings.show_task_view_button);
    assert!(settings.show_tray_button);

    // Actual retired widget tokens (`widget:Search`, `widget:Tray`) still migrate as expected.
    let legacy_raw = r#"{
        "ShowSearchButton": true,
        "ShowTrayButton": true,
        "DockItemOrder": ["start", "widget:Search", "widget:Tray"],
        "Widgets": ["Clock"]
    }"#;
    let legacy_normalized = normalize_legacy_json(legacy_raw);
    let legacy: DockSettings = serde_json::from_str(&legacy_normalized).unwrap();
    assert!(!legacy.show_search_button);
    assert!(!legacy.show_tray_button);
    assert_eq!(legacy.dock_item_order, ["start"]);
}

#[test]
fn shell_button_colors_are_saved_only_once_chosen() {
    let unset = serde_json::to_value(DockSettings::default()).unwrap();
    for key in [
        "StartButtonColor",
        "SearchButtonColor",
        "TaskViewButtonColor",
    ] {
        assert!(unset.get(key).is_none(), "{key} must not be written");
    }

    let chosen: DockSettings =
        serde_json::from_str(r##"{"TaskViewButtonColor":"#10B981"}"##).unwrap();
    assert_eq!(chosen.task_view_button_color.as_deref(), Some("#10B981"));
    assert_eq!(chosen.start_button_color, None);
    let saved = serde_json::to_value(chosen).unwrap();
    assert_eq!(saved["TaskViewButtonColor"], "#10B981");
}

#[test]
fn notification_center_button_defaults_off_and_round_trips() {
    let default_settings = DockSettings::default();
    assert!(!default_settings.show_notification_center_button);

    let from_empty: DockSettings = serde_json::from_str("{}").unwrap();
    assert!(!from_empty.show_notification_center_button);

    let enabled: DockSettings =
        serde_json::from_str(r#"{"ShowNotificationCenterButton":true}"#).unwrap();
    assert!(enabled.show_notification_center_button);
    let saved = serde_json::to_value(enabled).unwrap();
    assert_eq!(saved["ShowNotificationCenterButton"], true);
}

#[test]
fn settings_update_serializes_read_modify_write_across_handles() {
    use opentaskbar_core::settings::update_settings;

    let (dir, path) = temp_settings("locked-update");
    save_to(&path, &DockSettings::default()).unwrap();

    // Check the OS lock using an independent handle while a transaction is
    // between reading and writing. A separate writer must wait for commit.
    update_settings(&path, |latest| {
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join(".settings.json.lock"))?;
        assert!(lock.try_lock().is_err());
        let mut next = latest?;
        next.user_pinned_apps.push("first.exe".to_owned());
        Ok(Some(next))
    })
    .unwrap();

    let start = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for index in 0..8 {
            let start = &start;
            let path = &path;
            scope.spawn(move || {
                start.wait();
                update_settings(path, |latest| {
                    let mut next = latest?;
                    next.user_pinned_apps.push(format!("app-{index}.exe"));
                    Ok(Some(next))
                })
                .unwrap();
            });
        }
    });
    let saved = load_from(&path);
    assert_eq!(saved.user_pinned_apps.len(), 9);
    for index in 0..8 {
        assert!(saved.user_pinned_apps.contains(&format!("app-{index}.exe")));
    }
    assert!(saved.user_pinned_apps.contains(&"first.exe".to_owned()));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn update_settings_skips_the_write_when_the_file_already_matches() {
    use opentaskbar_core::settings::update_settings;

    let (dir, path) = temp_settings("no-op-update");
    save_to(&path, &DockSettings::default()).unwrap();
    let before = fs::metadata(&path).unwrap().modified().unwrap();

    // An edit that returns the snapshot unchanged must not touch the file.
    let returned = update_settings(&path, |latest| Ok(Some(latest?))).unwrap();
    assert!(returned.is_some(), "callers still get the snapshot back");
    assert_eq!(
        fs::metadata(&path).unwrap().modified().unwrap(),
        before,
        "a no-op save must not rewrite the file"
    );

    // A real change still writes.
    let mut changed = returned.unwrap();
    changed.theme = AppTheme::Dark;
    update_settings(&path, move |_| Ok(Some(changed))).unwrap();
    assert_eq!(load_from(&path).theme, AppTheme::Dark);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn merged_write_keeps_edits_another_window_saved_after_our_snapshot() {
    // Reproduces the settings-loss race: the dock holds a snapshot, the Settings
    // window saves a theme change, and the dock then writes its own change. A
    // whole-snapshot write used to revert the Settings theme; the merge must keep it.
    let (dir, path) = temp_settings("merge-race");
    let baseline = DockSettings::default();
    save_to(&path, &baseline).unwrap();

    // Settings window: theme -> Dark, persisted while the dock still holds `baseline`.
    let mut from_settings = baseline.clone();
    from_settings.theme = AppTheme::Dark;
    save_to(&path, &from_settings).unwrap();

    // Dock: pins an app, then writes through the merge helper.
    let mut from_dock = baseline.clone();
    from_dock
        .user_pinned_apps
        .push("dock-pinned.exe".to_owned());
    let latest = load_from(&path);
    let merged =
        opentaskbar_core::settings::merge_edited_settings(&baseline, &from_dock, latest).unwrap();
    save_to(&path, &merged).unwrap();

    let saved = load_from(&path);
    assert_eq!(saved.theme, AppTheme::Dark, "Settings theme must survive");
    assert_eq!(saved.user_pinned_apps, ["dock-pinned.exe"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn merged_write_merges_unrelated_map_entries_from_both_windows() {
    // Map fields (placements, `extra`) merge per key so two windows editing
    // different entries both survive instead of the later writer dropping one.
    let baseline = DockSettings::default();
    let mut edited = baseline.clone();
    edited
        .dynamic_island_placements
        .insert("Clock".to_owned(), "*".to_owned());
    edited
        .extra
        .insert("TrayUseCustomMenu".to_owned(), serde_json::json!(true));

    let mut latest = baseline.clone();
    latest
        .dynamic_island_placements
        .insert("Weather".to_owned(), r"\\.\DISPLAY1".to_owned());
    latest.extra.insert(
        "ThemeTokens".to_owned(),
        serde_json::json!({ "Accent": "#112233" }),
    );

    let merged =
        opentaskbar_core::settings::merge_edited_settings(&baseline, &edited, latest).unwrap();
    assert_eq!(merged.dynamic_island_placements.len(), 2);
    assert_eq!(
        merged
            .dynamic_island_placements
            .get("Weather")
            .map(String::as_str),
        Some(r"\\.\DISPLAY1")
    );
    assert!(merged.extra.contains_key("TrayUseCustomMenu"));
    assert!(merged.extra.contains_key("ThemeTokens"));
}

#[test]
fn merged_write_merges_string_array_additions_and_deletions_from_both_windows() {
    // F-1: string-array fields used to take the edited value wholesale, so a
    // concurrent writer's additions to the same list were silently lost.
    let baseline = DockSettings {
        pin_order: Some(vec!["a.exe".to_owned(), "b.exe".to_owned()]),
        widget_order: vec!["Clock".to_owned(), "Weather".to_owned()],
        user_pinned_apps: vec!["x.exe".to_owned(), "y.exe".to_owned()],
        stack_folders: vec![r"C:\a".to_owned()],
        ..DockSettings::default()
    };

    // Edited window: drops a.exe, adds c.exe; reorders widgets and adds Media;
    // reorders pins and adds z.exe; leaves stack folders alone.
    let mut edited = baseline.clone();
    edited.pin_order = Some(vec!["b.exe".to_owned(), "c.exe".to_owned()]);
    edited.widget_order = vec!["Weather".to_owned(), "Clock".to_owned(), "Media".to_owned()];
    edited.user_pinned_apps = vec!["y.exe".to_owned(), "x.exe".to_owned(), "z.exe".to_owned()];

    // Latest window: adds d.exe (keeps a.exe), adds Focus, deletes y.exe, adds a
    // stack folder.
    let mut latest = baseline.clone();
    latest.pin_order = Some(vec![
        "a.exe".to_owned(),
        "b.exe".to_owned(),
        "d.exe".to_owned(),
    ]);
    latest.widget_order = vec!["Clock".to_owned(), "Weather".to_owned(), "Focus".to_owned()];
    latest.user_pinned_apps = vec!["x.exe".to_owned()];
    latest.stack_folders = vec![r"C:\a".to_owned(), r"C:\b".to_owned()];

    let merged =
        opentaskbar_core::settings::merge_edited_settings(&baseline, &edited, latest).unwrap();
    // Edited order first, edited deletions honoured, latest-only additions appended.
    assert_eq!(
        merged.pin_order,
        Some(vec![
            "b.exe".to_owned(),
            "c.exe".to_owned(),
            "d.exe".to_owned()
        ])
    );
    assert_eq!(merged.widget_order, ["Weather", "Clock", "Media", "Focus"]);
    // The latest writer's deletion of a baseline element wins over the edit keeping it.
    assert_eq!(merged.user_pinned_apps, ["x.exe", "z.exe"]);
    // A field only the latest writer changed is untouched by the merge.
    assert_eq!(merged.stack_folders, [r"C:\a", r"C:\b"]);
}

#[test]
fn merged_write_without_concurrent_change_equals_the_edit() {
    let baseline = DockSettings::default();
    let mut edited = baseline.clone();
    edited.auto_hide = AutoHideMode::Always;
    let merged =
        opentaskbar_core::settings::merge_edited_settings(&baseline, &edited, baseline.clone())
            .unwrap();
    assert_eq!(merged, edited);
}

#[test]
fn merged_write_merges_profile_edits_from_both_windows() {
    // Object arrays (`Profiles` keyed by Name) used to be replaced wholesale,
    // so the edited snapshot's profile list silently dropped a profile the
    // other window had just added or edited.
    let profile = |name: &str| DockProfile {
        name: name.to_owned(),
        ..DockProfile::default()
    };
    let baseline = DockSettings {
        profiles: vec![profile("Alpha"), profile("Beta")],
        ..DockSettings::default()
    };

    // Edited window: moves Alpha, changes its size, deletes Beta, adds Gamma.
    let mut edited = baseline.clone();
    edited.profiles[0].position = DockPosition::Left;
    edited.profiles[0].size = DockSize::Large;
    edited.profiles.remove(1);
    edited.profiles.push(profile("Gamma"));

    // Latest window: changes Alpha's theme pack, edits Beta (the edited
    // deletion must still win), and adds Delta.
    let mut latest = baseline.clone();
    latest.profiles[0].theme_pack = Some("nord".to_owned());
    latest.profiles[1].hidden_apps = vec!["beta.exe".to_owned()];
    latest.profiles.push(profile("Delta"));

    let merged =
        opentaskbar_core::settings::merge_edited_settings(&baseline, &edited, latest).unwrap();
    let names: Vec<&str> = merged.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Alpha", "Gamma", "Delta"]);
    let alpha = &merged.profiles[0];
    assert_eq!(
        alpha.position,
        DockPosition::Left,
        "edited edit must survive"
    );
    assert_eq!(alpha.size, DockSize::Large, "edited edit must survive");
    assert_eq!(
        alpha.theme_pack.as_deref(),
        Some("nord"),
        "latest edit to the same profile must survive"
    );
}

#[test]
fn merged_write_merges_app_group_edits_from_both_windows() {
    // `AppGroups` keyed by stable Id: a rename on one side and a member edit
    // plus a new group on the other must all survive one merge.
    let group = |id: &str, name: &str, members: &[&str]| DockAppGroup {
        id: id.to_owned(),
        name: name.to_owned(),
        executable_paths: members.iter().copied().map(ToString::to_string).collect(),
    };
    let baseline = DockSettings {
        app_groups: vec![
            group("g1", "Browsers", &["firefox.exe"]),
            group("g2", "Editors", &["code.exe"]),
        ],
        ..DockSettings::default()
    };

    let mut edited = baseline.clone();
    edited.app_groups[0].name = "Web".to_owned();

    let mut latest = baseline.clone();
    latest.app_groups[1].executable_paths = vec!["code.exe".to_owned(), "vim.exe".to_owned()];
    latest.app_groups.push(group("g3", "Games", &["steam.exe"]));

    let merged =
        opentaskbar_core::settings::merge_edited_settings(&baseline, &edited, latest).unwrap();
    assert_eq!(merged.app_groups.len(), 3);
    assert_eq!(merged.app_groups[0].name, "Web");
    assert_eq!(
        merged.app_groups[1].executable_paths,
        ["code.exe", "vim.exe"],
        "latest member edit must survive"
    );
    assert_eq!(merged.app_groups[2].id, "g3", "latest addition appended");
}

#[test]
fn corrupt_settings_load_reports_recovery_and_keeps_the_file_when_saving() {
    // R2: a corrupt file must not be replaced by the in-session defaults, or every
    // stored preference (and the unknown `extra` keys) is lost.
    let (dir, path) = temp_settings("corrupt-protect");
    fs::write(&path, "{ this is not json").unwrap();
    let loaded = opentaskbar_core::settings::load_with_recovery(&path);
    assert_eq!(
        loaded.unreadable,
        Some(opentaskbar_core::settings::UnreadableSettings::Corrupt)
    );
    assert_eq!(loaded.settings, DockSettings::default());
    // The rejected bytes stay in place.
    assert_eq!(fs::read_to_string(&path).unwrap(), "{ this is not json");

    let mut edited = loaded.settings.clone();
    edited.theme = AppTheme::Dark;
    let refused = opentaskbar_core::settings::save_preserving_unreadable(&path, &edited);
    assert!(refused.is_err(), "saving over a rejected file must fail");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "{ this is not json",
        "the rejected file must survive a refused save"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_settings_is_a_clean_first_run_not_a_recovery() {
    let (dir, path) = temp_settings("first-run");
    let loaded = opentaskbar_core::settings::load_with_recovery(&path);
    assert_eq!(loaded.unreadable, None);
    assert_eq!(loaded.settings, DockSettings::default());
    // A first run may write normally.
    let mut first = loaded.settings.clone();
    first.theme = AppTheme::Dark;
    opentaskbar_core::settings::save_preserving_unreadable(&path, &first).unwrap();
    assert_eq!(load_from(&path).theme, AppTheme::Dark);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn explicit_overwrite_backs_up_the_rejected_file() {
    let (dir, path) = temp_settings("explicit-overwrite");
    fs::write(&path, "{ this is not json").unwrap();
    let clean = DockSettings {
        theme: AppTheme::Dark,
        ..DockSettings::default()
    };
    opentaskbar_core::settings::overwrite_rejected_settings(&path, &clean).unwrap();
    assert_eq!(load_from(&path).theme, AppTheme::Dark);
    let backups: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("settings.json.replaced-")
        })
        .collect();
    assert_eq!(backups.len(), 1, "the rejected file must be backed up");
    assert_eq!(
        fs::read_to_string(backups[0].path()).unwrap(),
        "{ this is not json"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn app_groups_are_canonicalized_on_load_without_rejecting_the_file() {
    let (dir, path) = temp_settings("app-groups-normalize");
    fs::write(
        &path,
        r#"{
          "AppGroups": [
            {
              "Id": "",
              "Name": "Tools",
              "ExecutablePaths": ["", "  ", "C:\\Apps\\a.exe", "c:\\apps\\A.EXE", "C:\\Apps\\b.exe"]
            },
            {
              "Id": "keep-me",
              "Name": "Dev",
              "ExecutablePaths": ["C:\\Apps\\c.exe"]
            },
            {
              "Id": "empty-group",
              "Name": "Empty",
              "ExecutablePaths": [" ", ""]
            },
            {
              "Id": "",
              "Name": "Solo",
              "ExecutablePaths": ["C:\\Apps\\solo.exe"]
            }
          ]
        }"#,
    )
    .unwrap();

    let loaded = load_from(&path);
    // The memberless group is dropped; the single-member groups stay.
    let names: Vec<&str> = loaded.app_groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["Tools", "Dev", "Solo"]);
    // Blank members dropped, case-insensitive duplicates collapsed to the first spelling.
    assert_eq!(
        loaded.app_groups[0].executable_paths,
        [r"C:\Apps\a.exe", r"C:\Apps\b.exe"]
    );
    // An existing id is a layout token and must never be rewritten.
    assert_eq!(loaded.app_groups[1].id, "keep-me");
    // Missing ids are filled with unique non-empty values.
    let tools_id = loaded.app_groups[0].id.clone();
    let solo_id = loaded.app_groups[2].id.clone();
    assert_ne!(tools_id.trim(), "");
    assert_ne!(solo_id.trim(), "");
    assert!(!tools_id.eq_ignore_ascii_case(&solo_id));
    assert!(!tools_id.eq_ignore_ascii_case("keep-me"));
    assert!(!solo_id.eq_ignore_ascii_case("keep-me"));
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    // A repairable file must not be backed up as invalid.
    assert!(
        !fs::read_dir(&dir).unwrap().flatten().any(|e| e
            .file_name()
            .to_string_lossy()
            .starts_with("settings.json.invalid-")),
        "a repairable AppGroups file must not be backed up as invalid"
    );

    // Once assigned, a generated id is persisted and survives the next load unchanged.
    save_to(&path, &loaded).unwrap();
    let reloaded = load_from(&path);
    assert_eq!(reloaded.app_groups, loaded.app_groups);
    assert!(reloaded.validate().is_empty(), "{:?}", reloaded.validate());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn normalize_app_groups_is_idempotent_and_preserves_existing_ids() {
    let mut settings = DockSettings {
        app_groups: vec![
            DockAppGroup {
                id: "Tools".to_owned(),
                name: "Tools".to_owned(),
                executable_paths: vec![
                    " C:\\Apps\\a.exe ".to_owned(),
                    "c:\\apps\\A.exe".to_owned(),
                    String::new(),
                ],
            },
            DockAppGroup {
                id: String::new(),
                name: "Bare".to_owned(),
                executable_paths: vec!["C:\\Apps\\b.exe".to_owned()],
            },
        ],
        ..DockSettings::default()
    };
    settings.normalize_app_groups();
    let once = settings.app_groups.clone();
    settings.normalize_app_groups();
    assert_eq!(
        settings.app_groups, once,
        "normalizing twice must be a no-op"
    );
    assert_eq!(once[0].id, "Tools");
    assert_eq!(once[0].executable_paths, [r"C:\Apps\a.exe"]);
    assert_ne!(once[1].id.trim(), "");
    assert!(!once[1].id.eq_ignore_ascii_case(&once[0].id));
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn normalize_app_groups_first_group_wins_cross_group_duplicates() {
    // Regression: an app that already belonged to one group could also be
    // appended to a second one. The in-memory copy then failed validation
    // on every save (`AppGroupsInvalid`), so group creation silently did
    // nothing. Normalizing must strip the later claim (first group wins)
    // and drop a group left with no members.
    let mut settings = DockSettings {
        app_groups: vec![
            DockAppGroup {
                id: "first".to_owned(),
                name: "First".to_owned(),
                executable_paths: vec![r"C:\Apps\a.exe".to_owned(), r"C:\Apps\b.exe".to_owned()],
            },
            DockAppGroup {
                id: "second".to_owned(),
                name: "Second".to_owned(),
                executable_paths: vec![r"c:\apps\A.exe".to_owned(), r"C:\Apps\c.exe".to_owned()],
            },
            DockAppGroup {
                id: "third".to_owned(),
                name: "Third".to_owned(),
                executable_paths: vec![r"C:\Apps\B.exe".to_owned()],
            },
        ],
        ..DockSettings::default()
    };
    settings.normalize_app_groups();
    assert_eq!(settings.app_groups.len(), 2, "memberless group must drop");
    assert_eq!(
        settings.app_groups[0].executable_paths,
        [r"C:\Apps\a.exe", r"C:\Apps\b.exe"]
    );
    assert_eq!(settings.app_groups[1].id, "second");
    assert_eq!(settings.app_groups[1].executable_paths, [r"C:\Apps\c.exe"]);
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn validate_flags_blank_group_members_and_memberless_groups() {
    let mut settings = DockSettings::default();
    settings.app_groups.push(DockAppGroup {
        id: "tools".to_owned(),
        name: "Tools".to_owned(),
        executable_paths: vec![" ".to_owned()],
    });
    assert_eq!(settings.validate(), ["AppGroupsInvalid"]);
    settings.app_groups[0].executable_paths.clear();
    assert_eq!(settings.validate(), ["AppGroupsInvalid"]);
    // A single real member is a valid group.
    settings.app_groups[0].executable_paths = vec!["C:\\Apps\\a.exe".to_owned()];
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn invalid_settings_recovery_is_distinct_from_corrupt_json() {
    let (dir, path) = temp_settings("invalid-kind");
    // Parses as JSON, but fails the validate() contract (duplicate pin entries).
    fs::write(&path, r#"{"PinOrder": ["a.exe", "A.EXE"]}"#).unwrap();
    let loaded = opentaskbar_core::settings::load_with_recovery(&path);
    assert_eq!(
        loaded.unreadable,
        Some(opentaskbar_core::settings::UnreadableSettings::Invalid)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unknown_enum_values_from_newer_builds_load_as_defaults() {
    // Forward compatibility: a value this build does not know must degrade
    // to the enum's default behaviour, not reject the whole file.
    let (dir, path) = temp_settings("unknown-enum");
    let mut value = serde_json::to_value(DockSettings::default()).unwrap();
    value["DockWidthMode"] = serde_json::json!("Diagonal");
    value["Position"] = serde_json::json!("SomewhereNew");
    value["Theme"] = serde_json::json!("Ultraviolet");
    fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    let loaded = load_from(&path);
    assert_eq!(loaded.dock_width_mode, DockWidthMode::Unknown);
    assert_eq!(loaded.position, DockPosition::Unknown);
    assert_eq!(loaded.theme, AppTheme::Unknown);
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    // Unknown behaves as the default downstream (Auto width).
    assert_eq!(
        effective_width(&loaded, 1920.0),
        effective_width(&DockSettings::default(), 1920.0)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unknown_hotkey_and_animation_effect_values_load_as_defaults() {
    // F-3: hotkey choices and animation effects written by a newer build must
    // degrade to their defaults instead of rejecting the whole settings file.
    let (dir, path) = temp_settings("unknown-hotkey-effect-enum");
    let mut value = serde_json::to_value(DockSettings::default()).unwrap();
    value["LauncherHotkey"] = serde_json::json!("WinAltSpace");
    value["DockHotkey"] = serde_json::json!("HyperSpace");
    value["Profiles"] = serde_json::json!([{
        "Name": "P",
        "LauncherHotkey": "NewCombo",
        "DockHotkey": "OtherNewCombo"
    }]);
    value["IconAnimations"]["Launch"]["Effect"] = serde_json::json!("Wiggle");
    value["IconAnimations"]["Appear"]["Effect"] = serde_json::json!("Teleport");
    value["IconAnimations"]["Vanish"]["Effect"] = serde_json::json!("Dissolve");
    fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.launcher_hotkey, HotkeyChoice::Unknown);
    assert_eq!(loaded.dock_hotkey, HotkeyChoice::Unknown);
    assert_eq!(
        loaded.profiles[0].launcher_hotkey,
        Some(HotkeyChoice::Unknown)
    );
    assert_eq!(loaded.profiles[0].dock_hotkey, Some(HotkeyChoice::Unknown));
    assert_eq!(loaded.icon_animations.launch.effect, IconEffect::Unknown);
    assert_eq!(loaded.icon_animations.appear.effect, AppearEffect::Unknown);
    assert_eq!(loaded.icon_animations.vanish.effect, VanishEffect::Unknown);
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    // Unknown behaves as the default downstream (no hotkey binding, like Disabled).
    assert!(opentaskbar_core::hotkey::HotkeyBinding::from_choice(HotkeyChoice::Unknown).is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn retired_widget_settings_keys_load_cleanly_and_are_stripped() {
    let (dir, path) = temp_settings("retired-widget-keys");
    // settings.json written before the uptime/fin_* widgets and their typed
    // fields were retired: every spelling must load without error and none of
    // the dead keys may survive into `extra` or the next save.
    fs::write(
        &path,
        r#"{
            "Position": "Right",
            "UptimeUrls": ["https://example.com", "http://example.org"],
            "uptime_urls": ["https://legacy.example.com"],
            "FinanceMonthlyGoalUsd": 25000.0,
            "finance_monthly_goal_usd": 1000.0,
            "ShopifyStoreDomain": "my-store.myshopify.com",
            "shopify_store_domain": "other.myshopify.com"
        }"#,
    )
    .unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.position, DockPosition::Right);
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    for key in [
        "UptimeUrls",
        "uptime_urls",
        "FinanceMonthlyGoalUsd",
        "finance_monthly_goal_usd",
        "ShopifyStoreDomain",
        "shopify_store_domain",
    ] {
        assert!(
            !loaded.extra.contains_key(key),
            "retired key {key} survived load"
        );
    }

    save_to(&path, &loaded).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    for key in [
        "UptimeUrls",
        "uptime_urls",
        "FinanceMonthlyGoalUsd",
        "finance_monthly_goal_usd",
        "ShopifyStoreDomain",
        "shopify_store_domain",
    ] {
        assert!(
            !raw.contains(&format!("\"{key}\"")),
            "retired key {key} written back: {raw}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dock_glass_material_defaults_for_old_files_and_survives_a_round_trip() {
    use opentaskbar_core::settings::DockGlassMaterial;

    let (dir, path) = temp_settings("dock-glass-material");
    let mut value = serde_json::to_value(DockSettings::default()).unwrap();
    assert_eq!(value["DockGlassMaterial"], "Original");
    value.as_object_mut().unwrap().remove("DockGlassMaterial");
    fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    assert_eq!(
        load_from(&path).dock_glass_material,
        DockGlassMaterial::Original
    );
    for (name, material) in [
        ("Original", DockGlassMaterial::Original),
        ("ThinClear", DockGlassMaterial::ThinClear),
        ("LensEdge", DockGlassMaterial::LensEdge),
        ("LightFrost", DockGlassMaterial::LightFrost),
        ("FromTheFuture", DockGlassMaterial::Unknown),
    ] {
        value["DockGlassMaterial"] = serde_json::json!(name);
        fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.dock_glass_material, material);
        assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
        assert_eq!(
            serde_json::from_value::<DockSettings>(serde_json::to_value(&loaded).unwrap())
                .unwrap()
                .dock_glass_material,
            material
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn clear_glass_is_used_only_after_choosing_it_for_a_glass_dock() {
    use opentaskbar_core::settings::{DockGlassMaterial, SurfaceBackground};

    let uses = |dock_glass_material, dock_background| {
        DockSettings {
            dock_glass_material,
            dock_background,
            ..DockSettings::default()
        }
        .uses_clear_glass()
    };
    assert!(!DockSettings::default().uses_clear_glass());
    for material in [DockGlassMaterial::Original, DockGlassMaterial::Unknown] {
        assert!(!uses(material, SurfaceBackground::Glass));
    }
    for material in [
        DockGlassMaterial::ThinClear,
        DockGlassMaterial::LensEdge,
        DockGlassMaterial::LightFrost,
    ] {
        assert!(uses(material, SurfaceBackground::Glass));
        // The choice is hidden for other backgrounds, so it must not act there.
        assert!(!uses(material, SurfaceBackground::Solid));
        assert!(!uses(material, SurfaceBackground::TrueBlack));
    }
}

#[test]
fn three_way_merge_uses_case_insensitive_identities_for_pins_and_profiles() {
    use opentaskbar_core::settings::DockProfile;

    let baseline = DockSettings {
        pin_order: Some(vec!["a.exe".to_owned(), "b.exe".to_owned()]),
        profiles: vec![DockProfile {
            name: "Alpha".to_owned(),
            ..DockProfile::default()
        }],
        ..DockSettings::default()
    };

    let mut edited = baseline.clone();
    edited.pin_order = Some(vec!["b.exe".to_owned()]);
    edited.profiles[0].name = "alpha".to_owned();

    let mut latest = baseline.clone();
    latest.pin_order = Some(vec!["A.EXE".to_owned(), "b.exe".to_owned()]);
    latest.profiles[0].theme = Some(AppTheme::Dark);

    let merged =
        opentaskbar_core::settings::merge_edited_settings(&baseline, &edited, latest).unwrap();
    assert_eq!(merged.pin_order, Some(vec!["b.exe".to_owned()]));
    assert_eq!(merged.profiles.len(), 1);
    assert_eq!(merged.profiles[0].name, "alpha");
    assert_eq!(merged.profiles[0].theme, Some(AppTheme::Dark));
}
