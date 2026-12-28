use super::*;

#[test]
fn three_dimensional_alt_tab_is_opt_in_and_round_trips() {
    assert!(!DockSettings::default().enable_3d_alt_tab);
    assert_eq!(
        DockSettings::default().alt_tab_style,
        AltTabStyle::CoverFlow
    );
    let mut settings: DockSettings = serde_json::from_str("{}").unwrap();
    assert!(!settings.enable_3d_alt_tab);
    assert_eq!(settings.alt_tab_style, AltTabStyle::CoverFlow);
    settings.enable_3d_alt_tab = true;
    let encoded = serde_json::to_string(&settings).unwrap();
    let restored: DockSettings = serde_json::from_str(&encoded).unwrap();
    assert!(restored.enable_3d_alt_tab);
    assert_eq!(restored.alt_tab_style, AltTabStyle::CoverFlow);
}

#[test]
fn show_desktop_mode_defaults_to_native_and_round_trips() {
    assert_eq!(
        DockSettings::default().show_desktop_mode,
        ShowDesktopMode::WindowsDefault
    );
    for mode in ShowDesktopMode::ALL {
        let settings = DockSettings {
            show_desktop_mode: mode,
            ..DockSettings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: DockSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.show_desktop_mode, mode);
        assert_eq!(
            mode.intercepts_win_d(),
            !matches!(mode, ShowDesktopMode::WindowsDefault)
        );
    }
    // A missing or unrecognised value keeps the native Windows behavior.
    let missing: DockSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(missing.show_desktop_mode, ShowDesktopMode::WindowsDefault);
    let unknown: DockSettings =
        serde_json::from_str(r#"{"ShowDesktopMode":"FromAnotherBuild"}"#).unwrap();
    assert!(!unknown.show_desktop_mode.intercepts_win_d());
}

#[test]
fn alt_tab_style_round_trips_every_variant_and_capture_flags() {
    assert_eq!(AltTabStyle::ALL.len(), 5);
    for style in AltTabStyle::ALL {
        let settings = DockSettings {
            alt_tab_style: style,
            ..DockSettings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: DockSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.alt_tab_style, style);
        assert_eq!(
            style.uses_live_capture(),
            !matches!(style, AltTabStyle::IconStrip | AltTabStyle::RadialWheel)
        );
    }
}

#[test]
fn retired_and_unknown_alt_tab_styles_load_as_cover_flow() {
    for name in [
        "FlipStack",
        "Cascade",
        "Carousel",
        "Helix",
        "Fan",
        "Panorama",
        "Tunnel",
        "Rolodex",
        "Cube",
        "Sphere",
        "Shuffle",
        "Domino",
        "CompactGrid",
        "TitledGrid",
        "VerticalList",
        "IconGrid",
        "Unknown",
        "UnrecognizedFutureStyle",
    ] {
        let settings: DockSettings =
            serde_json::from_str(&format!(r#"{{"AltTabStyle":"{name}"}}"#)).unwrap();
        assert_eq!(settings.alt_tab_style, AltTabStyle::CoverFlow, "{name}");
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ot-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn round_trip_preserves_unknown_fields() {
    let dir = temp_dir("cfg-unknown");
    let path = dir.join("settings.json");
    let raw = r#"{
            "Position": "Left",
            "Size": "Large",
            "Theme": "Dark",
            "AutoHide": "Smart",
            "DockOpacity": 0.75,
            "CustomReferenceField": "keep-me"
        }"#;
    fs::write(&path, raw).unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.position, DockPosition::Left);
    assert_eq!(loaded.size, DockSize::Large);
    assert_eq!(loaded.theme, AppTheme::Dark);
    assert_eq!(loaded.auto_hide, AutoHideMode::Smart);
    assert_eq!(
        loaded
            .extra
            .get("CustomReferenceField")
            .and_then(Value::as_str),
        Some("keep-me")
    );

    save_to(&path, &loaded).unwrap();
    let reloaded = load_from(&path);
    assert_eq!(
        reloaded
            .extra
            .get("CustomReferenceField")
            .and_then(Value::as_str),
        Some("keep-me")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_json_returns_defaults_and_creates_backup() {
    let dir = temp_dir("cfg-corrupt");
    let path = dir.join("settings.json");
    fs::write(&path, "{not valid json").unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.position, DockPosition::Center);
    // WIP behavior: keep the original file and write a timestamped backup alongside it.
    assert!(path.exists());
    let has_backup = fs::read_dir(&dir).unwrap().flatten().any(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("settings.json.invalid-")
    });
    assert!(has_backup);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn widgets_are_opt_in_by_default_and_respect_focus_mode() {
    let mut s = DockSettings::default();
    assert_eq!(s.enabled_widgets, [] as [std::string::String; 0]);
    assert!(!s.is_widget_enabled("clock"));
    assert!(!s.is_widget_enabled("stats"));
    assert!(!s.is_widget_enabled("audio"));

    s.set_widget_enabled("clock", true);
    s.set_widget_enabled("audio", true);
    s.set_widget_enabled("focus", true);
    assert!(s.is_widget_enabled("clock"));
    assert!(s.is_widget_enabled("audio"));
    assert!(s.is_widget_enabled("focus"));

    s.focus_mode = true;
    assert!(s.is_widget_enabled("clock"));
    assert!(s.is_widget_enabled("focus"));
    assert!(!s.is_widget_enabled("audio"));

    s.focus_mode = false;
    s.set_widget_enabled("clock", false);
    assert!(!s.is_widget_enabled("clock"));
    assert!(!s.show_clock_widget);
}

#[test]
fn defaults_match_reference() {
    let s = DockSettings::default();
    assert_eq!(s.dock_opacity, 0.9);
    assert_eq!(s.dock_bottom_gap_pixels, 6);
    assert_eq!(s.weather_city, "");
    assert_eq!(s.menu_opacity, 0.9);
    assert_eq!(s.focus_minutes, 25);
    assert_eq!(s.dock_width_pixels, 900);
    assert_eq!(s.dock_height_percent, 7);
    assert!(s.magnification_expands_dock);
    assert!(!s.oled_reduce_glow_enabled);
    assert!(!s.burn_in_shift_enabled);
    assert_eq!(s.burn_in_shift_minutes, 30);
    assert!(!s.oled_auto_trigger_enabled);
    assert_eq!(s.oled_low_battery_threshold, 0);
    assert!(!s.oled_auto_on_night_light);
    assert!(!s.ambient_mode_enabled);
    assert_eq!(s.animation_fps_cap, 0);
    assert!(s.command_palette_compat_enabled);
    assert!(s.validate().is_empty(), "{:?}", s.validate());
}

#[test]
fn command_palette_compat_defaults_true_and_round_trips() {
    let legacy: DockSettings = serde_json::from_str("{}").unwrap();
    assert!(legacy.command_palette_compat_enabled);

    let disabled: DockSettings =
        serde_json::from_str(r#"{"CommandPaletteCompatEnabled": false}"#).unwrap();
    assert!(!disabled.command_palette_compat_enabled);

    let serialized = serde_json::to_value(&disabled).unwrap();
    assert_eq!(
        serialized["CommandPaletteCompatEnabled"],
        serde_json::Value::Bool(false)
    );
}

#[test]
fn oled_settings_round_trip_with_reference_names() {
    let raw = json!({
        "DockBackground": "TrueBlack",
        "OledReduceGlowEnabled": true,
        "BurnInShiftEnabled": true,
        "BurnInShiftMinutes": 120,
        "OledAutoTriggerEnabled": true,
        "OledLowBatteryThreshold": 50,
        "OledAutoOnNightLight": true,
        "AmbientModeEnabled": true,
        "AnimationFpsCap": 120,
        "UnknownFutureKey": 7
    });
    let settings: DockSettings = serde_json::from_value(raw).unwrap();
    assert_eq!(settings.dock_background, SurfaceBackground::TrueBlack);
    assert!(settings.oled_reduce_glow_enabled);
    assert!(settings.burn_in_shift_enabled);
    assert_eq!(settings.burn_in_shift_minutes, 120);
    assert!(settings.oled_auto_trigger_enabled);
    assert_eq!(settings.oled_low_battery_threshold, 50);
    assert!(settings.oled_auto_on_night_light);
    assert!(settings.ambient_mode_enabled);
    assert_eq!(settings.animation_fps_cap, 120);
    let back = serde_json::to_value(&settings).unwrap();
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
        "UnknownFutureKey",
    ] {
        assert!(back.get(key).is_some(), "missing serialized key {key}");
    }
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn reference_aliases_are_read() {
    let dir = temp_dir("cfg-aliases");
    let path = dir.join("settings.json");
    fs::write(
        &path,
        r#"{
                "Widgets": ["Clock", "Media"],
                "ShowClock": true,
                "ShowSystemStats": true,
                "Layout": "FullWidth",
                "FocusModeEnabled": true,
                "PinnedTrayIcons": ["path:app.exe"]
            }"#,
    )
    .unwrap();
    let s = load_from(&path);
    assert_eq!(s.enabled_widgets, ["Clock", "Media"]);
    assert!(s.show_clock_widget);
    assert!(s.show_system_stats_widget);
    assert_eq!(s.dock_width_mode, DockWidthMode::Fill);
    assert!(s.focus_mode);
    assert_eq!(s.user_pinned_background_apps, ["path:app.exe"]);

    fs::write(&path, r#"{"Layout": "Floating", "Widgets": null}"#).unwrap();
    let s = load_from(&path);
    assert_eq!(s.dock_width_mode, DockWidthMode::Auto);
    assert!(
        s.extra.is_empty(),
        "retired full-width keys must not leak into extra"
    );
    assert_eq!(s.enabled_widgets, [] as [std::string::String; 0]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reference_profile_fields_survive_round_trip() {
    let dir = temp_dir("cfg-profile");
    let path = dir.join("settings.json");
    fs::write(
        &path,
        r#"{
                "Profiles": [{
                    "Name": "Focus",
                    "HiddenApps": ["app.exe"],
                    "Widgets": ["Clock"],
                    "InstalledWidgets": ["Clock", "Media"],
                    "WidgetOrder": ["Clock", "Media"],
                    "DockItemOrder": ["start", "widget:Clock"],
                    "DockWidthMode": "Pixels",
                    "DockWidthPixels": 640,
                    "DockWidthPercent": 42,
                    "Theme": "Dark",
                    "ThemePack": "nord",
                    "ThemeApplicationIcons": false,
                    "LauncherHotkey": "AltSpace",
                    "DockHotkey": "CtrlAltD",
                    "CustomLauncherHotkey": "Ctrl+Alt+L",
                    "CustomDockHotkey": "Ctrl+Alt+K",
                    "FutureReferenceProfileKey": {"keep": true}
                }]
            }"#,
    )
    .unwrap();
    let loaded = load_from(&path);
    let profile = &loaded.profiles[0];
    assert_eq!(profile.name, "Focus");
    assert_eq!(profile.hidden_apps, ["app.exe"]);
    assert_eq!(profile.enabled_widgets, ["Clock"]);
    assert_eq!(profile.installed_widgets, ["Clock", "Media"]);
    assert_eq!(profile.widget_order, ["Clock", "Media"]);
    assert_eq!(profile.dock_item_order, ["start", "widget:Clock"]);
    assert_eq!(profile.dock_width_mode, Some(DockWidthMode::Pixels));
    assert_eq!(profile.dock_width_pixels, Some(640));
    assert_eq!(profile.theme, Some(AppTheme::Dark));
    assert_eq!(profile.theme_pack.as_deref(), Some("nord"));
    // Retired with the application icon packs: dropped instead of round-tripping via `extra`.
    assert!(!profile.extra.contains_key("ThemeApplicationIcons"));
    assert_eq!(profile.launcher_hotkey, Some(HotkeyChoice::AltSpace));
    assert_eq!(
        profile.custom_launcher_hotkey.as_deref(),
        Some("Ctrl+Alt+L")
    );
    assert_eq!(
        profile
            .extra
            .get("FutureReferenceProfileKey")
            .and_then(Value::as_object)
            .and_then(|o| o.get("keep")),
        Some(&Value::Bool(true))
    );

    save_to(&path, &loaded).unwrap();
    let again = load_from(&path);
    assert_eq!(again.profiles[0], *profile);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn validate_reports_reference_rules() {
    let mut s = DockSettings {
        dock_width_pixels: 10,
        dock_width_percent: 200,
        dock_height_pixels: 10,
        dock_height_percent: 99,
        dock_top_gap_pixels: 400,
        dock_top_gap_percent: 200,
        dock_bottom_gap_pixels: 400,
        dock_bottom_gap_percent: 200,
        focus_minutes: 0,
        focus_break_minutes: 99,
        focus_sessions: 99,
        wireless_battery_poll_seconds: 5,
        wireless_battery_low_threshold: 15,
        burn_in_shift_minutes: 4,
        oled_low_battery_threshold: 15,
        animation_fps_cap: 45,
        dock_scale: 2.0,
        widget_order: vec!["Clock".to_owned(), "Clock".to_owned()],
        weather_city: "x".repeat(81),
        ..DockSettings::default()
    };
    s.extra.insert("StatsMeters".to_owned(), Value::from(0xFF));
    let errors = s.validate();
    for rule in [
        "DockWidthPixelsOutOfRange",
        "DockWidthPercentOutOfRange",
        "DockHeightPixelsOutOfRange",
        "DockHeightPercentOutOfRange",
        "DockTopGapPixelsOutOfRange",
        "DockTopGapPercentOutOfRange",
        "DockBottomGapPixelsOutOfRange",
        "DockBottomGapPercentOutOfRange",
        "FocusMinutesOutOfRange",
        "FocusBreakMinutesOutOfRange",
        "FocusSessionsOutOfRange",
        "WirelessPollOutOfRange",
        "WirelessThresholdInvalid",
        "BurnInShiftMinutesOutOfRange",
        "OledLowBatteryThresholdInvalid",
        "AnimationFpsCapInvalid",
        "DockScaleOutOfRange",
        "StatsMetersInvalid",
        "WidgetOrderInvalid",
        "WeatherCityTooLong",
    ] {
        assert!(errors.contains(&rule), "missing {rule}: {errors:?}");
    }
    assert!(errors.len() >= 10);
}

#[test]
fn validate_rejects_hotkey_conflict_and_widget_subset() {
    let mut s = DockSettings {
        custom_launcher_hotkey: Some("Ctrl+Alt+D".to_owned()),
        ..DockSettings::default()
    };
    assert!(s.validate().contains(&"HotkeysConflict"));
    s.custom_launcher_hotkey = Some("Ctrl+Alt+L".to_owned());
    s.custom_dock_hotkey = Some("not a hotkey".to_owned());
    assert!(s.validate().contains(&"CustomDockHotkeyInvalid"));
    s.custom_dock_hotkey = None;

    s.enabled_widgets = vec!["Clock".to_owned(), "RetiredWidget".to_owned()];
    let errors = s.validate();
    assert!(errors.contains(&"UnsupportedWidgetId"));
    assert!(errors.contains(&"EnabledWidgetNotInstalled"));
}

#[test]
fn legacy_json_migrations_are_applied() {
    let raw = r#"{
            "DockBottomGap": 12,
            "SurfaceOpacity": 0.7,
            "DockIconPaddingX": 99,
            "Widgets": ["Memory", "Search", "AiUsage"],
            "InstalledWidgets": ["AiUsage"],
            "WidgetDensityOverrides": {"AiUsage": "Compact", "Memory": "Auto"},
            "AiUsageProviders": 1,
            "StatsMeters": "Cpu, Battery, Memory",
            "PinnedTrayIcons": [" path:a.exe ", "path:a.exe", "   "]
        }"#;
    let normalized = normalize_legacy_json(raw);
    let s: DockSettings = serde_json::from_str(&normalized).unwrap();
    assert_eq!(s.dock_bottom_gap_pixels, 12);
    assert_eq!(s.dock_opacity, 0.7);
    assert_eq!(s.menu_opacity, 0.7);
    assert_eq!(s.dock_icon_padding, MAX_ICON_PADDING);
    assert!(
        !s.enabled_widgets
            .iter()
            .any(|id| id == "Memory" || id == "Search")
    );
    assert!(s.enabled_widgets.iter().any(|id| id == "AiUsageClaude"));
    assert!(s.installed_widgets.iter().any(|id| id == "AiUsageCursor"));
    assert!(!s.extra.contains_key("AiUsageProviders"));
    assert_eq!(
        s.widget_density_overrides.get("AiUsageClaude"),
        Some(&WidgetDensityMode::Compact)
    );
    assert!(!s.widget_density_overrides.contains_key("Memory"));
    // The WIP port has a typed `stats_meters` field, so the reference string is decoded there
    // instead of being left in `extra` (the raw normalization above still drops the
    // retired flags).
    assert_eq!(s.stats_meters, 1 | 2);
    assert_eq!(s.user_pinned_background_apps, ["path:a.exe"]);
}

#[test]
fn legacy_struct_migration_is_idempotent() {
    let mut s = DockSettings {
        enabled_widgets: vec!["AiUsage".to_owned(), "Tray".to_owned()],
        installed_widgets: vec!["AiUsage".to_owned()],
        ..DockSettings::default()
    };
    // An already-deserialized legacy value reaches the struct migration via `extra`.
    s.extra
        .insert("AiUsageProviders".to_owned(), json!(ai_providers::CODEX));
    s.migrate_legacy();
    assert!(!s.extra.contains_key("AiUsageProviders"));
    assert!(s.enabled_widgets.iter().any(|id| id == "AiUsageCodex"));
    assert!(!s.enabled_widgets.iter().any(|id| id == "Tray"));
    let once = s.clone();
    s.migrate_legacy();
    assert_eq!(s, once);
}

#[test]
fn out_of_range_surface_opacities_are_clamped_on_load_not_rejected() {
    let dir = temp_dir("cfg-opacity-clamp");
    let path = dir.join("settings.json");
    fs::write(
        &path,
        r#"{"Language":"de-DE","DockOpacity":0.5,"MenuOpacity":2.0,"WidgetOpacity":-0.5,"SettingsOpacity":1.5}"#,
    )
    .unwrap();

    let loaded = try_load_from(&path).unwrap();
    assert_eq!(loaded.menu_opacity, 1.0);
    assert_eq!(loaded.widget_opacity, 0.0);
    assert_eq!(loaded.settings_opacity, 1.0);
    // The rest of the file survives: one out-of-range value must not brick it.
    assert_eq!(loaded.language, "de-DE");
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_opacity_spellings_migrate_to_typed_fields() {
    let raw = r#"{"menu_opacity":0.55,"WIDGETOPACITY":0.65,"SettingsOpacity":0.8}"#;
    let normalized = normalize_legacy_json(raw);
    let s: DockSettings = serde_json::from_str(&normalized).unwrap();
    assert_eq!(s.menu_opacity, 0.55);
    assert_eq!(s.widget_opacity, 0.65);
    assert_eq!(s.settings_opacity, 0.8);
    assert!(!s.extra.contains_key("menu_opacity"));
    assert!(!s.extra.contains_key("WIDGETOPACITY"));

    // The canonical typed key wins over a variant spelling.
    let raw = r#"{"MenuOpacity":0.8,"menu_opacity":0.55}"#;
    let normalized = normalize_legacy_json(raw);
    let s: DockSettings = serde_json::from_str(&normalized).unwrap();
    assert_eq!(s.menu_opacity, 0.8);
    assert!(!s.extra.contains_key("menu_opacity"));

    // An already-deserialized `extra` copy only feeds a non-finite typed field,
    // and is dropped so the typed field stays the sole authority.
    let mut s = DockSettings {
        menu_opacity: f64::NAN,
        ..DockSettings::default()
    };
    s.extra.insert("MenuOpacity".to_owned(), json!(0.4));
    s.migrate_legacy();
    assert_eq!(s.menu_opacity, 0.4);
    assert!(!s.extra.contains_key("MenuOpacity"));

    // A finite typed value is never overridden by an `extra` copy.
    let mut s = DockSettings::default();
    s.extra.insert("MenuOpacity".to_owned(), json!(0.4));
    s.migrate_legacy();
    assert_eq!(s.menu_opacity, 0.9);
    assert!(!s.extra.contains_key("MenuOpacity"));
}

// ---- WIP behaviors preserved from the pre-integration port ----

#[test]
fn explicit_disabled_hotkey_does_not_fall_back_to_legacy_binding() {
    let settings = DockSettings {
        launcher_hotkey: HotkeyChoice::AltSpace,
        custom_launcher_hotkey: Some("Disabled".into()),
        dock_hotkey: HotkeyChoice::CtrlSpace,
        custom_dock_hotkey: Some("Backspace".into()),
        ..Default::default()
    };
    assert!(settings.launcher_binding().is_none());
    assert!(settings.dock_binding().is_none());
}

#[test]
fn disabled_hotkey_values_survive_load_validate_and_save_round_trip() {
    let dir = temp_dir("cfg-disabled-hotkeys");
    let path = dir.join("settings.json");
    for value in ["Esc", "Escape", "Backspace", "", "Disabled"] {
        fs::write(
                &path,
                format!(
                    r#"{{"LauncherHotkey":"AltSpace","CustomLauncherHotkey":"{value}","DockHotkey":"CtrlSpace","CustomDockHotkey":"{value}"}}"#
                ),
            )
            .unwrap();
        let loaded = load_from(&path);
        assert_eq!(
            loaded.custom_launcher_hotkey.as_deref(),
            Some(value),
            "{value} must not reset the file"
        );
        assert!(
            loaded.validate().is_empty(),
            "{value}: {:?}",
            loaded.validate()
        );
        assert!(loaded.launcher_binding().is_none(), "{value}");
        assert!(loaded.dock_binding().is_none(), "{value}");
        save_to(&path, &loaded).unwrap();
        let reloaded = load_from(&path);
        assert_eq!(reloaded.custom_launcher_hotkey.as_deref(), Some(value));
        assert!(reloaded.validate().is_empty(), "{value}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_numeric_and_retired_stats_flags_are_sanitized() {
    assert_eq!(
        deserialize_stats_meters(&serde_json::json!(51)).unwrap(),
        51
    );
    assert_eq!(
        deserialize_stats_meters(&serde_json::json!("Cpu, CpuTemperature, Battery")).unwrap(),
        1 | 4
    );
}

#[test]
fn oversized_flag_numbers_do_not_truncate_into_valid_bits() {
    // The retired key is dropped during normalization; an overflowing value must not
    // truncate into a valid provider bit for the AiUsage migration either.
    let raw = normalize_legacy_json(
        r#"{"Widgets":["AiUsage"],"InstalledWidgets":["AiUsage"],"AiUsageProviders":4294967297}"#,
    );
    let settings: DockSettings = serde_json::from_str(&raw).unwrap();
    assert!(!settings.extra.contains_key("AiUsageProviders"));
    assert!(
        !settings
            .enabled_widgets
            .iter()
            .any(|id| id == "AiUsageClaude"),
        "a u64 overflow must not truncate to the Claude bit: {:?}",
        settings.enabled_widgets
    );
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn language_round_trips_with_the_reference_json_key() {
    let dir = temp_dir("cfg-language");
    let path = dir.join("settings.json");

    fs::write(&path, r#"{"Language":"tr-TR"}"#).unwrap();
    assert_eq!(load_from(&path).language, "tr-TR");

    fs::write(&path, r#"{"Language":"Turkish"}"#).unwrap();
    assert_eq!(load_from(&path).language, "tr-TR");
    fs::write(&path, r#"{"Language":2}"#).unwrap();
    assert_eq!(load_from(&path).language, "ja-JP");
    fs::write(&path, r#"{"Language":"xx-YY"}"#).unwrap();
    assert!(crate::i18n::is_supported(&load_from(&path).language));

    let mut settings = load_from(&path);
    settings.language = "de-DE".to_owned();
    save_to(&path, &settings).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("\"Language\": \"de-DE\""), "{raw}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reference_settings_fields_round_trip() {
    let dir = temp_dir("cfg-deep");
    let path = dir.join("settings.json");
    fs::write(
        &path,
        r#"{
                "Language":"de-DE",
                "Clock24Hour":false,
                "ClockShowSeconds":true,
                "DateStyle":"NumericDate",
                "DateFormat":"YyyyMmDd",
                "ClockDateLayout":"Below",
                "StatsMeters":3,
                "MenuBackground":"Solid",
                "WidgetBackground":"None",
                "SurfaceOpacity":0.75,
                "LauncherHotkey":"CtrlSpace",
                "DockHotkey":"WinAltD",
                "CheckUpdates":false
            }"#,
    )
    .unwrap();
    let mut settings = load_from(&path);
    assert_eq!(settings.language, "de-DE");
    assert!(!settings.clock_24_hour);
    assert!(settings.clock_show_seconds);
    assert_eq!(settings.date_style, ClockDateStyle::NumericDate);
    assert_eq!(settings.date_format, ClockDateFormat::YyyyMmDd);
    assert_eq!(settings.clock_date_layout, ClockDateLayout::Below);
    assert_eq!(settings.stats_meters, 3);
    assert_eq!(settings.menu_background, SurfaceBackground::Solid);
    assert_eq!(settings.widget_background, SurfaceBackground::None);
    // The retired global SurfaceOpacity migrated onto all four surfaces.
    assert!((settings.dock_opacity - 0.75).abs() < f64::EPSILON);
    assert!((settings.menu_opacity - 0.75).abs() < f64::EPSILON);
    assert!((settings.widget_opacity - 0.75).abs() < f64::EPSILON);
    assert!((settings.settings_opacity - 0.75).abs() < f64::EPSILON);
    assert!(!settings.extra.contains_key("SurfaceOpacity"));
    assert_eq!(settings.launcher_hotkey, HotkeyChoice::CtrlSpace);
    assert!(!settings.check_updates);

    save_to(&path, &settings).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    for key in [
        "\"Language\"",
        "\"Clock24Hour\"",
        "\"ClockShowSeconds\"",
        "\"DateStyle\"",
        "\"DateFormat\"",
        "\"ClockDateLayout\"",
        "\"StatsMeters\"",
        "\"MenuBackground\"",
        "\"LauncherHotkey\"",
        "\"CheckUpdates\"",
    ] {
        assert!(raw.contains(key), "missing {key} in {raw}");
    }
    assert!(
        !raw.contains("\"SurfaceOpacity\""),
        "retired SurfaceOpacity must not be written back: {raw}"
    );
    for layout in [
        ClockDateLayout::Beside,
        ClockDateLayout::DateFirst,
        ClockDateLayout::Below,
    ] {
        settings.clock_date_layout = layout;
        save_to(&path, &settings).unwrap();
        assert_eq!(load_from(&path).clock_date_layout, layout);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reference_profile_and_string_flags_do_not_reset_settings() {
    let dir = temp_dir("cfg-reference-migrate");
    let path = dir.join("settings.json");
    let raw = r#"{
            "Position": "Left",
            "StatsMeters": "Cpu, Memory, Gpu, GpuTemperature",
            "Profiles": [{
                "Name": "Default",
                "HiddenApps": [],
                "Widgets": ["Clock", "SystemStats"],
                "InstalledWidgets": ["Clock", "SystemStats"],
                "Theme": "Dark",
                "AutoHide": "Smart"
            }],
            "ActiveProfile": "Default"
        }"#;
    fs::write(&path, raw).unwrap();

    let loaded = load_from(&path);
    assert_eq!(
        loaded.position,
        DockPosition::Left,
        "reference settings must still load"
    );
    assert_eq!(loaded.stats_meters, 1 | 2 | 16 | 32);
    assert_eq!(loaded.profiles.len(), 1);
    assert_eq!(loaded.profiles[0].name, "Default");
    assert_eq!(loaded.profiles[0].enabled_widgets, ["Clock", "SystemStats"]);
    assert_eq!(loaded.profiles[0].auto_hide, AutoHideMode::Smart);
    assert_eq!(loaded.profiles[0].position, DockPosition::Center);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dynamic_island_settings_round_trip_with_reference_keys() {
    let dir = temp_dir("cfg-island");
    let path = dir.join("settings.json");
    fs::write(
        &path,
        r##"{
                "DynamicIslandPlacements": { "clock": "*", "media": "\\\\.\\DISPLAY1" },
                "DynamicIslandVisibility": "DesktopOnly",
                "DynamicIslandHideInFullscreen": false,
                "DynamicIslandEnabled": false,
                "DynamicIslandAutoHide": true,
                "DynamicIslandBackground": "Solid",
                "DynamicIslandBackgroundColor": "#102030",
                "DynamicIslandOpacity": 0.65,
                "DynamicIslandUseTheme": false,
                "DynamicIslandWidgetOrders": { "\\\\.\\DISPLAY1": ["media", "clock"] }
            }"##,
    )
    .unwrap();

    let loaded = load_from(&path);
    assert_eq!(
        loaded.dynamic_island_visibility,
        DynamicIslandVisibilityMode::DesktopOnly
    );
    assert!(!loaded.dynamic_island_hide_in_fullscreen);
    assert!(
        !loaded.dynamic_island_enable,
        "reference alias must override the default"
    );
    assert!(loaded.dynamic_island_auto_hide);
    assert_eq!(loaded.dynamic_island_background, SurfaceBackground::Solid);
    assert_eq!(loaded.dynamic_island_background_hex(), Some("#102030"));
    assert!((loaded.dynamic_island_opacity - 0.65).abs() < f64::EPSILON);
    assert!(!loaded.dynamic_island_use_theme);
    assert_eq!(
        loaded
            .dynamic_island_placements
            .get("Clock")
            .map(String::as_str),
        Some("*")
    );
    // Island order values are widget IDs: lowercase legacy spellings are canonicalized
    // on load instead of tripping `IslandOrderInvalid` on the next save.
    assert_eq!(
        loaded
            .dynamic_island_widget_orders
            .get(r"\\.\DISPLAY1")
            .map(Vec::as_slice),
        Some(["Media".to_owned(), "Clock".to_owned()].as_slice())
    );

    save_to(&path, &loaded).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    for key in [
        "\"DynamicIslandPlacements\"",
        "\"DynamicIslandVisibility\"",
        "\"DynamicIslandHideInFullscreen\"",
        "\"DynamicIslandEnable\"",
        "\"DynamicIslandEnabled\"",
        "\"DynamicIslandAutoHide\"",
        "\"DynamicIslandBackground\"",
        "\"DynamicIslandBackgroundColor\"",
        "\"DynamicIslandOpacity\"",
        "\"DynamicIslandUseTheme\"",
        "\"DynamicIslandWidgetOrders\"",
    ] {
        assert!(raw.contains(key), "missing {key} in {raw}");
    }
    let reloaded = load_from(&path);
    assert!(!reloaded.dynamic_island_enable);
    assert_eq!(reloaded.dynamic_island_background_hex(), Some("#102030"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dynamic_island_click_through_is_opt_in_and_persists() {
    let mut settings: DockSettings = serde_json::from_str("{}").unwrap();
    assert!(!settings.dynamic_island_click_through);

    settings.dynamic_island_click_through = true;
    let persisted = serde_json::to_value(&settings).unwrap();
    assert_eq!(persisted["DynamicIslandClickThrough"], true);

    let reloaded: DockSettings = serde_json::from_value(persisted).unwrap();
    assert!(reloaded.dynamic_island_click_through);
}

#[test]
fn dynamic_island_enable_default_and_reference_alias_agree() {
    // An absent reference key must keep the default; the reference spelling must override it.
    assert!(DockSettings::default().dynamic_island_enable);
    assert!(
        serde_json::from_str::<DockSettings>(r#"{"DynamicIslandEnabled":true}"#)
            .unwrap()
            .dynamic_island_enable
    );
    assert!(
        !serde_json::from_str::<DockSettings>(r#"{"DynamicIslandEnabled":false}"#)
            .unwrap()
            .dynamic_island_enable
    );
    // The reference-facing spelling wins a conflict because settings.json is shared.
    let both = r#"{"DynamicIslandEnable":true,"DynamicIslandEnabled":false}"#;
    let deduped = normalize_legacy_json(both);
    let deduped: Value = serde_json::from_str(&deduped).unwrap();
    assert!(deduped.get("DynamicIslandEnable").is_none());
    assert!(deduped.get("DynamicIslandEnabled").is_some());
    let deduped = serde_json::to_string(&deduped).unwrap();
    assert!(
        !serde_json::from_str::<DockSettings>(&deduped)
            .unwrap()
            .dynamic_island_enable
    );
}

#[test]
fn island_background_hex_reads_typed_field_and_legacy_extra() {
    let mut settings = DockSettings::default();
    assert_eq!(settings.dynamic_island_background_hex(), None);
    settings.extra.insert(
        "DynamicIslandBackgroundColor".to_owned(),
        json!("  #abcdef  "),
    );
    assert_eq!(settings.dynamic_island_background_hex(), Some("#abcdef"));
    settings.dynamic_island_background_color = Some("bad-colour".to_owned());
    assert_eq!(settings.dynamic_island_background_hex(), None);
    settings.dynamic_island_background_color = Some("112233".to_owned());
    assert_eq!(settings.dynamic_island_background_hex(), Some("112233"));
}

#[test]
fn middle_click_and_fisheye_intensity_round_trip() {
    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-mclick-fisheye-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");

    let mut cfg = DockSettings::default();
    assert_eq!(cfg.middle_click_action, MiddleClickAction::NewWindow);
    assert_eq!(cfg.fisheye_intensity, FisheyeIntensity::Normal);
    assert!((FisheyeIntensity::Low.peak() - 0.20).abs() < f32::EPSILON);
    assert!((FisheyeIntensity::Normal.peak() - 0.42).abs() < f32::EPSILON);
    assert!((FisheyeIntensity::Strong.peak() - 0.70).abs() < f32::EPSILON);

    cfg.middle_click_action = MiddleClickAction::CloseWindow;
    cfg.fisheye_intensity = FisheyeIntensity::Strong;
    save_to(&path, &cfg).unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.middle_click_action, MiddleClickAction::CloseWindow);
    assert_eq!(loaded.fisheye_intensity, FisheyeIntensity::Strong);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn invalid_settings_fall_back_to_defaults_and_are_backed_up() {
    let dir = temp_dir("cfg-invalid");
    let path = dir.join("settings.json");
    // Both values are outside the reference slider ranges; the JSON itself is perfectly valid.
    fs::write(&path, r#"{"FocusMinutes":0,"DockWidthPixels":10}"#).unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.focus_minutes, 25);
    assert_eq!(loaded.dock_width_pixels, 900);
    assert!(path.exists(), "the rejected original must be kept");
    let has_backup = fs::read_dir(&dir).unwrap().flatten().any(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("settings.json.invalid-")
    });
    assert!(has_backup, "invalid settings must be backed up");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn valid_settings_load_without_creating_a_backup() {
    let dir = temp_dir("cfg-valid-no-backup");
    let path = dir.join("settings.json");
    fs::write(&path, r#"{"FocusMinutes":30,"DockWidthPixels":1200}"#).unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.focus_minutes, 30);
    assert_eq!(loaded.dock_width_pixels, 1200);
    assert!(!fs::read_dir(&dir).unwrap().flatten().any(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("settings.json.invalid-")
    }));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn save_writes_reference_aliases_next_to_canonical_keys() {
    let dir = temp_dir("cfg-alias-write");
    let path = dir.join("settings.json");
    let settings = DockSettings {
        enabled_widgets: vec!["Clock".to_owned(), "Media".to_owned()],
        installed_widgets: vec!["Clock".to_owned(), "Media".to_owned()],
        show_clock_widget: true,
        show_system_stats_widget: true,
        dock_width_mode: DockWidthMode::Fill,
        focus_mode: true,
        user_pinned_background_apps: vec!["path:app.exe".to_owned()],
        profiles: vec![DockProfile {
            name: "Focus".to_owned(),
            enabled_widgets: vec!["Clock".to_owned()],
            installed_widgets: vec!["Clock".to_owned()],
            ..DockProfile::default()
        }],
        ..DockSettings::default()
    };
    save_to(&path, &settings).unwrap();

    let raw = fs::read_to_string(&path).unwrap();
    let value: Value = serde_json::from_str(&raw).unwrap();
    let root = value.as_object().unwrap();
    for (canonical, alias) in [
        ("EnabledWidgets", "Widgets"),
        ("ShowClockWidget", "ShowClock"),
        ("ShowSystemStatsWidget", "ShowSystemStats"),
        ("FocusMode", "FocusModeEnabled"),
        ("UserPinnedBackgroundApps", "PinnedTrayIcons"),
    ] {
        assert_eq!(
            root.get(canonical),
            root.get(alias),
            "missing {canonical}/{alias} pair in {raw}"
        );
    }
    assert_eq!(
        root.get("DockWidthMode").and_then(Value::as_str),
        Some("Fill")
    );
    assert!(
        root.get("FullWidth").is_none(),
        "retired key must not be written"
    );
    assert!(
        root.get("Layout").is_none(),
        "retired key must not be written"
    );
    assert_eq!(
        root.get("Widgets").and_then(Value::as_array).unwrap().len(),
        2
    );
    let profile = root
        .get("Profiles")
        .and_then(Value::as_array)
        .and_then(|p| p.first())
        .and_then(Value::as_object)
        .unwrap();
    assert_eq!(profile.get("EnabledWidgets"), profile.get("Widgets"));
    assert_eq!(
        profile
            .get("Widgets")
            .and_then(Value::as_array)
            .unwrap()
            .len(),
        1
    );

    // Rust must still read its own double-spelled file, and keep the canonical values.
    let loaded = load_from(&path);
    assert_eq!(loaded.enabled_widgets, settings.enabled_widgets);
    assert_eq!(loaded.show_clock_widget, settings.show_clock_widget);
    assert_eq!(
        loaded.show_system_stats_widget,
        settings.show_system_stats_widget
    );
    assert!(loaded.dock_width_mode == DockWidthMode::Fill && loaded.focus_mode);
    assert_eq!(
        loaded.user_pinned_background_apps,
        settings.user_pinned_background_apps
    );
    assert_eq!(loaded.profiles[0].enabled_widgets, ["Clock"]);
    assert!(loaded.extra.is_empty(), "aliases must not leak into extra");
    assert!(loaded.profiles[0].extra.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn density_scope_global_ignores_overrides_and_per_widget_uses_them() {
    let mut settings = DockSettings {
        global_widget_density: WidgetDensityMode::Full,
        widget_density_overrides: BTreeMap::from([(
            "Clock".to_owned(),
            WidgetDensityMode::Compact,
        )]),
        ..DockSettings::default()
    };
    assert!(settings.widget_density_per_widget());
    assert_eq!(
        settings.resolve_widget_density("Clock"),
        WidgetDensityMode::Compact
    );

    settings.set_widget_density_per_widget(false);
    assert_eq!(
        settings.resolve_widget_density("Clock"),
        WidgetDensityMode::Full
    );

    settings.set_widget_density_per_widget(true);
    assert_eq!(
        settings.resolve_widget_density("Clock"),
        WidgetDensityMode::Compact
    );
    assert!(!DockSettings::default().widget_density_per_widget());
}

#[test]
fn save_canonicalizes_repairable_settings_before_validating() {
    let dir = temp_dir("cfg-canonicalize-before-validate");
    let path = dir.join("settings.json");
    let mut settings = DockSettings {
        enabled_widgets: vec!["stats".to_owned()],
        installed_widgets: vec!["SystemStats".to_owned()],
        widget_density_overrides: BTreeMap::from([(
            "stats".to_owned(),
            WidgetDensityMode::Compact,
        )]),
        dynamic_island_placements: HashMap::from([("CUSTOM:Usd-Try".to_owned(), "*".to_owned())]),
        dynamic_island_widget_orders: HashMap::from([(
            "DISPLAY1".to_owned(),
            vec!["systemstats".to_owned()],
        )]),
        ..DockSettings::default()
    };
    assert!(!settings.validate().is_empty(), "raw spellings are invalid");
    // The caller did not canonicalize; save must do it before checking validity.
    save_to(&path, &settings).unwrap();
    settings.canonicalize_widget_keys();
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());

    let loaded = load_from(&path);
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    assert_eq!(loaded.enabled_widgets, ["SystemStats"]);
    assert_eq!(loaded.installed_widgets, ["SystemStats"]);
    assert_eq!(
        loaded.widget_density_overrides.get("SystemStats"),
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
        &vec!["SystemStats".to_owned()]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn island_limits_are_not_tied_to_the_catalog_card_count() {
    let mut placements = HashMap::new();
    for index in 0..CATALOG_WIDGET_COUNT + 8 {
        placements.insert(
            format!("custom:card-{index}"),
            DYNAMIC_ISLAND_ALL_DISPLAYS.to_owned(),
        );
    }
    let mut settings = DockSettings {
        dynamic_island_placements: placements,
        dynamic_island_widget_orders: HashMap::from([(
            "DISPLAY1".to_owned(),
            (0..CATALOG_WIDGET_COUNT + 4)
                .map(|i| format!("custom:card-{i}"))
                .collect(),
        )]),
        ..DockSettings::default()
    };
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
    settings
        .dynamic_island_placements
        .insert("Clock".to_owned(), "*".to_owned());
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());

    let mut too_many = settings.clone();
    for index in 0..=MAX_ISLAND_PLACEMENTS {
        too_many
            .dynamic_island_placements
            .insert(format!("custom:extra-{index}"), "*".to_owned());
    }
    assert!(too_many.validate().contains(&"IslandPlacementInvalid"));
    let mut too_many = settings;
    too_many.dynamic_island_widget_orders.insert(
        "DISPLAY2".to_owned(),
        (0..=MAX_ISLAND_ORDER_IDS)
            .map(|i| format!("custom:order-{i}"))
            .collect(),
    );
    assert!(too_many.validate().contains(&"IslandOrderInvalid"));
}

fn invalid_backup_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut backups: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("settings.json.invalid-")
        })
        .map(|entry| entry.path())
        .collect();
    backups.sort();
    backups
}

#[test]
fn invalid_backups_never_overwrite_each_other() {
    let dir = temp_dir("cfg-invalid-backup-unique");
    let path = dir.join("settings.json");
    fs::write(&path, r#"{"FocusMinutes":0}"#).unwrap();
    backup_invalid_settings(&path);
    // Same unreadable content again: deduped instead of a second copy (F-4).
    backup_invalid_settings(&path);
    let backups = invalid_backup_files(&dir);
    assert_eq!(backups.len(), 1, "{backups:?}");

    // Different unreadable content is a distinct reject and keeps its own backup.
    fs::write(&path, r#"{"FocusMinutes":1}"#).unwrap();
    backup_invalid_settings(&path);
    let backups = invalid_backup_files(&dir);
    assert_eq!(backups.len(), 2, "{backups:?}");
    let contents: Vec<_> = backups
        .iter()
        .map(|backup| fs::read_to_string(backup).unwrap())
        .collect();
    assert!(contents.iter().any(|c| c.contains("\"FocusMinutes\":0")));
    assert!(contents.iter().any(|c| c.contains("\"FocusMinutes\":1")));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn invalid_backups_are_pruned_to_a_bounded_count() {
    let dir = temp_dir("cfg-invalid-backup-prune");
    let path = dir.join("settings.json");
    // Distinct corrupt contents, more than the retained bound.
    for index in 0..12 {
        fs::write(&path, format!(r#"{{"FocusMinutes":{index}}}"#)).unwrap();
        backup_invalid_settings(&path);
    }
    let backups = invalid_backup_files(&dir);
    assert!(
        backups.len() <= 5,
        "expected at most 5 retained backups, got {}: {backups:?}",
        backups.len()
    );
    assert_ne!(backups.len(), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn save_uses_unique_guid_temporary_files() {
    let dir = temp_dir("cfg-guid-tmp");
    let path = dir.join("settings.json");
    let first = unique_settings_tmp(&path);
    let second = unique_settings_tmp(&path);
    assert_ne!(first, second);
    let name = first.file_name().unwrap().to_string_lossy();
    assert!(name.starts_with("settings.json.") && name.ends_with(".tmp"));
    let guid = name
        .strip_prefix("settings.json.")
        .and_then(|rest| rest.strip_suffix(".tmp"))
        .unwrap();
    assert_eq!(guid.len(), 36);
    assert_eq!(guid.as_bytes()[14], b'4');
    assert!(matches!(guid.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));

    save_to(&path, &DockSettings::default()).unwrap();
    assert!(!dir.join("settings.json.tmp").exists());
    let mut entries: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        [".settings.json.lock", "settings.json"].map(std::ffi::OsString::from),
        "only the settings file and its persistent lock may remain"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn conflicting_aliases_prefer_the_reference_spelling() {
    let dir = temp_dir("cfg-alias-conflict");
    let path = dir.join("settings.json");
    fs::write(
        &path,
        r#"{
                "EnabledWidgets": ["Clock"],
                "Widgets": ["Media", "Weather"],
                "FullWidth": true,
                "Layout": "Floating",
                "FocusMode": true,
                "FocusModeEnabled": false,
                "DynamicIslandEnable": true,
                "DynamicIslandEnabled": false,
                "Profiles": [{"Name":"P","EnabledWidgets":["Clock"],"Widgets":["Weather","Focus"]}]
            }"#,
    )
    .unwrap();
    let loaded = load_from(&path);
    assert_eq!(loaded.enabled_widgets, ["Media", "Weather"]);
    assert_eq!(loaded.dock_width_mode, DockWidthMode::Auto);
    assert!(!loaded.focus_mode);
    assert!(!loaded.dynamic_island_enable);
    assert_eq!(loaded.profiles[0].enabled_widgets, ["Weather", "Focus"]);
    assert!(loaded.extra.is_empty(), "aliases must not leak into extra");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn island_placements_dedupe_ordinal_ignore_case() {
    let mut placements = HashMap::new();
    placements.insert("Clock".to_owned(), "*".to_owned());
    placements.insert("clock".to_owned(), "*".to_owned());
    let mut s = DockSettings {
        dynamic_island_placements: placements,
        ..DockSettings::default()
    };
    assert!(s.validate().contains(&"IslandPlacementInvalid"));
    // The shared-file reader normalizes case variants instead of resetting the file.
    s.canonicalize_widget_keys();
    assert_eq!(s.validate(), [] as [&str; 0]);
    assert_eq!(s.dynamic_island_placements.len(), 1);

    let dir = temp_dir("cfg-island-dedupe");
    let path = dir.join("settings.json");
    fs::write(
        &path,
        r#"{"DynamicIslandPlacements":{"Clock":"*","clock":"*"}}"#,
    )
    .unwrap();
    let loaded = load_from(&path);
    assert_eq!(loaded.dynamic_island_placements.len(), 1);
    assert_eq!(
        loaded
            .dynamic_island_placements
            .get("Clock")
            .map(String::as_str),
        Some("*")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn profile_names_dedupe_with_current_culture_rules() {
    let profile = |name: &str| DockProfile {
        name: name.to_owned(),
        ..DockProfile::default()
    };
    // Turkish CurrentCultureIgnoreCase treats i/İ and I/ı as the same letter.
    let tr = DockSettings {
        language: "tr-TR".to_owned(),
        profiles: vec![profile("i"), profile("İ")],
        ..DockSettings::default()
    };
    assert!(tr.validate().contains(&"ProfileInvalid"));
    let tr = DockSettings {
        language: "tr-TR".to_owned(),
        profiles: vec![profile("I"), profile("ı")],
        ..DockSettings::default()
    };
    assert!(tr.validate().contains(&"ProfileInvalid"));
    // Invariant culture keeps i and İ apart but folds I and ı together.
    let en = DockSettings {
        language: "en-US".to_owned(),
        profiles: vec![profile("i"), profile("İ")],
        ..DockSettings::default()
    };
    assert!(en.validate().is_empty(), "{:?}", en.validate());
    let en = DockSettings {
        language: "en-US".to_owned(),
        profiles: vec![profile("I"), profile("ı")],
        ..DockSettings::default()
    };
    assert!(en.validate().contains(&"ProfileInvalid"));
}

#[test]
fn backup_manifest_version_gate_matches_reference() {
    assert!(backup_manifest_version_supported(Some(
        br#"{"Format":"OpenTaskbarFullBackup","Version":1,"CreatedUtc":"2026-01-01T00:00:00Z"}"#
    )));
    assert!(backup_manifest_version_supported(Some(br#"{"version":1}"#)));
    assert!(backup_manifest_version_supported(Some(br#"{"vErSiOn":1}"#)));
    for raw in [
        br#"{"Version":99}"#.as_slice(),
        br#"{"Version":2}"#,
        br#"{"Version":"1"}"#,
        br#"{"Version":null}"#,
        b"{}",
        b"not json",
    ] {
        assert!(!backup_manifest_version_supported(Some(raw)), "{raw:?}");
    }
    assert!(!backup_manifest_version_supported(None));
}

#[test]
fn border_color_accepts_rgb_and_argb_hex_and_rejects_invalid() {
    for valid in [
        None,
        Some(""),
        Some("   "),
        Some("#112233"),
        Some("#aAbBcC"),
        Some("#FF112233"),
        Some("#80aAbBcC"),
    ] {
        let settings = DockSettings {
            dock_border_color: valid.map(str::to_owned),
            ..DockSettings::default()
        };
        assert!(
            !settings.validate().contains(&"BorderStyleInvalid"),
            "expected valid border color {valid:?}"
        );
    }

    for invalid in [
        "#123",
        "#12345",
        "#1234567",
        "#123456789",
        "112233",
        "#1122GG",
        "#ZZ112233",
    ] {
        let settings = DockSettings {
            dock_border_color: Some(invalid.to_owned()),
            ..DockSettings::default()
        };
        assert!(
            settings.validate().contains(&"BorderStyleInvalid"),
            "expected BorderStyleInvalid for {invalid:?}"
        );
    }
}

#[test]
fn theme_pack_id_accepts_unicode_and_rejects_traversal() {
    for valid in [
        "",
        "catppuccin",
        "tokyo-night",
        "Tema_2",
        "güneş-teması_1",
        "İstanbul_Gece",
        "日本語-theme",
    ] {
        let settings = DockSettings {
            theme_pack: valid.to_owned(),
            ..DockSettings::default()
        };
        assert!(
            !settings.validate().contains(&"ThemePackInvalid"),
            "expected valid theme pack id {valid:?}"
        );
    }

    for invalid in [
        "../x",
        "../escape",
        "a/b",
        r"a\b",
        "a:b",
        "bad id",
        ".hidden",
        "a..b",
        "bad\0id",
    ] {
        let settings = DockSettings {
            theme_pack: invalid.to_owned(),
            ..DockSettings::default()
        };
        assert!(
            settings.validate().contains(&"ThemePackInvalid"),
            "expected ThemePackInvalid for {invalid:?}"
        );
    }
    let too_long = DockSettings {
        theme_pack: "ğ".repeat(121),
        ..DockSettings::default()
    };
    assert!(too_long.validate().contains(&"ThemePackInvalid"));
}

#[test]
fn legacy_surface_opacity_is_migrated_once_and_dropped() {
    let dir = temp_dir("cfg-surface-opacity-range");
    let path = dir.join("settings.json");

    // Inside the legacy migration range without DockBackground: feeds all four surfaces.
    fs::write(&path, r#"{"SurfaceOpacity": 0.75}"#).unwrap();
    let loaded = load_from(&path);
    assert!((loaded.dock_opacity - 0.75).abs() < f64::EPSILON);
    assert!((loaded.menu_opacity - 0.75).abs() < f64::EPSILON);
    assert!((loaded.widget_opacity - 0.75).abs() < f64::EPSILON);
    assert!((loaded.settings_opacity - 0.75).abs() < f64::EPSILON);
    assert!(!loaded.extra.contains_key("SurfaceOpacity"));
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    save_to(&path, &loaded).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(!raw.contains("\"SurfaceOpacity\""), "{raw}");

    // Outside the migration range the value is simply dropped; the file still loads.
    fs::write(&path, r#"{"SurfaceOpacity": 0.45}"#).unwrap();
    let loaded = load_from(&path);
    assert!((loaded.dock_opacity - 0.9).abs() < f64::EPSILON);
    assert!(!loaded.extra.contains_key("SurfaceOpacity"));
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());

    // A stale invalid extra["SurfaceOpacity"] is stripped during canonicalization so saves succeed.
    let mut stale = DockSettings::default();
    stale
        .extra
        .insert("SurfaceOpacity".to_owned(), json!("not-a-number"));
    save_to(&path, &stale).unwrap();
    let reloaded = try_load_from(&path).unwrap();
    assert_eq!(reloaded.validate(), [] as [&str; 0]);
    assert!(!reloaded.extra.contains_key("SurfaceOpacity"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_file_with_retired_typed_and_extra_keys_still_loads() {
    let dir = temp_dir("cfg-retired-keys");
    let path = dir.join("settings.json");
    fs::write(
        &path,
        r#"{
            "Position": "Left",
            "ShowMedia": true,
            "ShowFocus": true,
            "ShowAudio": true,
            "ShowQuickSettings": true,
            "ShowWeather": true,
            "WheelVolumeEnabled": true,
            "AiUsageProviders": 3,
            "ShelfEnabled": false,
            "ClipboardIgnoreSensitive": false,
            "SmartOcrEnabled": false,
            "QuickScreenshotEnabled": false,
            "AgentMonitorEnabled": true,
            "AgentApprovalBanners": false,
            "TodoRemindersEnabled": false,
            "TodoIcalUrl": "https://example.com/cal.ics",
            "TodoIcalPollMinutes": 30,
            "OcrHotkey": "not a hotkey",
            "ScreenshotHotkey": "Ctrl+Shift+S",
            "ClipboardHotkey": "Ctrl+Shift+V",
            "enable_live_tray_host": true,
            "ThemeApplicationIcons": true,
            "UptimeUrls": ["https://example.com", "http://example.org"],
            "FinanceMonthlyGoalUsd": 25000.0,
            "ShopifyStoreDomain": "my-store.myshopify.com"
        }"#,
    )
    .unwrap();

    let loaded = load_from(&path);
    assert_eq!(loaded.position, DockPosition::Left);
    assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
    for key in RETIRED_SETTINGS_KEYS {
        assert!(
            !loaded.extra.contains_key(key),
            "retired key {key} survived load"
        );
    }

    save_to(&path, &loaded).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    for key in RETIRED_SETTINGS_KEYS {
        // The surface-opacity and typed-authority spellings are retired as
        // `extra` keys only; the typed fields legitimately write the same
        // spelling back.
        if SURFACE_OPACITY_KEYS.contains(&key) || TYPED_AUTHORITY_KEYS.contains(&key) {
            continue;
        }
        assert!(
            !raw.contains(&format!("\"{key}\"")),
            "retired key {key} written back: {raw}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn try_load_from_returns_errors_instead_of_silently_defaulting() {
    let dir = temp_dir("cfg-try-load");
    let missing = dir.join("missing.json");
    let err = try_load_from(&missing).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);

    let corrupt = dir.join("corrupt.json");
    fs::write(&corrupt, "{not valid json").unwrap();
    let err = try_load_from(&corrupt).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);

    let invalid = dir.join("invalid.json");
    fs::write(&invalid, r#"{"FocusMinutes": 0}"#).unwrap();
    let err = try_load_from(&invalid).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);

    // A pathological oversized file is rejected before it is read into memory.
    let oversized = dir.join("oversized.json");
    let file = fs::File::create(&oversized).unwrap();
    file.set_len(MAX_SETTINGS_FILE_BYTES + 1).unwrap();
    drop(file);
    let err = try_load_from(&oversized).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert!(err.to_string().contains("read cap"), "{err}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_save_and_try_load_stress_has_zero_errors() {
    let dir = temp_dir("cfg-concurrent-stress");
    let path = dir.join("settings.json");
    save_to(&path, &DockSettings::default()).unwrap();

    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader_done = std::sync::Arc::clone(&done);
    let reader_path = path.clone();

    let reader = std::thread::spawn(move || -> usize {
        let mut reads = 0usize;
        while !reader_done.load(Ordering::Acquire) || reads < 10 {
            let loaded =
                try_load_from(&reader_path).expect("concurrent try_load_from must never fail");
            assert!(loaded.validate().is_empty(), "{:?}", loaded.validate());
            reads += 1;
        }
        reads
    });

    for i in 0..40u32 {
        let mut settings = DockSettings {
            weather_city: format!("City-{i}"),
            ..DockSettings::default()
        };
        settings.set_countdown_default_minutes((i % 60) + 1);
        save_to(&path, &settings).expect("rapid save_to must succeed");
    }
    done.store(true, Ordering::Release);

    let reads = reader.join().unwrap();
    assert!(reads >= 10);

    let final_loaded = try_load_from(&path).unwrap();
    assert_eq!(final_loaded.weather_city, "City-39");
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
    assert!(leftovers.is_empty(), "leftover tmp files: {leftovers:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn extra_backed_dynamic_island_and_widget_helpers_round_trip() {
    let dir = temp_dir("cfg-extra-helpers");
    let path = dir.join("settings.json");

    let mut settings = DockSettings::default();
    assert_eq!(
        settings.dynamic_island_style(),
        DynamicIslandStyle::Attached
    );
    assert_eq!(settings.dynamic_island_layout(), DynamicIslandLayout::Paged);
    assert!(settings.dynamic_island_show_focus_widgets());
    assert_eq!(settings.shrink_priority_bias(), 0);
    assert_eq!(settings.countdown_default_minutes(), 15);

    settings.set_dynamic_island_style(DynamicIslandStyle::Floating);
    settings.set_dynamic_island_layout(DynamicIslandLayout::Strip);
    settings.set_dynamic_island_show_focus_widgets(false);
    settings.set_shrink_priority_bias(42);
    settings.set_countdown_default_minutes(999);
    assert_eq!(settings.shrink_priority_bias(), 10);
    assert_eq!(settings.countdown_default_minutes(), 180);

    settings.set_shrink_priority_bias(-42);
    settings.set_countdown_default_minutes(0);
    assert_eq!(settings.shrink_priority_bias(), -10);
    assert_eq!(settings.countdown_default_minutes(), 1);

    settings.set_shrink_priority_bias(3);
    settings.set_countdown_default_minutes(25);
    save_to(&path, &settings).unwrap();

    let reloaded = try_load_from(&path).unwrap();
    assert_eq!(
        reloaded.dynamic_island_style(),
        DynamicIslandStyle::Floating
    );
    assert_eq!(reloaded.dynamic_island_layout(), DynamicIslandLayout::Strip);
    assert!(!reloaded.dynamic_island_show_focus_widgets());
    assert_eq!(reloaded.shrink_priority_bias(), 3);
    assert_eq!(reloaded.countdown_default_minutes(), 25);
    assert!(reloaded.validate().is_empty(), "{:?}", reloaded.validate());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dynamic_island_style_defaults_to_attached_and_preserves_legacy_configs() {
    let dir = temp_dir("cfg-di-style-migration");

    // 1. Fresh default install uses Attached.
    let fresh = DockSettings::default();
    assert_eq!(fresh.dynamic_island_style(), DynamicIslandStyle::Attached);

    // 2. Empty JSON object behaves like a fresh install.
    let empty_path = dir.join("empty.json");
    fs::write(&empty_path, "{}").unwrap();
    assert_eq!(
        try_load_from(&empty_path).unwrap().dynamic_island_style(),
        DynamicIslandStyle::Attached
    );

    // 3. Legacy non-empty config omitting DynamicIslandStyle keeps Notch.
    let legacy_path = dir.join("legacy.json");
    fs::write(&legacy_path, r#"{"DynamicIslandEnabled": true}"#).unwrap();
    assert_eq!(
        try_load_from(&legacy_path).unwrap().dynamic_island_style(),
        DynamicIslandStyle::Notch
    );

    // 4. Explicit Floating / Notch / Attached preferences are never overwritten.
    for (raw, expected) in [
        ("Floating", DynamicIslandStyle::Floating),
        ("Notch", DynamicIslandStyle::Notch),
        ("Attached", DynamicIslandStyle::Attached),
    ] {
        let p = dir.join(format!("{raw}.json"));
        fs::write(&p, format!(r#"{{"DynamicIslandStyle": "{raw}"}}"#)).unwrap();
        assert_eq!(try_load_from(&p).unwrap().dynamic_island_style(), expected);
    }

    // 5. Resetting restores the new default (Attached).
    let mut customized = DockSettings::default();
    customized.set_dynamic_island_style(DynamicIslandStyle::Floating);
    assert_eq!(
        customized.dynamic_island_style(),
        DynamicIslandStyle::Floating
    );
    assert_eq!(
        DockSettings::default().dynamic_island_style(),
        DynamicIslandStyle::Attached
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn canonicalize_placements_preserves_recent_alias_updates() {
    let mut settings = DockSettings::default();
    settings
        .dynamic_island_placements
        .insert("SystemStats".to_owned(), "DISPLAY1".to_owned());
    settings
        .dynamic_island_placements
        .insert("Clock".to_owned(), "*".to_owned());
    // Simulate UI writing a legacy alias key on top of an already-canonical map.
    settings
        .dynamic_island_placements
        .insert("stats".to_owned(), "DISPLAY2".to_owned());

    settings.canonicalize_widget_keys();
    assert_eq!(settings.dynamic_island_placements.len(), 2);
    assert_eq!(
        settings
            .dynamic_island_placements
            .get("SystemStats")
            .map(String::as_str),
        Some("DISPLAY2")
    );
    assert_eq!(
        settings
            .dynamic_island_placements
            .get("Clock")
            .map(String::as_str),
        Some("*")
    );
}

#[test]
fn local_productivity_widgets_are_supported_and_retired_ids_stay_rejected() {
    assert_eq!(SUPPORTED_WIDGET_IDS.len(), 64);
    assert_eq!(CATALOG_WIDGET_COUNT, 62);
    for id in [
        "Clock",
        "Date",
        "DayProgress",
        "WeekProgress",
        "MonthProgress",
        "YearProgress",
        "ScreenTime",
        "screentime",
        "PowerMode",
        "powermode",
    ] {
        assert!(is_supported_widget_id(id), "{id} should be supported");
    }
    assert!(!is_supported_widget_id("Markets"));
    assert!(!is_supported_widget_id("markets"));
    assert!(!is_supported_widget_id("Calendar"));
    assert!(!is_supported_widget_id("calendar"));
    // Pack 7 retired Privacy (and Uptime + fin_*): no longer supported.
    assert!(!is_supported_widget_id("Privacy"));
    assert!(!is_supported_widget_id("privacy"));
    // The Color Picker widget is retired as well.
    assert!(!is_supported_widget_id("ColorPicker"));
    assert!(!is_supported_widget_id("colorpicker"));
    assert!(is_supported_widget_id("Kick"));
    assert!(is_supported_widget_id("kick"));
    assert!(is_supported_widget_id("Twitch"));
    assert!(is_supported_widget_id("twitch"));

    for id in [
        "QuickNotes",
        "Todo",
        "FileDrop",
        "ClipboardHistory",
        "Currency",
        "Crypto",
        "StockMarket",
        "GitStatus",
        "GitHubActivity",
        "Email",
    ] {
        assert!(is_supported_widget_id(id), "{id}");
    }
    assert_eq!(
        canonical_builtin_widget_id("quicknotes"),
        Some("QuickNotes")
    );
    assert_eq!(canonical_builtin_widget_id("todo"), Some("Todo"));
    assert_eq!(canonical_builtin_widget_id("filedrop"), Some("FileDrop"));
    assert_eq!(canonical_builtin_widget_id("currency"), Some("Currency"));

    for retired in ["Clipboard", "FileShelf", "Tasks", "AiAgents", "agents"] {
        assert!(!is_supported_widget_id(retired), "{retired}");
    }
    for analytics in ["DevPlausible", "DevDataFast", "DevDub"] {
        assert!(is_supported_widget_id(analytics), "{analytics}");
    }
}

#[test]
fn analytics_widget_ids_and_plausible_site_id_round_trip_and_normalize() {
    assert_eq!(canonical_widget_setting_id("dev_plausible"), "DevPlausible");
    assert_eq!(canonical_widget_setting_id("plausible"), "DevPlausible");
    assert_eq!(canonical_widget_setting_id("dev_datafast"), "DevDataFast");
    assert_eq!(canonical_widget_setting_id("datafast"), "DevDataFast");
    assert_eq!(canonical_widget_setting_id("dev_dub"), "DevDub");
    assert_eq!(canonical_widget_setting_id("dub"), "DevDub");

    assert_eq!(
        DockSettings::normalize_plausible_site_id("  HTTPS://Example.COM/blog?ref=1  "),
        "example.com"
    );
    assert_eq!(
        DockSettings::normalize_plausible_site_id("http://sub.site.io."),
        "sub.site.io"
    );
    assert_eq!(
        DockSettings::normalize_plausible_site_id("bad domain name"),
        ""
    );

    let mut settings = DockSettings::default();
    // Default analytics widgets are opt-in (disabled) and site_id is omitted when empty.
    assert!(!settings.is_widget_enabled("dev_plausible"));
    assert!(!settings.is_widget_enabled("dev_datafast"));
    assert!(!settings.is_widget_enabled("dev_dub"));
    let default_json = serde_json::to_string(&settings).unwrap();
    assert!(!default_json.contains("PlausibleSiteId"));

    // Snake_case alias deserializes cleanly.
    let loaded: DockSettings =
        serde_json::from_str(r#"{"plausible_site_id": "docs.opentaskbar.dev"}"#).unwrap();
    assert_eq!(loaded.plausible_site_id, "docs.opentaskbar.dev");
    assert_eq!(loaded.validate(), [] as [&str; 0]);

    // Invalid hand-edited values are flagged by validation.
    settings.plausible_site_id = "bad\nvalue".to_owned();
    assert!(settings.validate().contains(&"PlausibleSiteIdInvalid"));
}

#[test]
fn email_settings_normalize_client_id_and_clamp_refresh_interval() {
    let mut settings = DockSettings::default();
    let default_id = option_env!("OPENTASKBAR_MS_CLIENT_ID")
        .and_then(normalized_microsoft_client_id)
        .unwrap_or_default();
    assert_eq!(settings.email_client_id(), default_id);
    assert_eq!(settings.custom_email_client_id(), None);
    assert_eq!(settings.email_refresh_minutes(), 5);
    assert_eq!(settings.email_credential_revision(), 0);

    settings.set_email_client_id("A0B1C2D3-E4F5-6789-ABCD-0123456789EF".to_owned());
    assert_eq!(
        settings.email_client_id(),
        "a0b1c2d3-e4f5-6789-abcd-0123456789ef"
    );
    settings.set_email_client_id("not-a-guid".to_owned());
    assert_eq!(
        settings.email_client_id(),
        "a0b1c2d3-e4f5-6789-abcd-0123456789ef"
    );

    settings.set_email_refresh_minutes(1);
    assert_eq!(settings.email_refresh_minutes(), 5);
    settings.set_email_refresh_minutes(60);
    assert_eq!(settings.email_refresh_minutes(), 60);
    settings.mark_email_credentials_changed();
    assert_eq!(settings.email_credential_revision(), 1);
    settings.clear_email_client_id();
    assert_eq!(settings.custom_email_client_id(), None);
    assert_eq!(settings.email_client_id(), default_id);
}

#[test]
fn google_email_client_id_normalizes_and_migrates_variants() {
    let mut settings = DockSettings::default();
    let default_id = option_env!("OPENTASKBAR_GOOGLE_CLIENT_ID")
        .and_then(normalized_google_client_id)
        .unwrap_or_default();
    assert_eq!(settings.google_email_client_id(), default_id);
    assert_eq!(settings.custom_google_email_client_id(), None);
    settings.set_google_email_client_id(" 123-abc.apps.googleusercontent.com ".to_owned());
    assert_eq!(
        settings.google_email_client_id(),
        "123-abc.apps.googleusercontent.com"
    );
    // A Microsoft GUID is not a Google client id and must not replace it.
    settings.set_google_email_client_id("a0b1c2d3-e4f5-6789-abcd-0123456789ef".to_owned());
    assert_eq!(
        settings.google_email_client_id(),
        "123-abc.apps.googleusercontent.com"
    );
    settings.clear_google_email_client_id();
    assert_eq!(settings.custom_google_email_client_id(), None);
    assert_eq!(settings.google_email_client_id(), default_id);

    // Legacy variant spellings in raw JSON adopt onto the canonical key.
    let normalized =
        normalize_legacy_json(r#"{"google_client_id":"123-abc.apps.googleusercontent.com"}"#);
    let loaded: DockSettings = serde_json::from_str(&normalized).unwrap();
    assert_eq!(
        loaded.google_email_client_id(),
        "123-abc.apps.googleusercontent.com"
    );
    let normalized =
        normalize_legacy_json(r#"{"GOOGLECLIENTID":"456-def.apps.googleusercontent.com"}"#);
    let loaded: DockSettings = serde_json::from_str(&normalized).unwrap();
    assert_eq!(
        loaded.google_email_client_id(),
        "456-def.apps.googleusercontent.com"
    );
}

#[test]
fn brightness_widget_id_canonicalizes_to_the_catalog_spelling() {
    assert!(is_supported_widget_id("Brightness"));
    assert!(is_supported_widget_id("brightness"));
    assert_eq!(
        canonical_builtin_widget_id("brightness"),
        Some("Brightness")
    );
    assert_eq!(
        canonical_builtin_widget_id("BRIGHTNESS"),
        Some("Brightness")
    );
    // The catalog order keeps the brightness card right after Audio.
    let audio = SUPPORTED_WIDGET_IDS
        .iter()
        .position(|id| *id == "Audio")
        .expect("Audio is a supported widget");
    assert_eq!(SUPPORTED_WIDGET_IDS[audio + 1], "Brightness");
}

#[test]
fn brightness_settings_defaults_clamping_and_round_trip() {
    let mut settings = DockSettings::default();

    // Factory defaults: unison off, percentage shown, wheel on, 5% steps.
    assert!(!settings.brightness_unison());
    assert!(settings.brightness_show_percent());
    assert!(settings.brightness_wheel_enabled());
    assert_eq!(settings.brightness_wheel_step(), 5);
    assert_eq!(DockSettings::BRIGHTNESS_WHEEL_STEP_DEFAULT, 5);
    assert_eq!(DockSettings::BRIGHTNESS_WHEEL_STEP_MIN, 1);
    assert_eq!(DockSettings::BRIGHTNESS_WHEEL_STEP_MAX, 10);

    // A legacy settings file without the keys keeps the defaults.
    let legacy: DockSettings = serde_json::from_str("{}").expect("empty legacy JSON parses");
    assert!(!legacy.brightness_unison());
    assert!(legacy.brightness_show_percent());
    assert!(legacy.brightness_wheel_enabled());
    assert_eq!(legacy.brightness_wheel_step(), 5);

    settings.set_brightness_unison(true);
    settings.set_brightness_show_percent(false);
    settings.set_brightness_wheel_enabled(false);
    settings.set_brightness_wheel_step(3);

    // Out-of-range wheel steps clamp to 1..=10.
    settings.set_brightness_wheel_step(0);
    assert_eq!(settings.brightness_wheel_step(), 1);
    settings.set_brightness_wheel_step(99);
    assert_eq!(settings.brightness_wheel_step(), 10);

    // The typed accessors persist through the `extra` map under the exact
    // canonical key names used by the reference build.
    let json = serde_json::to_string(&settings).expect("serialize settings");
    assert!(json.contains("\"BrightnessUnison\":true"));
    assert!(json.contains("\"BrightnessShowPercent\":false"));
    assert!(json.contains("\"BrightnessWheelEnabled\":false"));
    assert!(json.contains("\"BrightnessWheelStep\":10"));
    let reloaded: DockSettings = serde_json::from_str(&json).expect("deserialize settings");
    assert!(reloaded.brightness_unison());
    assert!(!reloaded.brightness_show_percent());
    assert!(!reloaded.brightness_wheel_enabled());
    assert_eq!(reloaded.brightness_wheel_step(), 10);
}

#[test]
fn social_youtube_widget_settings_default_empty_canonicalize_and_validate() {
    let mut s = DockSettings::default();
    assert_eq!(s.youtube_channel_id, "");
    assert!(!s.is_widget_enabled("social_youtube"));
    assert_eq!(
        canonical_widget_setting_id("social_youtube"),
        "SocialYouTube"
    );
    assert_eq!(canonical_widget_setting_id("youtube"), "SocialYouTube");
    assert!(is_supported_widget_id("SocialYouTube"));

    s.set_widget_enabled("social_youtube", true);
    s.youtube_channel_id = "@OpenTaskbar".to_owned();
    assert!(s.validate().is_empty(), "{:?}", s.validate());

    let encoded = serde_json::to_value(&s).unwrap();
    assert_eq!(encoded["YoutubeChannelId"], "@OpenTaskbar");
    let decoded: DockSettings = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded.youtube_channel_id, "@OpenTaskbar");

    let mut oversized = DockSettings {
        youtube_channel_id: "a".repeat(129),
        ..Default::default()
    };
    let errs = oversized.validate();
    assert!(errs.contains(&"YouTubeChannelIdTooLong"), "{errs:?}");
    oversized.youtube_channel_id.clear();
    assert_eq!(oversized.validate(), Vec::<&str>::new());
}

#[test]
fn social_followers_pack8_widget_settings_default_empty_canonicalize_and_validate() {
    let mut s = DockSettings::default();
    assert_eq!(s.social_twitch_handle, "");
    assert_eq!(s.social_kick_handle, "");
    assert_eq!(s.social_instagram_handle, "");
    assert_eq!(s.social_x_handle, "");

    assert_eq!(canonical_widget_setting_id("social_twitch"), "SocialTwitch");
    assert_eq!(canonical_widget_setting_id("social_kick"), "SocialKick");
    assert_eq!(
        canonical_widget_setting_id("social_instagram"),
        "SocialInstagram"
    );
    assert_eq!(canonical_widget_setting_id("instagram"), "SocialInstagram");
    assert_eq!(canonical_widget_setting_id("social_x"), "SocialX");
    assert_eq!(canonical_widget_setting_id("twitter"), "SocialX");
    assert_eq!(canonical_widget_setting_id("x"), "SocialX");

    for id in ["SocialTwitch", "SocialKick", "SocialInstagram", "SocialX"] {
        assert!(is_supported_widget_id(id), "{id} should be supported");
        s.set_widget_enabled(id, true);
    }

    s.social_twitch_handle = "@denizplays".to_owned();
    s.social_kick_handle = "@eceatolye".to_owned();
    s.social_instagram_handle = "@arda.dev".to_owned();
    s.social_x_handle = "@kspinf".to_owned();
    assert!(s.validate().is_empty(), "{:?}", s.validate());

    let encoded = serde_json::to_value(&s).unwrap();
    assert_eq!(encoded["SocialTwitchHandle"], "@denizplays");
    assert_eq!(encoded["SocialKickHandle"], "@eceatolye");
    assert_eq!(encoded["SocialInstagramHandle"], "@arda.dev");
    assert_eq!(encoded["SocialXHandle"], "@kspinf");
    let decoded: DockSettings = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded.social_twitch_handle, "@denizplays");
    assert_eq!(decoded.social_kick_handle, "@eceatolye");
    assert_eq!(decoded.social_instagram_handle, "@arda.dev");
    assert_eq!(decoded.social_x_handle, "@kspinf");

    let oversized = DockSettings {
        social_twitch_handle: "a".repeat(129),
        social_kick_handle: "b".repeat(129),
        social_instagram_handle: "c".repeat(129),
        social_x_handle: "d".repeat(129),
        ..Default::default()
    };
    let errs = oversized.validate();
    assert!(errs.contains(&"SocialTwitchHandleTooLong"), "{errs:?}");
    assert!(errs.contains(&"SocialKickHandleTooLong"), "{errs:?}");
    assert!(errs.contains(&"SocialInstagramHandleTooLong"), "{errs:?}");
    assert!(errs.contains(&"SocialXHandleTooLong"), "{errs:?}");
}

#[test]
fn awake_widget_id_and_settings_default_normalize_and_round_trip() {
    assert!(is_supported_widget_id("Awake"));
    assert!(is_supported_widget_id("awake"));
    assert_eq!(canonical_widget_setting_id("awake"), "Awake");
    assert_eq!(canonical_builtin_widget_id(" AWAKE "), Some("Awake"));

    let defaults = DockSettings::default();
    assert!(defaults.awake_keep_display);
    assert_eq!(defaults.awake_default_minutes, AWAKE_DEFAULT_MINUTES);
    assert_eq!(AWAKE_DEFAULT_MINUTES, 60);
    assert!(AWAKE_DURATION_PRESETS.contains(&0), "indefinite preset");

    let dir = temp_dir("cfg-awake");
    let path = dir.join("settings.json");
    let s = DockSettings {
        awake_keep_display: false,
        awake_default_minutes: 0,
        ..DockSettings::default()
    };
    save_to(&path, &s).unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.contains("\"AwakeKeepDisplay\": false"), "{raw}");
    assert!(raw.contains("\"AwakeDefaultMinutes\": 0"), "{raw}");
    let loaded = load_from(&path);
    assert!(!loaded.awake_keep_display);
    assert_eq!(loaded.awake_default_minutes, 0);

    // An unknown imported duration falls back to the default preset instead of
    // rejecting the whole file.
    std::fs::write(
        &path,
        raw.replace("\"AwakeDefaultMinutes\": 0", "\"AwakeDefaultMinutes\": 7"),
    )
    .unwrap();
    let repaired = load_from(&path);
    assert_eq!(repaired.awake_default_minutes, AWAKE_DEFAULT_MINUTES);
    assert!(!repaired.awake_keep_display);

    let mut corrupted = DockSettings {
        awake_default_minutes: 45,
        ..DockSettings::default()
    };
    corrupted.normalize_awake_fields();
    assert_eq!(corrupted.awake_default_minutes, AWAKE_DEFAULT_MINUTES);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn finance_widget_ids_and_settings_validation() {
    // Pack 7 retired every fin_* widget: snake ids no longer canonicalize
    // to PascalCase names and neither form is supported anymore. The typed
    // settings fields were removed with the widgets; legacy files carry the
    // dead keys only as unknown JSON, which load strips via
    // `RETIRED_SETTINGS_KEYS`.
    for (snake, pascal) in [
        ("fin_total_revenue", "FinTotalRevenue"),
        ("fin_stripe", "FinStripe"),
        ("fin_polar", "FinPolar"),
        ("fin_lemon_squeezy", "FinLemonSqueezy"),
        ("fin_paddle", "FinPaddle"),
        ("fin_gumroad", "FinGumroad"),
        ("fin_dodo", "FinDodo"),
        ("fin_shopify", "FinShopify"),
    ] {
        assert_eq!(canonical_widget_setting_id(snake), snake);
        assert!(!is_supported_widget_id(pascal), "{pascal}");
        assert!(!is_supported_widget_id(snake), "{snake}");
    }

    assert_eq!(
        normalize_shopify_store_domain("  HTTPS://My-Store.myshopify.com/  "),
        "my-store.myshopify.com"
    );
    assert!(is_valid_shopify_store_domain("my-store.myshopify.com"));
    assert!(!is_valid_shopify_store_domain(
        "http://my-store.myshopify.com"
    ));
    assert!(!is_valid_shopify_store_domain("evil.example.com"));
    assert!(!is_valid_shopify_store_domain("sub.my-store.myshopify.com"));
    assert!(!is_valid_shopify_store_domain(
        "my-store.myshopify.com/admin"
    ));
    assert!(!is_valid_shopify_store_domain("-bad.myshopify.com"));

    let mut s = DockSettings::default();
    assert_eq!(s.validate(), [] as [&str; 0]);

    // Non-finite glass/island/font values must fail validation so the save
    // path cannot persist them as `null` and poison the next load.
    s.glass_blur_sigma = f64::NAN;
    assert!(s.validate().contains(&"GlassBlurSigmaOutOfRange"));
    s.glass_blur_sigma = 12.0;
    s.glass_saturation = f64::INFINITY;
    assert!(s.validate().contains(&"GlassSaturationOutOfRange"));
    s.glass_saturation = 1.0;
    s.ui_font_size = f32::NAN;
    assert!(s.validate().contains(&"UiFontSizeOutOfRange"));
    s.ui_font_size = 13.0;
    s.dynamic_island_opacity = 0.0;
    assert!(s.validate().contains(&"DynamicIslandOpacityOutOfRange"));
    s.dynamic_island_opacity = 1.0;
    assert_eq!(s.validate(), [] as [&str; 0]);
}

#[test]
fn extra_backed_feature_settings_defaults_clamping_and_round_trip() {
    let dir = temp_dir("cfg-feature-extras");
    let path = dir.join("settings.json");

    let mut s = DockSettings::default();

    // Verify defaults.
    assert_eq!(s.dynamic_island_idle_mode(), DynamicIslandIdleMode::Full);
    assert_eq!(
        s.dynamic_island_closed_display(),
        DynamicIslandClosedDisplay::MinimalLine
    );
    assert!(!s.dynamic_island_hover_expand());
    assert_eq!(s.dynamic_island_hover_delay_ms(), 220);
    assert_eq!(s.dynamic_island_auto_close_secs(), 12);
    assert!(!s.dynamic_island_follow_mouse());
    assert!((s.dynamic_island_scale() - 1.0).abs() < f32::EPSILON);

    assert!(s.hud_volume_enabled());
    assert!(s.hud_brightness_enabled());
    assert!(s.hud_capslock_enabled());
    assert!(s.hud_keyboard_lang_enabled());
    assert!(s.hud_power_enabled());
    assert!(s.hud_network_enabled());
    assert!(s.hud_bluetooth_enabled());
    assert_eq!(s.hud_duration_ms(), 1600);
    assert!(
        s.hud_volume_enabled()
            || s.hud_brightness_enabled()
            || s.hud_capslock_enabled()
            || s.hud_keyboard_lang_enabled()
            || s.hud_power_enabled()
            || s.hud_network_enabled()
            || s.hud_bluetooth_enabled()
    );

    assert!(s.island_notifications_enabled());
    assert_eq!(s.island_notifications_duration_ms(), 4500);
    assert!(s.island_notifications_respect_focus());
    assert_eq!(
        s.island_notifications_muted_apps(),
        [] as [std::string::String; 0]
    );

    assert_eq!(s.shelf_max_items(), 16);
    assert!(s.shelf_confirm_clear());

    assert_eq!(s.currency_base(), "USD");
    assert_eq!(s.currency_quote(), "TRY");
    assert_eq!(s.currency_refresh_minutes(), 30);
    assert!(s.currency_show_change());
    s.set_currency_base(" eur ".to_owned());
    s.set_currency_quote("gbp".to_owned());
    s.set_currency_refresh_minutes(5);
    s.set_currency_show_change(false);
    assert_eq!(s.currency_base(), "EUR");
    assert_eq!(s.currency_quote(), "GBP");
    assert_eq!(s.currency_refresh_minutes(), 15);
    assert!(!s.currency_show_change());
    s.set_currency_base("U$D".to_owned());
    assert_eq!(s.currency_base(), "USD");
    s.set_currency_refresh_minutes(1000);
    assert_eq!(s.currency_refresh_minutes(), 120);

    assert!(!s.clipboard_history_enabled());
    assert_eq!(s.clipboard_max_items(), 50);
    assert_eq!(s.clipboard_retention_days(), 7);
    assert_eq!(s.clipboard_excluded_apps(), [] as [String; 0]);

    s.set_clipboard_max_items(500);
    assert_eq!(s.clipboard_max_items(), 50);
    s.set_clipboard_retention_days(0);
    assert_eq!(s.clipboard_retention_days(), 1);
    s.set_clipboard_excluded_apps(vec![
        "chrome.exe".to_owned(),
        "Chrome.exe".to_owned(),
        r"C:\\Apps\\browser.exe".to_owned(),
        "editor.exe".to_owned(),
    ]);
    assert_eq!(s.clipboard_excluded_apps(), ["chrome.exe", "editor.exe"]);

    assert!(s.media_waveform_enabled());
    assert!(!s.media_lyrics_enabled());
    assert!(s.media_lyrics_pill_enabled());

    assert!(s.privacy_indicators_enabled());
    assert!(s.quick_power_actions_enabled());
    assert_eq!(s.island_toggle_hotkey(), "");

    assert!(s.wireless_multi_brand_enabled());
    assert_eq!(
        s.wireless_disabled_vendors(),
        [] as [std::string::String; 0]
    );

    // Verify clamping bounds.
    s.set_dynamic_island_hover_delay_ms(10);
    assert_eq!(s.dynamic_island_hover_delay_ms(), 80);
    s.set_dynamic_island_hover_delay_ms(5000);
    assert_eq!(s.dynamic_island_hover_delay_ms(), 1000);

    s.set_dynamic_island_auto_close_secs(999);
    assert_eq!(s.dynamic_island_auto_close_secs(), 120);

    s.set_dynamic_island_scale(0.1);
    assert!((s.dynamic_island_scale() - 0.8).abs() < f32::EPSILON);
    s.set_dynamic_island_scale(3.0);
    assert!((s.dynamic_island_scale() - 1.35).abs() < f32::EPSILON);
    s.set_dynamic_island_scale(f32::NAN);
    assert!((s.dynamic_island_scale() - 1.0).abs() < f32::EPSILON);

    s.set_hud_duration_ms(100);
    assert_eq!(s.hud_duration_ms(), 600);
    s.set_hud_duration_ms(99999);
    assert_eq!(s.hud_duration_ms(), 6000);

    s.set_island_notifications_duration_ms(100);
    assert_eq!(s.island_notifications_duration_ms(), 1500);
    s.set_island_notifications_duration_ms(99999);
    assert_eq!(s.island_notifications_duration_ms(), 12000);

    s.set_shelf_max_items(1);
    assert_eq!(s.shelf_max_items(), 4);
    s.set_shelf_max_items(99);
    assert_eq!(s.shelf_max_items(), 32);

    s.set_clipboard_max_items(1);
    assert_eq!(s.clipboard_max_items(), 5);
    s.set_clipboard_max_items(99);
    assert_eq!(s.clipboard_max_items(), 50);

    // No HUD surface stays enabled once all 7 HUD flags are disabled; a
    // single re-enabled flag turns its own surface back on.
    s.set_hud_volume_enabled(false);
    s.set_hud_brightness_enabled(false);
    s.set_hud_capslock_enabled(false);
    s.set_hud_keyboard_lang_enabled(false);
    s.set_hud_power_enabled(false);
    s.set_hud_network_enabled(false);
    s.set_hud_bluetooth_enabled(false);
    assert!(
        !s.hud_volume_enabled()
            && !s.hud_brightness_enabled()
            && !s.hud_capslock_enabled()
            && !s.hud_keyboard_lang_enabled()
            && !s.hud_power_enabled()
            && !s.hud_network_enabled()
            && !s.hud_bluetooth_enabled()
    );
    s.set_hud_bluetooth_enabled(true);
    assert!(s.hud_bluetooth_enabled());

    // Set non-default values across every getter/setter and round-trip through disk.
    s.set_dynamic_island_idle_mode(DynamicIslandIdleMode::Closed);
    s.set_dynamic_island_closed_display(DynamicIslandClosedDisplay::AiUsage);
    s.set_dynamic_island_hover_expand(true);
    s.set_dynamic_island_hover_delay_ms(350);
    s.set_dynamic_island_auto_close_secs(0);
    s.set_dynamic_island_follow_mouse(true);
    s.set_dynamic_island_scale(1.15);

    s.set_hud_duration_ms(2400);
    s.set_island_notifications_enabled(false);
    s.set_island_notifications_duration_ms(6000);
    s.set_island_notifications_respect_focus(false);
    s.set_island_notifications_muted_apps(vec![
        "Discord".to_owned(),
        "discord".to_owned(),
        "  Slack  ".to_owned(),
        String::new(),
    ]);

    s.set_shelf_max_items(24);
    s.set_shelf_confirm_clear(false);

    s.set_clipboard_history_enabled(true);
    s.set_clipboard_max_items(30);

    s.set_media_waveform_enabled(false);
    s.set_media_lyrics_enabled(true);
    s.set_media_lyrics_pill_enabled(false);

    s.set_privacy_indicators_enabled(false);
    s.set_quick_power_actions_enabled(false);
    s.set_island_toggle_hotkey("Ctrl+Alt+I".to_owned());

    s.set_wireless_multi_brand_enabled(false);
    s.set_wireless_disabled_vendors(vec![
        "Logitech".to_owned(),
        "logitech".to_owned(),
        "Razer".to_owned(),
    ]);

    assert!(s.validate().is_empty(), "{:?}", s.validate());
    save_to(&path, &s).unwrap();

    let reloaded = try_load_from(&path).unwrap();
    assert_eq!(
        reloaded.dynamic_island_idle_mode(),
        DynamicIslandIdleMode::Closed
    );
    assert_eq!(
        reloaded.dynamic_island_closed_display(),
        DynamicIslandClosedDisplay::AiUsage
    );
    assert!(reloaded.dynamic_island_hover_expand());
    assert_eq!(reloaded.dynamic_island_hover_delay_ms(), 350);
    assert_eq!(reloaded.dynamic_island_auto_close_secs(), 0);
    assert!(reloaded.dynamic_island_follow_mouse());
    assert!((reloaded.dynamic_island_scale() - 1.15).abs() < 1e-6);

    assert!(!reloaded.hud_volume_enabled());
    assert!(!reloaded.hud_brightness_enabled());
    assert!(!reloaded.hud_capslock_enabled());
    assert!(!reloaded.hud_keyboard_lang_enabled());
    assert!(!reloaded.hud_power_enabled());
    assert!(!reloaded.hud_network_enabled());
    assert!(reloaded.hud_bluetooth_enabled());
    assert_eq!(reloaded.hud_duration_ms(), 2400);
    assert!(reloaded.hud_bluetooth_enabled());

    assert!(!reloaded.island_notifications_enabled());
    assert_eq!(reloaded.island_notifications_duration_ms(), 6000);
    assert!(!reloaded.island_notifications_respect_focus());
    assert_eq!(
        reloaded.island_notifications_muted_apps(),
        vec!["Discord", "Slack"]
    );

    assert_eq!(reloaded.shelf_max_items(), 24);
    assert!(!reloaded.shelf_confirm_clear());

    assert!(reloaded.clipboard_history_enabled());
    assert_eq!(reloaded.clipboard_max_items(), 30);

    assert!(!reloaded.media_waveform_enabled());
    assert!(reloaded.media_lyrics_enabled());
    assert!(!reloaded.media_lyrics_pill_enabled());

    assert!(!reloaded.privacy_indicators_enabled());
    assert!(!reloaded.quick_power_actions_enabled());
    assert_eq!(reloaded.island_toggle_hotkey(), "Ctrl+Alt+I");

    assert!(!reloaded.wireless_multi_brand_enabled());
    assert_eq!(
        reloaded.wireless_disabled_vendors(),
        vec!["Logitech", "Razer"]
    );
    assert_eq!(
        reloaded.detect_hotkey_conflicts(),
        [] as [(std::string::String, std::string::String); 0]
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn crypto_settings_validate_watchlist_quote_refresh_and_period() {
    let mut settings = DockSettings::default();
    assert_eq!(settings.crypto_watchlist(), ["BTC", "ETH"]);
    assert_eq!(settings.crypto_quote(), "USD");
    assert_eq!(settings.crypto_refresh_minutes(), 5);
    assert_eq!(settings.crypto_period_hours(), 24);

    settings.set_crypto_watchlist(vec![
        " btc ".to_owned(),
        "eth".to_owned(),
        "BTC".to_owned(),
        "not-a-coin".to_owned(),
    ]);
    settings.set_crypto_quote(" eur ".to_owned());
    settings.set_crypto_refresh_minutes(1);
    settings.set_crypto_period_hours(168);
    assert_eq!(settings.crypto_watchlist(), ["BTC", "ETH"]);
    assert_eq!(settings.crypto_quote(), "EUR");
    assert_eq!(settings.crypto_refresh_minutes(), 5);
    assert_eq!(settings.crypto_period_hours(), 168);

    settings.set_crypto_watchlist(Vec::new());
    settings.set_crypto_quote("unsupported".to_owned());
    settings.set_crypto_refresh_minutes(1_000);
    settings.set_crypto_period_hours(48);
    assert_eq!(settings.crypto_watchlist(), ["BTC", "ETH"]);
    assert_eq!(settings.crypto_quote(), "USD");
    assert_eq!(settings.crypto_refresh_minutes(), 60);
    assert_eq!(settings.crypto_period_hours(), 24);
}

#[test]
fn crypto_pinned_symbol_honors_watchlist_without_reordering_and_round_trips_schema() {
    let mut settings = DockSettings::default();
    settings.set_crypto_watchlist(vec!["BTC".to_owned(), "ETH".to_owned(), "SOL".to_owned()]);
    assert_eq!(
        settings.crypto_symbol_for_widget("crypto").as_deref(),
        Some("BTC")
    );

    settings.set_crypto_pinned(" sol ");
    assert_eq!(settings.crypto_pinned_symbol().as_deref(), Some("SOL"));
    assert_eq!(
        settings.crypto_symbol_for_widget("crypto").as_deref(),
        Some("SOL")
    );
    // Watchlist order must stay untouched so the snapshot cache remains valid.
    assert_eq!(settings.crypto_watchlist(), ["BTC", "ETH", "SOL"]);
    assert_eq!(
        settings.crypto_symbol_for_widget("crypto:ETH").as_deref(),
        Some("ETH")
    );

    // Serde round-trip via PascalCase `CryptoPinnedSymbol`.
    let serialized = serde_json::to_string(&settings).expect("serialize crypto pin");
    assert!(
        serialized.contains("\"CryptoPinnedSymbol\":\"SOL\""),
        "expected CryptoPinnedSymbol in JSON: {serialized}"
    );
    let round_tripped: DockSettings =
        serde_json::from_str(&serialized).expect("deserialize crypto pin");
    assert_eq!(round_tripped.crypto_pinned_symbol().as_deref(), Some("SOL"));
    assert_eq!(
        round_tripped.crypto_symbol_for_widget("crypto").as_deref(),
        Some("SOL")
    );

    // Schema normalization adopts snake_case variants onto `CryptoPinnedSymbol` and drops `extra`.
    let legacy_json = normalize_legacy_json(r#"{"crypto_pinned_symbol":"eth"}"#);
    let mut migrated: DockSettings =
        serde_json::from_str(&legacy_json).expect("deserialize migrated crypto pin");
    migrated.migrate_legacy();
    assert_eq!(migrated.crypto_pinned_symbol().as_deref(), Some("ETH"));
    assert!(!migrated.extra.contains_key("crypto_pinned_symbol"));

    // Removing the pinned symbol from watchlist falls back to the first watchlist entry.
    settings.set_crypto_watchlist(vec!["BTC".to_owned(), "ETH".to_owned()]);
    assert_eq!(
        settings.crypto_symbol_for_widget("crypto").as_deref(),
        Some("BTC")
    );

    // Clearing the pin also falls back to the first watchlist entry.
    settings.set_crypto_pinned("ETH");
    assert_eq!(
        settings.crypto_symbol_for_widget("crypto").as_deref(),
        Some("ETH")
    );
    settings.set_crypto_pinned("");
    assert_eq!(settings.crypto_pinned_symbol(), None);
    assert_eq!(
        settings.crypto_symbol_for_widget("crypto").as_deref(),
        Some("BTC")
    );
}

#[test]
fn stock_market_settings_normalize_values_and_track_credential_changes() {
    let mut settings = DockSettings::default();
    assert_eq!(settings.stock_market_symbol(), "MSFT");
    assert_eq!(settings.stock_market_exchange(), "NASDAQ");
    assert_eq!(settings.stock_market_refresh_minutes(), 15);
    assert_eq!(settings.stock_market_period(), StockMarketPeriod::Day);
    assert_eq!(settings.stock_market_credential_revision(), 0);

    settings.set_stock_market_symbol(" brk.b ".to_owned());
    settings.set_stock_market_exchange("nyse arca".to_owned());
    settings.set_stock_market_refresh_minutes(30);
    settings.set_stock_market_period(StockMarketPeriod::Year);
    settings.mark_stock_market_credentials_changed();
    assert_eq!(settings.stock_market_symbol(), "BRK.B");
    assert_eq!(settings.stock_market_exchange(), "NYSE ARCA");
    assert_eq!(settings.stock_market_refresh_minutes(), 30);
    assert_eq!(settings.stock_market_period(), StockMarketPeriod::Year);
    assert_eq!(settings.stock_market_credential_revision(), 1);

    settings.set_stock_market_symbol("BRK/B".to_owned());
    settings.set_stock_market_exchange("OTC".to_owned());
    settings.set_stock_market_refresh_minutes(1);
    assert_eq!(settings.stock_market_symbol(), "BRK.B");
    assert_eq!(settings.stock_market_exchange(), "NASDAQ");
    assert_eq!(settings.stock_market_refresh_minutes(), 15);
}

#[test]
fn git_status_settings_normalize_refresh_and_keep_local_repository_path() {
    let mut settings = DockSettings::default();
    assert_eq!(settings.git_status_repo_path(), "");
    assert_eq!(settings.git_status_refresh_seconds(), 30);
    assert!(settings.git_status_show_branch());
    assert!(settings.git_status_show_changes());

    settings.set_git_status_repo_path(" C:\\repos\\OpenTaskbar ".to_owned());
    settings.set_git_status_refresh_seconds(120);
    settings.set_git_status_show_branch(false);
    settings.set_git_status_show_changes(false);
    assert_eq!(settings.git_status_repo_path(), "C:\\repos\\OpenTaskbar");
    assert_eq!(settings.git_status_refresh_seconds(), 120);
    assert!(!settings.git_status_show_branch());
    assert!(!settings.git_status_show_changes());

    settings.set_git_status_refresh_seconds(1);
    assert_eq!(settings.git_status_refresh_seconds(), 15);

    // Extra repositories: trimmed, deduped (case-insensitively), the primary
    // excluded, and the total (primary + extras) capped at four.
    assert_eq!(
        settings.git_status_extra_repo_paths(),
        [] as [std::string::String; 0]
    );
    assert_eq!(settings.git_status_instance_ids(), ["gitstatus"]);
    settings.set_git_status_extra_repo_paths(vec![
        " D:\\repos\\other ".to_owned(),
        "d:\\repos\\OTHER".to_owned(),
        "C:\\repos\\OpenTaskbar".to_owned(),
        " D:\\repos\\third ".to_owned(),
        " D:\\repos\\fourth ".to_owned(),
        " D:\\repos\\fifth ".to_owned(),
    ]);
    assert_eq!(
        settings.git_status_extra_repo_paths(),
        ["D:\\repos\\other", "D:\\repos\\third", "D:\\repos\\fourth"]
    );
    assert_eq!(
        settings.git_status_instance_ids(),
        ["gitstatus", "gitstatus:1", "gitstatus:2", "gitstatus:3"]
    );
    assert_eq!(parse_git_status_instance_id("gitstatus:2"), Some(2));
    assert_eq!(parse_git_status_instance_id("gitstatus"), None);
    assert_eq!(parse_git_status_instance_id("gitstatus:0"), None);
    assert_eq!(parse_git_status_instance_id("gitstatus:x"), None);
    assert!(settings.remove_git_status_instance("gitstatus:2"));
    assert_eq!(
        settings.git_status_extra_repo_paths(),
        ["D:\\repos\\other", "D:\\repos\\fourth"]
    );
    assert!(!settings.remove_git_status_instance("gitstatus"));
    assert!(!settings.remove_git_status_instance("gitstatus:9"));
}

#[test]
fn repository_input_accepts_clone_addresses_and_preserves_case() {
    for prefix in [
        "",
        "https://github.com/",
        "HTTP://GITHUB.COM/",
        "github.com/",
        "Www.GitHub.com/",
        "https://www.github.com/",
        "git@GitHub.com:",
    ] {
        for suffix in ["", "/", ".git", ".git/"] {
            let input = format!(" {prefix}Owner/Repo_1.2{suffix} ");
            assert_eq!(
                normalized_github_repository(&input).as_deref(),
                Some("Owner/Repo_1.2"),
                "{input}"
            );
        }
    }
}

#[test]
fn repository_input_rejects_invalid_paths_and_hosts() {
    for input in [
        "",
        "owner",
        "/repo",
        "owner/",
        "owner/.git",
        "../repo",
        "owner/..",
        "owner/repo+filter",
        "owner/repo//",
        "owner/repo/issues",
        "owner/repo?x",
        "owner/repo#x",
        "https://example.org/owner/repo",
        "github.com.example.org/owner/repo",
        "git@example.org:owner/repo",
        "https://github.com/owner/repo/pulls",
        "github.com/owner/repo.git?x",
        "github.com/owner",
        "https://github.com//owner/repo",
        "https://github.com/owner/repo#readme",
        "a/b c",
        "a/b%20c",
    ] {
        assert_eq!(normalized_github_repository(input), None, "{input}");
    }
    let max = format!("{}/{}", "a".repeat(39), "b".repeat(100));
    assert_eq!(
        normalized_github_repository(&format!("https://github.com/{max}.git/")),
        Some(max.clone())
    );
    assert_eq!(normalized_github_repository(&format!("a{max}")), None);
    assert_eq!(normalized_github_repository(&format!("{max}b")), None);
}

#[test]
fn github_activity_settings_validate_repository_and_track_credentials() {
    let mut settings = DockSettings::default();
    assert_eq!(settings.github_activity_repository(), "");
    assert_eq!(settings.github_activity_refresh_minutes(), 5);
    assert!(settings.github_activity_review_alerts());
    assert_eq!(settings.github_activity_credential_revision(), 0);

    settings.set_github_activity_repository(" alztrk/OpenTaskbar ".to_owned());
    settings.set_github_activity_refresh_minutes(15);
    settings.set_github_activity_review_alerts(false);
    settings.mark_github_activity_credentials_changed();
    assert_eq!(settings.github_activity_repository(), "alztrk/OpenTaskbar");
    assert_eq!(settings.github_activity_refresh_minutes(), 15);
    assert!(!settings.github_activity_review_alerts());
    assert_eq!(settings.github_activity_credential_revision(), 1);

    settings.set_github_activity_repository("owner/../repo?state=all".to_owned());
    settings.set_github_activity_refresh_minutes(1);
    assert_eq!(settings.github_activity_repository(), "alztrk/OpenTaskbar");
    assert_eq!(settings.github_activity_refresh_minutes(), 5);
    assert!(normalized_github_repository("owner/repo+filter").is_none());

    // Extra usernames: GitHub login validation, deduped, capped at three
    // extras (four instances in total including the primary account chip).
    assert_eq!(
        settings.github_activity_extra_usernames(),
        [] as [std::string::String; 0]
    );
    assert_eq!(settings.github_activity_instance_ids(), ["githubactivity"]);
    assert_eq!(
        normalized_github_username(" @Octo-Cat "),
        Some("Octo-Cat".to_owned())
    );
    assert_eq!(normalized_github_username("-octocat"), None);
    assert_eq!(normalized_github_username("octocat-"), None);
    assert_eq!(normalized_github_username("octo cat"), None);
    assert_eq!(normalized_github_username("owner/repo"), None);
    assert_eq!(normalized_github_username(&"a".repeat(40)), None);
    settings.set_github_activity_extra_usernames(vec![
        "octocat".to_owned(),
        "OCTOCAT".to_owned(),
        "-bad".to_owned(),
        "hubber".to_owned(),
        "mona".to_owned(),
        "extra".to_owned(),
    ]);
    assert_eq!(
        settings.github_activity_extra_usernames(),
        ["octocat", "hubber", "mona"]
    );
    assert_eq!(
        settings.github_activity_instance_ids(),
        [
            "githubactivity",
            "githubactivity:1",
            "githubactivity:2",
            "githubactivity:3"
        ]
    );
    assert_eq!(
        parse_github_activity_instance_id("githubactivity:1"),
        Some(1)
    );
    assert_eq!(parse_github_activity_instance_id("githubactivity:0"), None);
    assert!(settings.remove_github_activity_instance("githubactivity:1"));
    assert_eq!(
        settings.github_activity_extra_usernames(),
        ["hubber", "mona"]
    );
    assert!(!settings.remove_github_activity_instance("githubactivity"));
}

#[test]
fn detect_hotkey_conflicts_catches_collisions_across_all_three_slots() {
    let mut settings = DockSettings::default();
    assert_eq!(
        settings.detect_hotkey_conflicts(),
        [] as [(std::string::String, std::string::String); 0]
    );

    // Collide IslandToggleHotkey with LauncherHotkey (Alt+Space).
    settings.set_island_toggle_hotkey("alt + space".to_owned());
    let conflicts = settings.detect_hotkey_conflicts();
    assert_eq!(
        conflicts,
        vec![("LauncherHotkey".to_owned(), "IslandToggleHotkey".to_owned())]
    );
    assert!(
        settings
            .extra_hotkey_binding("IslandToggleHotkey")
            .is_some(),
        "valid extra hotkey must resolve"
    );

    // Colliding with DockHotkey (Ctrl+Alt+D) reports that pair instead.
    settings.set_island_toggle_hotkey("Ctrl+Alt+D".to_owned());
    assert_eq!(
        settings.detect_hotkey_conflicts(),
        vec![("DockHotkey".to_owned(), "IslandToggleHotkey".to_owned())]
    );

    // Disabled / empty extra hotkeys never conflict or fail validation.
    settings.set_island_toggle_hotkey("Disabled".to_owned());
    assert_eq!(
        settings.detect_hotkey_conflicts(),
        [] as [(std::string::String, std::string::String); 0]
    );
    assert!(
        settings
            .extra_hotkey_binding("IslandToggleHotkey")
            .is_none()
    );
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());

    settings.set_island_toggle_hotkey("Esc".to_owned());
    assert_eq!(settings.detect_hotkey_conflicts().len(), 0);
    settings.set_island_toggle_hotkey("Backspace".to_owned());
    assert_eq!(settings.detect_hotkey_conflicts().len(), 0);
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());

    // Invalid non-empty extra hotkeys are rejected by validate().
    settings.set_island_toggle_hotkey("not a hotkey".to_owned());
    let errors = settings.validate();
    assert!(errors.contains(&"IslandToggleHotkeyInvalid"), "{errors:?}");
}

#[test]
fn fresh_install_defaults_require_taskbar_replacement_consent() {
    let dir = temp_dir("cfg-consent-fresh");
    let loaded = load_with_recovery(&dir.join("settings.json"));
    assert!(loaded.unreadable.is_none());
    assert!(!loaded.settings.taskbar_replacement_consented);
    assert!(loaded.settings.replace_windows_taskbar);
    assert!(loaded.settings.taskbar_replacement_consent_required());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn existing_settings_without_consent_key_require_explicit_consent() {
    let dir = temp_dir("cfg-consent-upgrade");
    let path = dir.join("settings.json");
    fs::write(&path, r#"{ "Position": "Left" }"#).unwrap();
    let loaded = load_from(&path);
    assert!(!loaded.taskbar_replacement_consented);
    assert!(loaded.replace_windows_taskbar);
    assert!(loaded.taskbar_replacement_consent_required());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn rejected_settings_file_does_not_prove_taskbar_replacement_consent() {
    let settings = DockSettings::default();
    assert!(settings.taskbar_replacement_consent_required());
}

#[test]
fn taskbar_replacement_answer_round_trips_and_stops_prompting() {
    let dir = temp_dir("cfg-consent-answer");
    let path = dir.join("settings.json");
    for accepted in [true, false] {
        let mut settings = DockSettings::default();
        settings.record_taskbar_replacement_answer(accepted);
        save_to(&path, &settings).unwrap();
        let loaded = load_from(&path);
        assert!(loaded.taskbar_replacement_consented);
        assert_eq!(loaded.replace_windows_taskbar, accepted);
        assert!(!loaded.taskbar_replacement_consent_required());
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn weather_place_is_optional_and_invalid_coordinates_are_dropped_on_load() {
    let place = |latitude: f64, longitude: f64| WeatherPlace {
        name: "Kadıköy".to_owned(),
        latitude,
        longitude,
    };
    assert!(place(40.99, 29.02).is_valid());
    assert!(!place(91.0, 29.02).is_valid());
    assert!(!place(40.99, f64::NAN).is_valid());
    assert!(
        !WeatherPlace {
            name: "  ".to_owned(),
            ..place(40.99, 29.02)
        }
        .is_valid()
    );

    // Older settings files have no place; the default writes none either.
    assert_eq!(DockSettings::default().weather_place, None);
    let json = serde_json::to_string(&DockSettings::default()).unwrap();
    assert!(!json.contains("WeatherPlace"), "{json}");

    let dir = temp_dir("weather-place");
    let path = dir.join("settings.json");
    let mut settings = DockSettings {
        weather_city: "İstanbul, Turkey".to_owned(),
        weather_place: Some(place(40.99, 29.02)),
        ..DockSettings::default()
    };
    fs::write(&path, serde_json::to_string(&settings).unwrap()).unwrap();
    assert_eq!(
        try_load_from(&path).unwrap().weather_place,
        Some(place(40.99, 29.02))
    );
    settings.weather_place = Some(place(140.0, 29.02));
    fs::write(&path, serde_json::to_string(&settings).unwrap()).unwrap();
    assert_eq!(try_load_from(&path).unwrap().weather_place, None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn currency_instance_ids_parse_and_format() {
    assert_eq!(currency_instance_id("usd", " try "), "currency:USD-TRY");
    assert_eq!(
        parse_currency_instance_id("currency:USD-TRY"),
        Some(("USD".to_owned(), "TRY".to_owned()))
    );
    assert_eq!(
        parse_currency_instance_id(" Currency:eur-gbp "),
        Some(("EUR".to_owned(), "GBP".to_owned()))
    );
    for invalid in [
        "currency",
        "currency:",
        "currency:USD",
        "currency:USD-USD",
        "currency:USDT-TRY",
        "currency:U$D-TRY",
        "currency:USD-TRY-EUR",
        "crypto:USD-TRY",
        "custom:USD-TRY",
    ] {
        assert_eq!(parse_currency_instance_id(invalid), None, "{invalid}");
    }
    // Instance IDs stay distinct dock-order tokens instead of collapsing onto `Currency`
    // (two `Currency` entries would trip the duplicate check and reset the file).
    assert_eq!(
        canonical_widget_setting_id("currency:EUR-TRY"),
        "currency:EUR-TRY"
    );
    assert_eq!(
        canonicalize_widget_token("widget:currency:EUR-TRY"),
        "widget:currency:EUR-TRY"
    );
    assert!(!is_supported_widget_id("currency:EUR-TRY"));
}

#[test]
fn currency_pairs_are_independent_deduplicated_and_capped() {
    let mut s = DockSettings::default();
    assert_eq!(s.currency_pairs(), [("USD".to_owned(), "TRY".to_owned())]);
    assert_eq!(s.currency_instance_ids(), ["currency"]);

    let pair = |base: &str, quote: &str| (base.to_owned(), quote.to_owned());
    s.set_currency_extra_pairs(&[
        pair("eur", "try"),
        pair("USD", "TRY"), // equal to the primary pair
        pair("EUR", "TRY"), // duplicate
        pair("GBP", "GBP"), // self-pair
        pair("GBP", "TRY"),
    ]);
    assert_eq!(
        s.currency_instance_ids(),
        ["currency", "currency:EUR-TRY", "currency:GBP-TRY"]
    );
    assert_eq!(
        s.currency_pair_for_widget("Currency"),
        Some(pair("USD", "TRY"))
    );
    assert_eq!(
        s.currency_pair_for_widget("currency:EUR-TRY"),
        Some(pair("EUR", "TRY"))
    );
    assert_eq!(
        s.currency_pair_for_widget("currency:GBP-TRY"),
        Some(pair("GBP", "TRY"))
    );
    // Changing the primary pair leaves the additional pairs alone.
    s.set_currency_base("JPY".to_owned());
    assert_eq!(
        s.currency_pair_for_widget("currency"),
        Some(pair("JPY", "TRY"))
    );
    assert_eq!(s.currency_extra_pairs().len(), 2);

    assert!(s.remove_currency_instance("currency:EUR-TRY"));
    assert!(!s.remove_currency_instance("currency:EUR-TRY"));
    assert!(!s.remove_currency_instance("currency"));
    assert_eq!(s.currency_instance_ids(), ["currency", "currency:GBP-TRY"]);

    let many: Vec<_> = ["EUR", "GBP", "CHF", "JPY", "CAD", "AUD", "SEK", "NOK"]
        .iter()
        .map(|base| pair(base, "TRY"))
        .collect();
    s.set_currency_extra_pairs(&many);
    assert_eq!(s.currency_pairs().len(), MAX_CURRENCY_PAIRS);

    s.set_currency_extra_pairs(&[]);
    assert!(!s.extra.contains_key("CurrencyExtraPairs"));
    assert_eq!(s.currency_instance_ids(), ["currency"]);
}

#[test]
fn multi_instance_widget_order_tokens_keep_the_instance_id() {
    let pairs = [
        ("widget:worldclock@tokyo", "widget:WorldClock@tokyo"),
        ("widget:worldclock@london", "widget:WorldClock@london"),
        ("widget:weather@london", "widget:Weather@london"),
        ("widget:weather@tokyo", "widget:Weather@tokyo"),
        ("widget:prayer@istanbul", "widget:Prayer@istanbul"),
        ("widget:prayer@ankara", "widget:Prayer@ankara"),
    ];
    for (input, expected) in pairs {
        assert_eq!(canonicalize_widget_token(input), expected);
    }

    let mut settings = DockSettings {
        dock_item_order: pairs.iter().map(|(input, _)| (*input).to_owned()).collect(),
        ..DockSettings::default()
    };
    settings.canonicalize_widget_keys();
    assert_eq!(
        settings.dock_item_order,
        pairs.map(|(_, expected)| expected)
    );
}

#[test]
fn legacy_single_currency_file_opens_as_one_instance_and_keeps_its_keys() {
    let dir = temp_dir("cfg-currency-legacy");
    let path = dir.join("settings.json");
    // A file written before multi-pair support: the `Currency` widget plus the
    // single-pair extras.
    let raw = r#"{
            "EnabledWidgets": ["Clock", "Currency"],
            "InstalledWidgets": ["Clock", "Currency"],
            "DockItemOrder": ["widget:Currency", "widget:Clock"],
            "CurrencyBase": "EUR",
            "CurrencyQuote": "TRY",
            "CurrencyRefreshMinutes": 60,
            "CurrencyShowChange": false
        }"#;
    fs::write(&path, raw).unwrap();

    let mut loaded = load_from(&path);
    assert!(loaded.is_widget_enabled("Currency"));
    assert_eq!(
        loaded.currency_pairs(),
        [("EUR".to_owned(), "TRY".to_owned())]
    );
    assert_eq!(loaded.currency_instance_ids(), ["currency"]);
    assert_eq!(loaded.currency_refresh_minutes(), 60);
    assert!(!loaded.currency_show_change());

    // Adding a pair keeps the legacy keys as the primary pair and survives a round trip.
    loaded.set_currency_extra_pairs(&[("USD".to_owned(), "TRY".to_owned())]);
    loaded
        .dock_item_order
        .push("widget:currency:USD-TRY".to_owned());
    save_to(&path, &loaded).unwrap();
    let reloaded = load_from(&path);
    assert_eq!(
        reloaded.extra.get("CurrencyBase").and_then(Value::as_str),
        Some("EUR")
    );
    assert_eq!(
        reloaded.extra.get("CurrencyQuote").and_then(Value::as_str),
        Some("TRY")
    );
    assert_eq!(
        reloaded.currency_instance_ids(),
        ["currency", "currency:USD-TRY"]
    );
    assert!(
        reloaded
            .dock_item_order
            .iter()
            .any(|token| token == "widget:currency:USD-TRY")
    );
    assert!(reloaded.is_widget_enabled("Currency"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn period_progress_chip_mode_keys_round_trip_and_sanitize() {
    let dir = temp_dir("cfg-period-progress-modes");
    let path = dir.join("settings.json");

    // Defaults to "both" for all four period progress widgets.
    let mut s = DockSettings::default();
    for id in [
        "dayprogress",
        "weekprogress",
        "monthprogress",
        "yearprogress",
    ] {
        assert_eq!(
            s.period_progress_chip_mode(id),
            PeriodProgressChipMode::Both
        );
    }

    // Typed round-trip through JSON with all valid modes.
    s.set_period_progress_chip_mode("dayprogress", PeriodProgressChipMode::Bar);
    s.set_period_progress_chip_mode("weekprogress", PeriodProgressChipMode::Percent);
    s.set_period_progress_chip_mode("monthprogress", PeriodProgressChipMode::Both);
    s.set_period_progress_chip_mode("yearprogress", PeriodProgressChipMode::Bar);
    save_to(&path, &s).unwrap();
    let reloaded = try_load_from(&path).unwrap();
    assert_eq!(reloaded.day_progress_chip_mode, "bar");
    assert_eq!(reloaded.week_progress_chip_mode, "percent");
    assert_eq!(reloaded.month_progress_chip_mode, "both");
    assert_eq!(reloaded.year_progress_chip_mode, "bar");
    assert_eq!(
        reloaded.period_progress_chip_mode("dayprogress"),
        PeriodProgressChipMode::Bar
    );
    assert_eq!(
        reloaded.period_progress_chip_mode("weekprogress"),
        PeriodProgressChipMode::Percent
    );
    assert_eq!(
        reloaded.period_progress_chip_mode("monthprogress"),
        PeriodProgressChipMode::Both
    );
    assert_eq!(
        reloaded.period_progress_chip_mode("yearprogress"),
        PeriodProgressChipMode::Bar
    );

    // Invalid values sanitize to "both"; legacy snake_case / mixed-case variants adopt cleanly.
    let messy = r#"{
        "DayProgressChipMode": "  PERCENT ",
        "week_progress_chip_mode": "Bar",
        "MonthProgressChipMode": "unknown_mode",
        "year_progress_chip_mode": "invalid"
    }"#;
    fs::write(&path, messy).unwrap();
    let sanitized = try_load_from(&path).unwrap();
    assert_eq!(sanitized.day_progress_chip_mode, "percent");
    assert_eq!(sanitized.week_progress_chip_mode, "bar");
    assert_eq!(sanitized.month_progress_chip_mode, "both");
    assert_eq!(sanitized.year_progress_chip_mode, "both");
    assert!(!sanitized.extra.contains_key("week_progress_chip_mode"));
    assert!(!sanitized.extra.contains_key("year_progress_chip_mode"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn monitor_profiles_override_only_the_selected_snapshot() {
    let mut settings = DockSettings::default();
    let original = settings.clone();
    settings.monitor_dock_profiles.insert(
        "monitor-b".into(),
        MonitorDockProfile {
            mode: MonitorDockMode::WidgetsOnly,
            opacity: Some(4.0),
            apps: Some(SecondaryAppScope::CurrentMonitorOnly),
            widgets: Some(vec!["Clock".into()]),
            ..MonitorDockProfile::default()
        },
    );
    let mut scoped = settings.clone();
    scoped.apply_monitor_dock_profile("MONITOR-B");
    assert!(!scoped.mirror_main_dock);
    assert!(!scoped.show_start_button);
    assert_eq!(scoped.dock_opacity, 1.0);
    assert_eq!(scoped.secondary_apps, SecondaryAppScope::CurrentMonitorOnly);
    assert!(scoped.is_widget_enabled("Clock"));
    assert_eq!(settings.dock_opacity, original.dock_opacity);
    let mut unrelated = settings.clone();
    unrelated.apply_monitor_dock_profile("monitor-c");
    assert_eq!(unrelated, settings);
}

#[test]
fn unknown_monitor_mode_and_missing_profiles_keep_legacy_settings() {
    let settings: DockSettings = serde_json::from_str(
        r#"{"ShowOnAllMonitors":false,"MonitorDockProfiles":{"screen":{"Mode":"FutureMode"}}}"#,
    )
    .unwrap();
    assert_eq!(
        settings.monitor_dock_profile("screen").unwrap().mode,
        MonitorDockMode::Inherit
    );
    let mut scoped = settings.clone();
    scoped.apply_monitor_dock_profile("screen");
    assert_eq!(scoped, settings);
}

#[test]
fn monitor_layout_overrides_are_scoped_and_invalid_sizes_inherit() {
    let mut settings = DockSettings::default();
    let original = settings.clone();
    let profile = settings.monitor_dock_profile_mut("screen-b");
    profile.mode = MonitorDockMode::FullDock;
    profile.shell_style = Some(DockShellStyle::Bare);
    profile.auto_hide = Some(AutoHideMode::Always);
    profile.width_mode = Some(DockWidthMode::Pixels);
    profile.width_pixels = Some(900);
    profile.width_percent = Some(101);
    profile.height_mode = Some(DockHeightMode::Percent);
    profile.height_pixels = Some(-1);
    profile.height_percent = Some(12);
    let restored: DockSettings =
        serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
    let mut scoped = restored.clone();
    scoped.apply_monitor_dock_profile("SCREEN-B");
    assert_eq!(scoped.dock_shell_style, DockShellStyle::Bare);
    assert_eq!(scoped.auto_hide, AutoHideMode::Always);
    assert_eq!(scoped.dock_width_mode, DockWidthMode::Pixels);
    assert_eq!(scoped.dock_width_pixels, 900);
    assert_eq!(scoped.dock_width_percent, original.dock_width_percent);
    assert_eq!(scoped.dock_height_pixels, original.dock_height_pixels);
    assert_eq!(scoped.dock_height_mode, DockHeightMode::Percent);
    assert_eq!(scoped.dock_height_percent, 12);
    assert_eq!(restored, settings);
}

#[test]
fn overflow_targets_respect_explicit_modes_and_legacy_settings() {
    let mut settings = DockSettings {
        show_on_all_monitors: false,
        ..DockSettings::default()
    };
    assert!(!settings.monitor_accepts_widget_overflow("screen"));
    for (mode, accepts) in [
        (MonitorDockMode::Disabled, false),
        (MonitorDockMode::LightStrip, false),
        (MonitorDockMode::FullDock, true),
        (MonitorDockMode::WidgetsOnly, true),
        (MonitorDockMode::MirrorMain, true),
        (MonitorDockMode::Inherit, false),
    ] {
        settings.monitor_dock_profile_mut("screen").mode = mode;
        assert_eq!(settings.monitor_accepts_widget_overflow("SCREEN"), accepts);
    }
    settings.show_on_all_monitors = true;
    settings.mirror_main_dock = false;
    settings
        .extra
        .insert("secondary_light_strip".into(), serde_json::json!(true));
    assert!(!settings.monitor_accepts_widget_overflow("screen"));
    settings.mirror_main_dock = true;
    assert!(settings.monitor_accepts_widget_overflow("screen"));
    settings.mirror_main_dock = false;
    settings
        .extra
        .insert("secondary_light_strip".into(), serde_json::json!(false));
    assert!(settings.monitor_accepts_widget_overflow("screen"));
}

#[test]
fn net_speed_settings_default_round_trip_and_fallback() {
    let defaults = DockSettings::default();
    assert_eq!(defaults.net_speed_appearance, NetSpeedAppearance::Original);
    assert!(defaults.net_speed_appearance.is_original());
    assert_eq!(defaults.net_speed_unit, NetSpeedUnit::Bytes);
    assert_eq!(defaults.net_speed_poll_seconds, 1);
    assert_eq!(defaults.net_speed_poll_interval_seconds(), 1);
    assert!(defaults.net_speed_show_icon);
    assert!(defaults.net_speed_show_decimals);

    for appearance in NetSpeedAppearance::ALL {
        assert_eq!(appearance.resolved(), appearance);
        assert_eq!(
            NetSpeedAppearance::parse(appearance.as_str()),
            Some(appearance)
        );
        assert_ne!(appearance.label_key(), "");
        assert_ne!(appearance.desc_key(), "");
    }
    assert_eq!(
        NetSpeedAppearance::Unknown.resolved(),
        NetSpeedAppearance::Original
    );
    assert_eq!(NetSpeedUnit::Unknown.resolved(), NetSpeedUnit::Bytes);

    let mut settings = DockSettings {
        net_speed_appearance: NetSpeedAppearance::DirectionBars,
        net_speed_unit: NetSpeedUnit::Bits,
        net_speed_poll_seconds: 5,
        net_speed_show_icon: false,
        net_speed_show_decimals: false,
        ..DockSettings::default()
    };
    assert_eq!(settings.net_speed_poll_interval_seconds(), 5);
    let raw = serde_json::to_string(&settings).unwrap();
    let restored: DockSettings = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        restored.net_speed_appearance,
        NetSpeedAppearance::DirectionBars
    );
    assert_eq!(restored.net_speed_unit, NetSpeedUnit::Bits);
    assert_eq!(restored.net_speed_poll_seconds, 5);
    assert!(!restored.net_speed_show_icon);
    assert!(!restored.net_speed_show_decimals);

    // Unknown and alias spellings deserialize safely without breaking older/newer configs.
    let from_alias: DockSettings = serde_json::from_str(
        r#"{"NetSpeedAppearance":"direction-bars","NetSpeedUnit":"bits","NetSpeedPollSeconds":3}"#,
    )
    .unwrap();
    assert_eq!(
        from_alias.net_speed_appearance,
        NetSpeedAppearance::DirectionBars
    );
    assert_eq!(from_alias.net_speed_unit, NetSpeedUnit::Bits);
    assert_eq!(from_alias.net_speed_poll_interval_seconds(), 3);

    let from_unknown: DockSettings = serde_json::from_str(
        r#"{"NetSpeedAppearance":"future-mode","NetSpeedUnit":"future-unit","NetSpeedPollSeconds":0}"#,
    )
    .unwrap();
    assert_eq!(
        from_unknown.net_speed_appearance.resolved(),
        NetSpeedAppearance::Original
    );
    assert_eq!(from_unknown.net_speed_unit.resolved(), NetSpeedUnit::Bytes);
    assert_eq!(from_unknown.net_speed_poll_interval_seconds(), 1);

    settings.net_speed_poll_seconds = 99;
    assert_eq!(settings.net_speed_poll_interval_seconds(), 5);
    settings.net_speed_poll_seconds = 4;
    assert_eq!(settings.net_speed_poll_interval_seconds(), 5);
    settings.net_speed_poll_seconds = -3;
    assert_eq!(settings.net_speed_poll_interval_seconds(), 1);
}

#[test]
fn opencode_settings_roundtrip_defaults_aliases_and_validation() {
    let defaults = DockSettings::default();
    assert_eq!(defaults.opencode_appearance, OpenCodeAppearance::Bars);
    assert_eq!(defaults.opencode_focus_period, OpenCodeFocusPeriod::Highest);
    assert_eq!(defaults.opencode_warning_threshold, 75);
    assert!(defaults.opencode_show_reset);
    assert!(!defaults.opencode_compact);
    assert_eq!(defaults.validate().len(), 0);

    for appearance in OpenCodeAppearance::ALL {
        assert_eq!(
            OpenCodeAppearance::parse(appearance.as_str()),
            Some(appearance)
        );
    }
    for period in OpenCodeFocusPeriod::ALL {
        assert_eq!(OpenCodeFocusPeriod::parse(period.as_str()), Some(period));
    }

    let raw = r#"{
        "OpenCodeAppearance": "filled-capsule",
        "OpenCodeFocusPeriod": "30d",
        "OpenCodeWarningThreshold": 80,
        "OpenCodeShowReset": false,
        "OpenCodeCompact": true
    }"#;
    let parsed: DockSettings = serde_json::from_str(raw).expect("parse opencode settings");
    assert_eq!(parsed.opencode_appearance, OpenCodeAppearance::Capsules);
    assert_eq!(parsed.opencode_focus_period, OpenCodeFocusPeriod::Monthly);
    assert_eq!(parsed.opencode_warning_threshold, 80);
    assert!(!parsed.opencode_show_reset);
    assert!(parsed.opencode_compact);
    assert_eq!(parsed.validate().len(), 0);

    let serialized = serde_json::to_string(&parsed).expect("serialize opencode settings");
    let restored: DockSettings =
        serde_json::from_str(&serialized).expect("re-parse opencode settings");
    assert_eq!(restored, parsed);

    let unknown_raw = r#"{
        "OpenCodeAppearance": "future-style",
        "OpenCodeFocusPeriod": "future-period",
        "OpenCodeWarningThreshold": 55
    }"#;
    let unknown: DockSettings = serde_json::from_str(unknown_raw).expect("parse unknown");
    assert_eq!(
        unknown.opencode_appearance.resolved(),
        OpenCodeAppearance::Bars
    );
    assert_eq!(
        unknown.opencode_focus_period.resolved(),
        OpenCodeFocusPeriod::Highest
    );
    assert!(
        unknown
            .validate()
            .contains(&"OpenCodeWarningThresholdInvalid")
    );
}

#[test]
fn screen_time_widget_settings_preserve_defaults_clamp_and_round_trip() {
    let mut settings = DockSettings::default();
    assert_eq!(
        settings.screen_time_chip_style(),
        ScreenTimeChipStyle::AppStack
    );
    assert_eq!(
        settings.screen_time_duration_format(),
        ScreenTimeDurationFormat::Short
    );
    assert_eq!(
        settings.screen_time_daily_goal_secs(),
        DockSettings::SCREEN_TIME_DAILY_GOAL_DEFAULT_SECS
    );
    assert!(settings.screen_time_tracking_enabled());

    assert_eq!(ScreenTimeChipStyle::ALL.len(), 7);
    assert_eq!(ScreenTimeChipStyle::ALL[0], ScreenTimeChipStyle::AppStack);
    assert_eq!(ScreenTimeChipStyle::ALL[6], ScreenTimeChipStyle::IconsOnly);
    for style in ScreenTimeChipStyle::ALL {
        assert_eq!(ScreenTimeChipStyle::parse(style.as_str()), Some(style));
    }
    assert_eq!(
        ScreenTimeChipStyle::parse("icons_only"),
        Some(ScreenTimeChipStyle::IconsOnly)
    );
    assert_eq!(
        ScreenTimeChipStyle::parse("IconsOnly"),
        Some(ScreenTimeChipStyle::IconsOnly)
    );
    assert_eq!(
        ScreenTimeChipStyle::from_str_sanitized("unknown-style"),
        ScreenTimeChipStyle::AppStack
    );
    assert_eq!(
        ScreenTimeDurationFormat::from_str_sanitized("bogus"),
        ScreenTimeDurationFormat::Short
    );

    settings.set_screen_time_chip_style(ScreenTimeChipStyle::FocusCapsule);
    settings.set_screen_time_duration_format(ScreenTimeDurationFormat::Decimal);
    settings.set_screen_time_daily_goal_secs(120);
    assert_eq!(
        settings.screen_time_daily_goal_secs(),
        DockSettings::SCREEN_TIME_DAILY_GOAL_MIN_SECS
    );
    settings.set_screen_time_daily_goal_secs(8 * 3600);
    settings.set_screen_time_tracking_enabled(false);

    let json = serde_json::to_string(&settings).expect("serialize settings");
    let restored: DockSettings = serde_json::from_str(&json).expect("deserialize settings");
    assert_eq!(
        restored.screen_time_chip_style(),
        ScreenTimeChipStyle::FocusCapsule
    );
    assert_eq!(
        restored.screen_time_duration_format(),
        ScreenTimeDurationFormat::Decimal
    );
    assert_eq!(restored.screen_time_daily_goal_secs(), 8 * 3600);
    assert!(!restored.screen_time_tracking_enabled());

    settings.set_screen_time_chip_style(ScreenTimeChipStyle::IconsOnly);
    let icons_json = serde_json::to_string(&settings).expect("serialize icons-only settings");
    assert!(icons_json.contains("\"icons-only\""));
    let icons_restored: DockSettings =
        serde_json::from_str(&icons_json).expect("deserialize icons-only settings");
    assert_eq!(
        icons_restored.screen_time_chip_style(),
        ScreenTimeChipStyle::IconsOnly
    );
}

#[test]
fn resource_widget_appearances_default_original_preserve_legacy_json_and_round_trip() {
    let defaults = DockSettings::default();
    assert_eq!(defaults.stats_appearance, SystemStatsAppearance::Original);
    assert!(defaults.stats_alert_colors);
    assert_eq!(defaults.stats_temperature_unit, None);
    assert_eq!(
        defaults.effective_stats_temperature_unit(),
        TemperatureUnit::Celsius
    );
    assert_eq!(defaults.storage_appearance, StorageAppearance::Original);
    assert_eq!(defaults.storage_drive_filter, "");
    assert_eq!(defaults.normalized_storage_drive_filter(), None);
    assert_eq!(defaults.storage_metric, StorageMetric::Free);
    assert_eq!(defaults.storage_capacity_unit, StorageCapacityUnit::Auto);
    assert!(defaults.storage_alert_colors);

    // Legacy JSON without any of the new keys deserializes to Original defaults
    // and preserves pre-existing personal settings like WeatherUnit.
    let legacy: DockSettings =
        serde_json::from_str(r#"{"WeatherUnit":"Fahrenheit","StatsMeters":3}"#).unwrap();
    assert_eq!(legacy.stats_appearance, SystemStatsAppearance::Original);
    assert!(legacy.stats_alert_colors);
    assert_eq!(
        legacy.effective_stats_temperature_unit(),
        TemperatureUnit::Fahrenheit
    );
    assert_eq!(legacy.storage_appearance, StorageAppearance::Original);
    assert_eq!(legacy.storage_metric, StorageMetric::Free);
    assert_eq!(legacy.storage_capacity_unit, StorageCapacityUnit::Auto);
    assert!(legacy.storage_alert_colors);

    // Kebab-case aliases and forward-compatible Unknown variants resolve cleanly.
    let aliased: DockSettings = serde_json::from_str(
        r#"{
            "StatsAppearance": "inline-compact",
            "StorageAppearance": "multi-strip",
            "StorageMetric": "pair",
            "StorageCapacityUnit": "gb",
            "StorageDriveFilter": "d:"
        }"#,
    )
    .unwrap();
    assert_eq!(
        aliased.stats_appearance,
        SystemStatsAppearance::InlineCompact
    );
    assert_eq!(aliased.storage_appearance, StorageAppearance::MultiStrip);
    assert_eq!(aliased.storage_metric, StorageMetric::Pair);
    assert_eq!(aliased.storage_capacity_unit, StorageCapacityUnit::GbOnly);
    assert_eq!(aliased.normalized_storage_drive_filter(), Some('D'));

    let unknown: DockSettings = serde_json::from_str(
        r#"{
            "StatsAppearance": "future-style",
            "StorageAppearance": "future-style",
            "StorageMetric": "future-metric",
            "StorageCapacityUnit": "future-unit"
        }"#,
    )
    .unwrap();
    assert_eq!(
        unknown.stats_appearance.resolved(),
        SystemStatsAppearance::Original
    );
    assert_eq!(
        unknown.storage_appearance.resolved(),
        StorageAppearance::Original
    );
    assert_eq!(unknown.storage_metric.resolved(), StorageMetric::Free);
    assert_eq!(
        unknown.storage_capacity_unit.resolved(),
        StorageCapacityUnit::Auto
    );

    // Full JSON round-trip preserves opt-in selections.
    let customized = DockSettings {
        stats_appearance: SystemStatsAppearance::Sparklines,
        stats_alert_colors: false,
        stats_temperature_unit: Some(TemperatureUnit::Fahrenheit),
        storage_appearance: StorageAppearance::FillCapsule,
        storage_drive_filter: "C".to_owned(),
        storage_metric: StorageMetric::Used,
        storage_capacity_unit: StorageCapacityUnit::GbOnly,
        storage_alert_colors: false,
        ..DockSettings::default()
    };
    let raw = serde_json::to_string(&customized).unwrap();
    let reloaded: DockSettings = serde_json::from_str(&raw).unwrap();
    assert_eq!(reloaded.stats_appearance, SystemStatsAppearance::Sparklines);
    assert!(!reloaded.stats_alert_colors);
    assert_eq!(
        reloaded.stats_temperature_unit,
        Some(TemperatureUnit::Fahrenheit)
    );
    assert_eq!(reloaded.storage_appearance, StorageAppearance::FillCapsule);
    assert_eq!(reloaded.storage_drive_filter, "C");
    assert_eq!(reloaded.storage_metric, StorageMetric::Used);
    assert_eq!(reloaded.storage_capacity_unit, StorageCapacityUnit::GbOnly);
    assert!(!reloaded.storage_alert_colors);
}

#[test]
fn weather_appearance_and_detail_mode_default_round_trip_and_legacy_json() {
    let defaults = DockSettings::default();
    assert_eq!(defaults.weather_appearance, WeatherAppearance::Original);
    assert_eq!(defaults.weather_detail_mode, WeatherDetailMode::City);
    assert!(defaults.weather_appearance.is_original());

    // Legacy JSON without the new keys deserializes to Original + City and keeps WeatherCompactMode.
    let legacy: DockSettings = serde_json::from_str(
        r#"{"WeatherCity":"Ankara, Turkey","WeatherUnit":"Fahrenheit","WeatherCompactMode":true}"#,
    )
    .unwrap();
    assert_eq!(legacy.weather_appearance, WeatherAppearance::Original);
    assert_eq!(legacy.weather_detail_mode, WeatherDetailMode::City);
    assert_eq!(legacy.weather_unit, TemperatureUnit::Fahrenheit);
    assert_eq!(
        legacy
            .extra
            .get("WeatherCompactMode")
            .and_then(Value::as_bool),
        Some(true)
    );

    // Unknown values from a future build deserialize to Unknown and resolve to defaults.
    let future: DockSettings =
        serde_json::from_str(r#"{"WeatherAppearance":"Hologram","WeatherDetailMode":"Barometer"}"#)
            .unwrap();
    assert_eq!(future.weather_appearance, WeatherAppearance::Unknown);
    assert_eq!(
        future.weather_appearance.resolved(),
        WeatherAppearance::Original
    );
    assert_eq!(future.weather_detail_mode, WeatherDetailMode::Unknown);
    assert_eq!(
        future.weather_detail_mode.resolved(),
        WeatherDetailMode::City
    );

    // Every appearance and detail mode round-trips through JSON and parse/as_str.
    for appearance in WeatherAppearance::ALL {
        assert_eq!(
            WeatherAppearance::parse(appearance.as_str()),
            Some(appearance)
        );
        for detail in WeatherDetailMode::ALL {
            assert_eq!(WeatherDetailMode::parse(detail.as_str()), Some(detail));
            let s = DockSettings {
                weather_appearance: appearance,
                weather_detail_mode: detail,
                ..DockSettings::default()
            };
            let json = serde_json::to_string(&s).unwrap();
            let decoded: DockSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded.weather_appearance, appearance);
            assert_eq!(decoded.weather_detail_mode, detail);
        }
    }
}

#[test]
fn clock_and_power_mode_appearances_default_on_legacy_json_and_round_trip() {
    // Legacy JSON lacking the new keys must keep exact pre-existing defaults.
    let legacy: DockSettings = serde_json::from_str(
        r#"{"Clock24Hour": false, "ClockDateLayout": "Below", "DateStyle": "NumericDate"}"#,
    )
    .expect("legacy JSON should deserialize");
    assert!(!legacy.clock_24_hour);
    assert_eq!(legacy.clock_date_layout, ClockDateLayout::Below);
    assert_eq!(legacy.date_style, ClockDateStyle::NumericDate);
    assert_eq!(legacy.clock_appearance, ClockAppearance::Original);
    assert_eq!(
        legacy.power_mode_appearance,
        PowerModeAppearance::GaugeLabel
    );
    assert_eq!(legacy.power_mode_label_mode, PowerModeLabelMode::Short);
    assert!(!legacy.power_mode_color_emphasis);

    // Unknown future enum variants deserialize safely and resolve to defaults.
    let future: DockSettings = serde_json::from_str(
        r#"{
            "ClockAppearance": "FutureHoloClock",
            "PowerModeAppearance": "FutureReactor",
            "PowerModeLabelMode": "FutureVerbose"
        }"#,
    )
    .expect("unknown enum variants should fall back cleanly");
    assert_eq!(future.clock_appearance, ClockAppearance::Unknown);
    assert_eq!(
        future.clock_appearance.resolved(),
        ClockAppearance::Original
    );
    assert_eq!(future.power_mode_appearance, PowerModeAppearance::Unknown);
    assert_eq!(
        future.power_mode_appearance.resolved(),
        PowerModeAppearance::GaugeLabel
    );
    assert_eq!(future.power_mode_label_mode, PowerModeLabelMode::Unknown);
    assert_eq!(
        future.power_mode_label_mode.resolved(),
        PowerModeLabelMode::Short
    );

    // Aliases and round-trip serialization preserve opt-in selections.
    let aliased: DockSettings = serde_json::from_str(
        r#"{
            "ClockAppearance": "day-progress",
            "PowerModeAppearance": "accent-capsule",
            "PowerModeLabelMode": "plan",
            "PowerModeColorEmphasis": true
        }"#,
    )
    .expect("kebab-case aliases should deserialize");
    assert_eq!(aliased.clock_appearance, ClockAppearance::DayProgress);
    assert_eq!(
        aliased.power_mode_appearance,
        PowerModeAppearance::AccentCapsule
    );
    assert_eq!(aliased.power_mode_label_mode, PowerModeLabelMode::Plan);
    assert!(aliased.power_mode_color_emphasis);

    let encoded = serde_json::to_string(&aliased).expect("serialize");
    let round_tripped: DockSettings = serde_json::from_str(&encoded).expect("round-trip");
    assert_eq!(round_tripped.clock_appearance, ClockAppearance::DayProgress);
    assert_eq!(
        round_tripped.power_mode_appearance,
        PowerModeAppearance::AccentCapsule
    );
    assert_eq!(
        round_tripped.power_mode_label_mode,
        PowerModeLabelMode::Plan
    );
    assert!(round_tripped.power_mode_color_emphasis);

    // Empty legacy JSON matches DockSettings::default() for all appearance and layout fields.
    let empty_legacy: DockSettings =
        serde_json::from_str("{}").expect("empty legacy JSON should deserialize");
    let defaults = DockSettings::default();
    assert_eq!(empty_legacy.clock_24_hour, defaults.clock_24_hour);
    assert_eq!(empty_legacy.clock_show_seconds, defaults.clock_show_seconds);
    assert_eq!(empty_legacy.date_style, defaults.date_style);
    assert_eq!(empty_legacy.date_format, defaults.date_format);
    assert_eq!(empty_legacy.clock_date_layout, defaults.clock_date_layout);
    assert_eq!(empty_legacy.clock_appearance, ClockAppearance::Original);
    assert_eq!(
        empty_legacy.power_mode_appearance,
        PowerModeAppearance::GaugeLabel
    );
    assert_eq!(
        empty_legacy.power_mode_label_mode,
        PowerModeLabelMode::Short
    );
    assert!(!empty_legacy.power_mode_color_emphasis);

    // Legacy JSON with DateFirst + YyyyMmDd keeps exact clock layout & format with opt-in defaults.
    let date_first_legacy: DockSettings = serde_json::from_str(
        r#"{"ClockDateLayout": "DateFirst", "DateFormat": "YyyyMmDd", "ClockShowSeconds": true}"#,
    )
    .expect("legacy DateFirst JSON should deserialize");
    assert_eq!(
        date_first_legacy.clock_date_layout,
        ClockDateLayout::DateFirst
    );
    assert_eq!(date_first_legacy.date_format, ClockDateFormat::YyyyMmDd);
    assert!(date_first_legacy.clock_show_seconds);
    assert_eq!(
        date_first_legacy.clock_appearance,
        ClockAppearance::Original
    );

    // Every approved option (Clock: Original + 6 opt-in, Power Mode: GaugeLabel + 5 opt-in)
    // round-trips cleanly through JSON.
    assert_eq!(ClockAppearance::ALL.len(), 7);
    assert_eq!(ClockAppearance::OPT_IN.len(), 6);
    assert_eq!(PowerModeAppearance::ALL.len(), 1);
    for choice in ClockAppearance::ALL {
        let json = serde_json::to_string(&choice).expect("serialize clock appearance");
        let parsed: ClockAppearance =
            serde_json::from_str(&json).expect("deserialize clock appearance");
        assert_eq!(parsed, choice);
    }
    for choice in PowerModeAppearance::ALL {
        let json = serde_json::to_string(&choice).expect("serialize power mode appearance");
        let parsed: PowerModeAppearance =
            serde_json::from_str(&json).expect("deserialize power mode appearance");
        assert_eq!(parsed, choice);
    }
    for mode in [
        PowerModeLabelMode::Short,
        PowerModeLabelMode::Full,
        PowerModeLabelMode::Plan,
    ] {
        let json = serde_json::to_string(&mode).expect("serialize power mode label mode");
        let parsed: PowerModeLabelMode =
            serde_json::from_str(&json).expect("deserialize power mode label mode");
        assert_eq!(parsed, mode);
    }
}

#[test]
fn legacy_pre_redesign_json_preserves_original_defaults_for_all_nine_widgets() {
    // Representative pre-redesign (9603262c) settings.json containing none of the new
    // per-widget appearance/style keys. Every one of the 9 widgets must preserve its exact
    // original appearance, measurements, and saved toggles.
    let legacy_json = r#"{
        "Clock24Hour": true,
        "ClockShowSeconds": false,
        "ClockDateLayout": "Beside",
        "DateStyle": "ShortDate",
        "WeatherUnit": "Celsius",
        "WeatherCompactMode": false,
        "SystemMeters": 3,
        "NetSpeedCompactMode": false,
        "StorageCompactMode": false,
        "EnabledWidgets": [
            "clock", "powermode", "weather", "media", "stats",
            "storage", "screentime", "aiusage_opencode", "netspeed"
        ]
    }"#;
    let s: DockSettings = serde_json::from_str(legacy_json).expect("legacy JSON must load");

    // 1. Clock
    assert_eq!(s.clock_appearance, ClockAppearance::Original);
    assert_eq!(s.clock_appearance.resolved(), ClockAppearance::Original);
    // 2. Power Mode
    assert_eq!(s.power_mode_appearance, PowerModeAppearance::GaugeLabel);
    assert_eq!(s.power_mode_label_mode, PowerModeLabelMode::Short);
    assert!(!s.power_mode_color_emphasis);
    // 3. Weather
    assert_eq!(s.weather_appearance, WeatherAppearance::Original);
    assert!(s.weather_appearance.is_original());
    assert_eq!(s.weather_detail_mode, WeatherDetailMode::City);
    // 4. Media
    assert_eq!(s.media_chip_style(), MediaChipStyle::Original);
    // 5. System Stats
    assert_eq!(s.stats_appearance, SystemStatsAppearance::Original);
    assert!(s.stats_appearance.is_original());
    // 6. Storage
    assert_eq!(s.storage_appearance, StorageAppearance::Original);
    assert!(s.storage_appearance.is_original());
    assert_eq!(s.normalized_storage_drive_filter(), None);
    // 7. Screen Time
    assert_eq!(s.screen_time_chip_style(), ScreenTimeChipStyle::AppStack);
    // 8. OpenCode
    assert_eq!(s.opencode_appearance, OpenCodeAppearance::Bars);
    assert!(!s.opencode_compact);
    assert!(s.opencode_show_reset);
    // 9. NetSpeed
    assert_eq!(s.net_speed_appearance, NetSpeedAppearance::Original);
    assert!(s.net_speed_appearance.is_original());
    assert_eq!(s.net_speed_unit, NetSpeedUnit::Bytes);
    assert_eq!(s.net_speed_poll_interval_seconds(), 1);
}

#[test]
fn settings_read_cap_rejects_oversized_file_without_a_pre_stat() {
    let dir = temp_dir("cfg-read-cap");
    let path = dir.join("settings.json");
    fs::write(&path, vec![b' '; MAX_SETTINGS_FILE_BYTES as usize + 1]).unwrap();
    let err = read_to_string_with_retry(&path).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert!(err.to_string().contains("read cap"), "{err}");

    // Exactly at the cap is still readable; a normal document round-trips.
    fs::write(&path, vec![b' '; MAX_SETTINGS_FILE_BYTES as usize]).unwrap();
    assert_eq!(
        read_to_string_with_retry(&path).unwrap().len() as u64,
        MAX_SETTINGS_FILE_BYTES
    );
    fs::write(&path, "{}").unwrap();
    assert_eq!(read_to_string_with_retry(&path).unwrap(), "{}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wireless_battery_appearance_defaults_to_classic_and_round_trips_all_variants() {
    let legacy: DockSettings = serde_json::from_str(r#"{"Theme":"Dark"}"#).unwrap();
    assert_eq!(
        legacy.wireless_battery_appearance,
        WirelessBatteryAppearance::Classic
    );

    for appearance in WirelessBatteryAppearance::ALL {
        let settings = DockSettings {
            wireless_battery_appearance: appearance,
            ..DockSettings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let loaded: DockSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.wireless_battery_appearance, appearance);
        assert_eq!(
            WirelessBatteryAppearance::parse(appearance.as_str()),
            Some(appearance)
        );
    }

    let alias: DockSettings =
        serde_json::from_str(r#"{"WirelessBatteryAppearance":"ring-pct"}"#).unwrap();
    assert_eq!(
        alias.wireless_battery_appearance,
        WirelessBatteryAppearance::RingPercent
    );

    let unknown: DockSettings =
        serde_json::from_str(r#"{"WirelessBatteryAppearance":"FutureMode"}"#).unwrap();
    assert_eq!(
        unknown.wireless_battery_appearance.resolved(),
        WirelessBatteryAppearance::Classic
    );

    for appearance in WirelessBatteryAppearance::ALL {
        let label = crate::i18n::t(appearance.label_key());
        let desc = crate::i18n::t(appearance.desc_key());
        assert_ne!(
            label,
            appearance.label_key(),
            "raw label key for {appearance:?}"
        );
        assert_ne!(
            desc,
            appearance.desc_key(),
            "raw desc key for {appearance:?}"
        );
        assert_ne!(label, "");
        assert_ne!(desc, "");
    }
}

#[test]
fn ai_widget_styles_are_opt_in_and_independent_per_provider() {
    let mut settings = DockSettings::default();
    let baseline = serde_json::to_value(&settings).expect("serialize defaults");
    assert!(baseline.get("AiWidgetStyles").is_none());

    let rings = AiWidgetStyle {
        appearance: AiChipAppearance::Rings,
        show_reset: false,
    };
    settings.set_ai_widget_style("aiusage_claude", rings);
    assert_eq!(settings.ai_widget_style("AiUsageClaude"), rings);
    assert_eq!(
        settings.ai_widget_style("aiusage_codex"),
        AiWidgetStyle::default()
    );
    let saved = serde_json::to_string(&settings).expect("serialize styles");
    let loaded: DockSettings = serde_json::from_str(&saved).expect("load styles");
    assert_eq!(loaded, settings);

    settings.set_ai_widget_style("aiusage_claude", AiWidgetStyle::default());
    assert_eq!(
        serde_json::to_value(&settings).expect("serialize reset"),
        baseline
    );

    // OpenCode keeps its own settings; other widgets never store an AI style.
    for id in ["aiusage_opencode", "clock"] {
        settings.set_ai_widget_style(id, rings);
        assert_eq!(settings.ai_widget_style(id), AiWidgetStyle::default());
    }
    assert!(settings.ai_widget_styles.is_empty());
}

#[test]
fn malformed_or_unsupported_ai_widget_styles_fall_back_to_the_original_look() {
    let settings: DockSettings = serde_json::from_value(serde_json::json!({
        "AiWidgetStyles": {
            "AiUsageClaude": { "Appearance": "Hologram" },
            "AiUsageCodex": 7,
            "AiUsageKimi": { "Appearance": "Rings" },
            "AiUsageCursor": { "Appearance": "Gauge" }
        }
    }))
    .expect("one bad style must not reject the settings");
    for id in ["aiusage_claude", "aiusage_codex", "aiusage_kimi"] {
        assert!(
            settings.ai_widget_style(id).appearance.is_original(),
            "{id}"
        );
    }
    let cursor = settings.ai_widget_style("aiusage_cursor");
    assert_eq!(cursor.appearance, AiChipAppearance::Gauge);
    assert!(cursor.show_reset);

    let null: DockSettings =
        serde_json::from_value(serde_json::json!({ "AiWidgetStyles": null })).expect("null map");
    assert!(null.ai_widget_styles.is_empty());
}

#[test]
fn chip_looks_are_opt_in_and_independent_per_widget() {
    let mut settings = DockSettings::default();
    let baseline = serde_json::to_value(&settings).expect("serialize defaults");
    assert!(baseline.get("WidgetChipLooks").is_none());
    for id in [
        "dayprogress",
        "weekprogress",
        "monthprogress",
        "yearprogress",
        "worldclock",
        "prayer",
        "stopwatch",
        "countdown",
        "focus",
        "battery",
        "audio",
        "brightness",
        "quicksettings",
        "keyboard",
        "awake",
        "screenshot",
        "currency",
        "crypto",
        "stockmarket",
        "dev_github_notifications",
        "dev_github_activity",
        "dev_github_overview",
        "githubactivity",
        "gitstatus",
        "dev_resend",
        "dev_linear",
        "dev_supabase",
        "dev_leetcode",
        "dev_plausible",
        "dev_datafast",
        "dev_dub",
        "twitch",
        "kick",
        "social_youtube",
        "social_twitch",
        "social_kick",
        "social_instagram",
        "social_x",
        "quicknotes",
        "stickynotes",
        "todo",
        "filedrop",
        "clipboardhistory",
        "email",
        "custom:usd-try",
    ] {
        let family = ChipLookFamily::for_widget(id).expect(id);
        let looks = ChipLookFamily::looks_for_widget(id);
        let default_look = ChipLookFamily::default_look_for_widget(id);
        let count = match id {
            "worldclock" | "screenshot" | "quicksettings" => 1,
            "keyboard" | "quicknotes" | "stickynotes" | "filedrop" | "email" => 4,
            "dev_github_overview"
            | "dev_supabase"
            | "social_twitch"
            | "social_kick"
            | "todo"
            | "clipboardhistory" => 5,
            _ => 6,
        };
        assert_eq!((looks.len(), looks[0]), (count, default_look), "{id}");
        let titles: std::collections::HashSet<_> =
            looks.iter().map(|look| look.text_keys(family).0).collect();
        assert_eq!(titles.len(), count, "{id}: titles must be distinct");
        assert_eq!(settings.chip_look(id), default_look, "{id}");
        for &look in &looks[1..] {
            settings.set_chip_look(id, look);
            assert_eq!(settings.chip_look(id), look, "{id}");
        }
        let saved = serde_json::to_string(&settings).expect("serialize looks");
        assert_eq!(
            serde_json::from_str::<DockSettings>(&saved).expect("load looks"),
            settings
        );
        assert_eq!(
            settings.chip_looks.len(),
            usize::from(looks.len() > 1),
            "{id} leaked into another widget"
        );
        settings.set_chip_look(id, default_look);
        assert_eq!(
            serde_json::to_value(&settings).expect("serialize reset"),
            baseline
        );
    }
    // Looks the data cannot fill and widgets without looks are never stored.
    settings.set_chip_look("stopwatch", ChipLook::Ring);
    settings.set_chip_look("clock", ChipLook::Ring);
    settings.set_chip_look("bluetoothbattery", ChipLook::Ring);
    settings.set_chip_look("keyboard", ChipLook::Ring);
    settings.set_chip_look("dev_plausible", ChipLook::Trend);
    settings.set_chip_look("social_youtube", ChipLook::Split);
    settings.set_chip_look("social_x", ChipLook::Minimal);
    settings.set_chip_look("clipboardhistory", ChipLook::Capsule);
    settings.set_chip_look("custom:usd-try", ChipLook::Badge);
    settings.set_chip_look("custom:../secret", ChipLook::Ring);
    settings.set_chip_look("custom:", ChipLook::Ring);
    assert!(settings.chip_looks.is_empty());
}

#[test]
fn stream_and_follower_looks_are_stored_under_the_canonical_id() {
    let mut settings = DockSettings::default();
    for (id, key) in [
        ("twitch", "Twitch"),
        ("kick", "Kick"),
        ("youtube", "SocialYouTube"),
        ("social_twitch", "SocialTwitch"),
        ("SocialKick", "SocialKick"),
        ("instagram", "SocialInstagram"),
        ("twitter", "SocialX"),
    ] {
        settings.set_chip_look(id, ChipLook::Stripe);
        // One chip covers every watched channel, so there is no look of a single channel.
        settings.set_chip_look(&format!("{key}:elraenn"), ChipLook::Stacked);
        assert_eq!(settings.chip_looks.keys().collect::<Vec<_>>(), [key]);
        assert_eq!(settings.chip_look(key), ChipLook::Stripe, "{id}");
        settings.set_chip_look(key, ChipLookFamily::default_look_for_widget(key));
        assert!(settings.chip_looks.is_empty(), "{id}");
    }
}

#[test]
fn every_email_chip_shares_one_look_without_an_address_or_position() {
    let mut settings = DockSettings::default();
    for id in ["email", "Email", "email:0", "EMAIL:3"] {
        settings.set_chip_look(id, ChipLook::Badge);
        assert_eq!(settings.chip_looks.keys().collect::<Vec<_>>(), ["Email"]);
        for chip in ["email", "email:0", "email:7"] {
            assert_eq!(settings.chip_look(chip), ChipLook::Badge, "{id} {chip}");
        }
        assert_eq!(settings.widget_chip_look("email:1"), ChipLook::Badge);
        settings.set_chip_look(id, ChipLook::Original);
        assert!(settings.chip_looks.is_empty(), "{id}");
    }
    settings.set_chip_look("email:user@example.com", ChipLook::Badge);
    assert!(settings.chip_looks.is_empty(), "an address is never a key");
}

#[test]
fn every_custom_widget_keeps_a_look_of_its_own() {
    let mut settings = DockSettings::default();
    settings.set_chip_look("custom:foo", ChipLook::Ring);
    settings.set_chip_look("CUSTOM:foobar", ChipLook::Stripe);
    settings.set_chip_look("crypto", ChipLook::Trend);
    assert_eq!(
        settings.chip_looks.keys().collect::<Vec<_>>(),
        ["Crypto", "custom:foo", "custom:foobar"]
    );
    for (id, look) in [
        ("custom:foo", ChipLook::Ring),
        ("Custom:foo", ChipLook::Ring),
        ("custom:foobar", ChipLook::Stripe),
        ("custom:fo", ChipLook::Original),
        ("custom:crypto", ChipLook::Original),
    ] {
        assert_eq!(settings.chip_look(id), look, "{id}");
        assert_eq!(settings.widget_chip_look(id), look, "{id}");
    }
    let saved = serde_json::to_string(&settings).expect("serialize looks");
    assert_eq!(
        serde_json::from_str::<DockSettings>(&saved).expect("load looks"),
        settings
    );
    settings.set_chip_look("custom:foo", ChipLook::Original);
    assert_eq!(settings.chip_look("custom:foobar"), ChipLook::Stripe);
    assert_eq!(settings.chip_look("crypto"), ChipLook::Trend);
    assert_eq!(settings.chip_looks.len(), 2);
}

#[test]
fn chip_looks_of_single_locations_override_the_widget_look() {
    let mut settings = DockSettings {
        worldclock_cities: vec!["tokyo".into(), "london".into()],
        prayer_country: "TR".into(),
        prayer_city: "Ankara".into(),
        ..DockSettings::default()
    };
    // WorldClock now keeps only Original, so pruned looks safely resolve to Original.
    settings.set_chip_look("worldclock", ChipLook::City);
    settings.set_chip_look("worldclock@tokyo", ChipLook::Minimal);
    assert_eq!(settings.chip_look("worldclock"), ChipLook::Original);
    assert_eq!(settings.chip_look("WorldClock@Tokyo"), ChipLook::Original);
    assert_eq!(settings.chip_look("worldclock@london"), ChipLook::Original);

    let primary = prayer_instance_id_at("TR", "Ankara", 0);
    settings.set_chip_look(&primary, ChipLook::Bar);
    assert_eq!(settings.chip_look("prayer"), ChipLook::Bar);
    assert!(settings.chip_look("prayer@tr_izmir").is_original());

    // The widget-wide choice replaces the looks of its own locations only.
    settings.set_chip_look("worldclock", ChipLook::Original);
    assert!(settings.chip_look("worldclock@tokyo").is_original());
    assert_eq!(settings.chip_look("prayer"), ChipLook::Bar);
}

#[test]
fn every_catalog_spelling_resolves_to_its_own_widget() {
    for (index, known) in SUPPORTED_WIDGET_IDS.iter().enumerate() {
        assert!(known.as_bytes()[0].is_ascii_alphanumeric(), "{known}");
        assert!(
            SUPPORTED_WIDGET_IDS[..index]
                .iter()
                .all(|other| !eq_compact_ascii(known, other)),
            "{known} shares its compact ID"
        );
        let split: String = known.chars().flat_map(|c| ['_', c]).collect();
        for id in [
            (*known).to_owned(),
            known.to_ascii_lowercase(),
            format!("  {} ", known.to_ascii_uppercase()),
            split,
        ] {
            assert_eq!(canonical_builtin_widget_id(&id), Some(*known), "{id}");
        }
    }
    for id in ["", " ", "_", "é", "custom:clock", "clocks", "crypto:ETH"] {
        assert_eq!(canonical_builtin_widget_id(id), None, "{id}");
    }
}

#[test]
fn every_pair_and_symbol_can_keep_a_look_of_its_own() {
    let mut settings = DockSettings::default();
    settings.set_currency_extra_pairs(&[("EUR".into(), "TRY".into())]);
    settings.set_crypto_watchlist(vec!["BTC".into(), "ETH".into()]);
    settings.set_stock_market_extra_symbols(&["NVDA".into()]);
    let configured = settings.clone();
    for (widget, primary, extra) in [
        ("currency", "currency:USD-TRY", "currency:EUR-TRY"),
        ("crypto", "crypto:BTC", "crypto:ETH"),
        ("stockmarket", "stockmarket:MSFT", "stockmarket:NVDA"),
    ] {
        settings.set_chip_look(widget, ChipLook::Badge);
        assert_eq!(settings.chip_look(extra), ChipLook::Badge, "{widget}");
        settings.set_chip_look(extra, ChipLook::Trend);
        settings.set_chip_look(primary, ChipLook::Minimal);
        assert_eq!(settings.chip_look(widget), ChipLook::Minimal, "{widget}");
        assert_eq!(settings.chip_look(primary), ChipLook::Minimal, "{widget}");
        assert_eq!(
            settings.chip_look(&extra.to_ascii_uppercase()),
            ChipLook::Trend
        );
        assert_eq!(settings.widget_chip_look(extra), ChipLook::Badge);
        assert_eq!(settings.chip_looks.len(), 3, "{widget}");
        let saved = serde_json::to_string(&settings).expect("serialize");
        assert_eq!(
            serde_json::from_str::<DockSettings>(&saved).expect("load"),
            settings
        );
        // One chip can return to the original under a styled widget.
        settings.set_chip_look(extra, ChipLook::Original);
        assert!(settings.chip_look(extra).is_original());
        settings.set_chip_look(widget, ChipLook::Original);
        assert_eq!(settings, configured, "{widget} leaves a look behind");
    }

    // A pinned symbol takes the plain chip together with its look.
    settings.set_chip_look("crypto:ETH", ChipLook::Arrow);
    assert!(settings.chip_look("crypto").is_original());
    settings.set_crypto_pinned("ETH");
    assert_eq!(settings.chip_look("crypto"), ChipLook::Arrow);
}

#[test]
fn repositories_and_accounts_keep_their_look_when_the_list_changes() {
    let mut settings = DockSettings::default();
    let paths = [r"C:\Work\Api@v2", r"D:\Site", r"E:\Tools"].map(str::to_owned);
    settings.set_git_status_extra_repo_paths(paths.to_vec());
    settings.set_github_activity_extra_usernames(vec!["octo-cat".into(), "hubot".into()]);
    let configured = settings.clone();

    settings.set_chip_look("gitstatus", ChipLook::Badge);
    settings.set_chip_look("gitstatus:1", ChipLook::Commit);
    settings.set_chip_look("GitStatus:3", ChipLook::Stripe);
    settings.set_chip_look("gitstatus@primary", ChipLook::Minimal);
    let looks = |settings: &DockSettings| {
        settings
            .git_status_instance_ids()
            .iter()
            .map(|id| settings.chip_look(id))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        looks(&settings),
        [
            ChipLook::Minimal,
            ChipLook::Commit,
            ChipLook::Badge,
            ChipLook::Stripe
        ]
    );
    let saved = serde_json::to_string(&settings).expect("serialize");
    assert_eq!(
        serde_json::from_str::<DockSettings>(&saved).expect("load"),
        settings
    );
    // The third repository becomes the second chip and takes its look along.
    assert!(settings.remove_git_status_instance("gitstatus:2"));
    assert_eq!(
        looks(&settings),
        [ChipLook::Minimal, ChipLook::Commit, ChipLook::Stripe]
    );

    settings.set_chip_look("githubactivity:2", ChipLook::Count);
    assert!(settings.chip_look("githubactivity").is_original());
    assert!(settings.remove_github_activity_instance("githubactivity:1"));
    assert_eq!(settings.chip_look("githubactivity:1"), ChipLook::Count);
    assert_eq!(settings.chip_look("gitstatus"), ChipLook::Minimal);

    // Chips that do not exist store nothing.
    let before = settings.clone();
    for id in [
        "gitstatus:9",
        "gitstatus:0",
        "gitstatus@other",
        "githubactivity:x",
    ] {
        settings.set_chip_look(id, ChipLook::Stacked);
    }
    assert_eq!(settings, before);

    // The widget-wide choice drops every look of its own chips, whatever their path holds.
    settings.set_chip_look("gitstatus", ChipLook::Original);
    settings.set_chip_look("githubactivity", ChipLook::Original);
    assert_eq!(settings.chip_looks, configured.chip_looks);
}

#[test]
fn legacy_markets_chips_have_no_looks_and_keep_their_settings() {
    let mut settings = DockSettings::default();
    settings.set_markets_symbols(&["BTC".into(), "ETH".into()]);
    let before = settings.clone();
    for id in [
        "markets",
        "Markets",
        "markets:ETH",
        "currency:EUR",
        "crypto@x",
    ] {
        settings.set_chip_look(id, ChipLook::Badge);
        assert!(settings.chip_look(id).is_original(), "{id}");
    }
    assert_eq!(settings, before);
    assert_eq!(
        settings.markets_symbol_for_widget("markets:ETH").as_deref(),
        Some("ETH")
    );
}

#[test]
fn malformed_or_unsupported_chip_looks_fall_back_to_the_original_chip() {
    let settings: DockSettings = serde_json::from_value(serde_json::json!({
        "WidgetChipLooks": {
            "Countdown": "Hologram",
            "Focus": 7,
            "Stopwatch": "Ring",
            "DayProgress": "Ring"
        }
    }))
    .expect("one bad look must not reject the settings");
    for id in ["countdown", "focus", "stopwatch"] {
        assert!(settings.chip_look(id).is_original(), "{id}");
    }
    assert_eq!(settings.chip_look("dayprogress"), ChipLook::Ring);
    let null: DockSettings =
        serde_json::from_value(serde_json::json!({ "WidgetChipLooks": null })).expect("null map");
    assert!(null.chip_looks.is_empty());
}

#[test]
fn every_ai_provider_offers_only_layouts_its_data_can_fill() {
    use std::collections::HashSet;
    for (id, count) in [
        ("aiusage_claude", 5),
        ("aiusage_codex", 5),
        ("aiusage_copilot", 5),
        ("aiusage_cursor", 5),
        ("aiusage_openrouter", 5),
        ("aiusage_ollama", 5),
        ("aiusage_deepseek", 3),
        ("aiusage_kimi", 3),
    ] {
        let family = AiWidgetFamily::for_widget(id).expect(id);
        let looks = family.appearances();
        assert_eq!(looks.len(), count, "{id}");
        assert_eq!(looks[0], AiChipAppearance::default());
        let titles: HashSet<_> = looks.iter().map(|look| look.text_keys(family).0).collect();
        assert_eq!(titles.len(), count, "{id}: titles must be distinct");
        assert_eq!(
            AiWidgetFamily::reports_reset(id),
            !matches!(
                id,
                "aiusage_openrouter" | "aiusage_deepseek" | "aiusage_kimi"
            ),
            "{id}"
        );
    }
    assert_eq!(AiWidgetFamily::for_widget("aiusage_opencode"), None);
}

#[test]
fn pruned_and_merged_widget_appearances_migrate_idempotently() {
    use crate::settings::parse_settings_json;

    // All 13 WP-1 removals + all 6 WP-2 merges in one legacy settings document.
    let raw = r#"{
        "StorageAppearance": "CompactBadge",
        "PowerModeAppearance": "AccentCapsule",
        "WirelessBatteryAppearance": "Ring",
        "NetSpeedAppearance": "SingleFocus",
        "AiWidgetStyles": {
            "AiUsageDeepSeek": {"Appearance": "Split", "ShowReset": false},
            "AiUsageKimi": {"Appearance": "Split", "ShowReset": false},
            "AiUsageOllama": {"Appearance": "Split", "ShowReset": true},
            "AiUsageOpenRouter": {"Appearance": "Split", "ShowReset": false}
        },
        "WidgetChipLooks": {
            "Email": "Stripe",
            "ClipboardHistory": "Stripe",
            "FileDrop": "Stripe",
            "QuickNotes": "Stripe",
            "StickyNotes": "Stripe",
            "Todo": "Stripe",
            "QuickSettings": "Active",
            "DevGitHubOverview": "Minimal",
            "SocialKick": "Original",
            "SocialTwitch": "Original",
            "Stopwatch": "Stripe",
            "Awake": "Stripe",
            "DevResend": "Stripe",
            "DevLinear": "Stripe",
            "DevSupabase": "Stripe",
            "SocialYouTube": "Original"
        }
    }"#;
    let first = parse_settings_json(raw.as_bytes()).expect("parse legacy settings");
    assert_eq!(first.storage_appearance, StorageAppearance::DriveBar);
    assert_eq!(first.power_mode_appearance, PowerModeAppearance::GaugeLabel);
    assert_eq!(
        first.wireless_battery_appearance,
        WirelessBatteryAppearance::RingPercent
    );
    assert_eq!(
        first.net_speed_appearance,
        NetSpeedAppearance::DirectionBars
    );

    for (id, expected_reset) in [
        ("aiusage_deepseek", false),
        ("aiusage_kimi", false),
        ("aiusage_ollama", true),
        ("aiusage_openrouter", false),
    ] {
        let style = first.ai_widget_style(id);
        assert_eq!(style.appearance, AiChipAppearance::Headline, "{id}");
        assert_eq!(style.show_reset, expected_reset, "{id}");
    }

    for id in [
        "email",
        "clipboardhistory",
        "filedrop",
        "quicknotes",
        "stickynotes",
        "todo",
    ] {
        assert_eq!(first.chip_look(id), ChipLook::Badge, "{id}");
    }
    assert_eq!(first.chip_look("quicksettings"), ChipLook::Original);
    assert!(!first.chip_looks.contains_key("QuickSettings"));
    assert_eq!(first.chip_look("dev_github_overview"), ChipLook::Original);
    assert_eq!(first.chip_look("social_kick"), ChipLook::Stacked);
    assert_eq!(first.chip_look("social_twitch"), ChipLook::Stacked);
    assert!(!first.chip_looks.contains_key("SocialKick"));
    assert!(!first.chip_looks.contains_key("SocialTwitch"));
    assert!(!first.chip_looks.contains_key("DevGitHubOverview"));

    // Shared variants that were NOT approved for removal must stay intact.
    for id in [
        "stopwatch",
        "awake",
        "dev_resend",
        "dev_linear",
        "dev_supabase",
    ] {
        assert_eq!(first.chip_look(id), ChipLook::Stripe, "{id}");
    }
    assert_eq!(first.chip_look("social_youtube"), ChipLook::Original);

    // Resave -> reload must be strictly idempotent.
    let resaved = serde_json::to_vec(&first).expect("resave migrated settings");
    let reloaded = parse_settings_json(&resaved).expect("reload migrated settings");
    assert_eq!(reloaded, first);

    // PowerMode SegmentedTier/IconOnly/StepBars/DualStack all migrate to GaugeLabel.
    for legacy in ["SegmentedTier", "IconOnly", "StepBars", "DualStack"] {
        let raw_pm = format!(r#"{{"PowerModeAppearance":"{legacy}"}}"#);
        let parsed = parse_settings_json(raw_pm.as_bytes()).expect("parse legacy PowerMode");
        assert_eq!(
            parsed.power_mode_appearance,
            PowerModeAppearance::GaugeLabel,
            "{legacy}"
        );
    }

    // WP-1 & WP-2 additional pruning migrations (WorldClock, QuickSettings, Screenshot,
    // NetSpeed FilledCapsule, WirelessBattery FilledCapsule, OpenCode Capsules,
    // Weather Pill, AI Capsules, and tint-only ChipLook::Capsule families).
    let wp12_raw = r#"{
        "NetSpeedAppearance": "FilledCapsule",
        "WirelessBatteryAppearance": "FilledCapsule",
        "OpenCodeAppearance": "Capsules",
        "WeatherAppearance": "Pill",
        "AiWidgetStyles": {
            "AiUsageClaude": {"Appearance": "Capsules", "ShowReset": true},
            "AiUsageCodex": {"Appearance": "Capsules", "ShowReset": false},
            "AiUsageCopilot": {"Appearance": "Capsules", "ShowReset": true},
            "AiUsageCursor": {"Appearance": "Capsules", "ShowReset": false}
        },
        "WidgetChipLooks": {
            "WorldClock": "UtcBadge",
            "WorldClock@Tokyo": "City",
            "WorldClock@London": "Stacked",
            "WorldClock@Paris": "DayNight",
            "WorldClock@Berlin": "Minimal",
            "QuickSettings": "Joined",
            "Screenshot": "Split",
            "DevSupabase": "Capsule",
            "QuickNotes": "Capsule",
            "StickyNotes": "Capsule",
            "FileDrop": "Capsule",
            "Email": "Capsule",
            "DevResend": "Capsule",
            "Todo": "Capsule"
        }
    }"#;
    let wp12 = parse_settings_json(wp12_raw.as_bytes()).expect("parse WP-1/WP-2 legacy settings");
    assert_eq!(wp12.net_speed_appearance, NetSpeedAppearance::DirectionBars);
    assert_eq!(
        wp12.wireless_battery_appearance,
        WirelessBatteryAppearance::CompactColumns
    );
    assert_eq!(wp12.opencode_appearance, OpenCodeAppearance::Bars);
    assert_eq!(wp12.weather_appearance, WeatherAppearance::Original);
    assert_eq!(
        wp12.ai_widget_style("aiusage_claude").appearance,
        AiChipAppearance::Focus
    );
    assert_eq!(
        wp12.ai_widget_style("aiusage_codex").appearance,
        AiChipAppearance::Focus
    );
    assert_eq!(
        wp12.ai_widget_style("aiusage_copilot").appearance,
        AiChipAppearance::Original
    );
    assert_eq!(
        wp12.ai_widget_style("aiusage_cursor").appearance,
        AiChipAppearance::Original
    );
    assert!(!wp12.chip_looks.contains_key("WorldClock"));
    assert!(!wp12.chip_looks.contains_key("WorldClock@Tokyo"));
    assert!(!wp12.chip_looks.contains_key("WorldClock@London"));
    assert!(!wp12.chip_looks.contains_key("WorldClock@Paris"));
    assert!(!wp12.chip_looks.contains_key("WorldClock@Berlin"));
    assert!(!wp12.chip_looks.contains_key("QuickSettings"));
    assert!(!wp12.chip_looks.contains_key("Screenshot"));
    for id in [
        "dev_supabase",
        "quicknotes",
        "stickynotes",
        "filedrop",
        "email",
    ] {
        assert_eq!(wp12.chip_look(id), ChipLook::Badge, "{id}");
    }
    // Progress-bearing Capsule looks remain intact.
    assert_eq!(wp12.chip_look("dev_resend"), ChipLook::Capsule);
    assert_eq!(wp12.chip_look("todo"), ChipLook::Capsule);
    let wp12_resaved = serde_json::to_vec(&wp12).expect("resave wp12");
    let wp12_reloaded = parse_settings_json(&wp12_resaved).expect("reload wp12");
    assert_eq!(wp12_reloaded, wp12);

    // Unknown values still fall back to defaults safely.
    let unknown = parse_settings_json(
        br#"{"StorageAppearance":"Future","PowerModeAppearance":"Future","WirelessBatteryAppearance":"Future","NetSpeedAppearance":"Future"}"#,
    )
    .expect("parse unknown values");
    assert_eq!(
        unknown.storage_appearance.resolved(),
        StorageAppearance::Original
    );
    assert_eq!(
        unknown.power_mode_appearance.resolved(),
        PowerModeAppearance::GaugeLabel
    );
    assert_eq!(
        unknown.wireless_battery_appearance.resolved(),
        WirelessBatteryAppearance::Classic
    );
    assert_eq!(
        unknown.net_speed_appearance.resolved(),
        NetSpeedAppearance::Original
    );
}

#[test]
fn wireless_battery_device_alerts_validate_and_roundtrip() {
    let mut settings = DockSettings::default();
    settings
        .wireless_battery_device_alerts
        .insert("bt:mouse-01".to_owned(), -1);
    settings
        .wireless_battery_device_alerts
        .insert("bt:headset-02".to_owned(), 30);
    assert_eq!(settings.validate(), [] as [&str; 0]);

    let json = serde_json::to_string(&settings).expect("serialize");
    let back: DockSettings = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(
        back.wireless_battery_device_alerts.get("bt:mouse-01"),
        Some(&-1)
    );
    assert_eq!(
        back.wireless_battery_device_alerts.get("bt:headset-02"),
        Some(&30)
    );

    let mut bad = DockSettings::default();
    bad.wireless_battery_device_alerts
        .insert("bt:mouse-01".to_owned(), 15);
    assert!(bad.validate().contains(&"WirelessDeviceAlertsInvalid"));

    let mut dup = DockSettings::default();
    dup.wireless_battery_device_alerts
        .insert("bt:a".to_owned(), 10);
    dup.wireless_battery_device_alerts
        .insert("BT:A".to_owned(), 20);
    assert!(dup.validate().contains(&"WirelessDeviceAlertsInvalid"));
}
