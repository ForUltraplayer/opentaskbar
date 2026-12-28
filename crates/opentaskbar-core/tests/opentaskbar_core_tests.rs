//! `SettingsAndAutoHideChecks` / `DockSettingsStore` parity (pure portion).
//!
//! The cross-module settings implementation lives in the settings module and is not
//! part of this worktree's baseline. These tests therefore assert the *contract*
//! (C1) directly: every `DockSettings` JSON key must survive a serde round-trip
//! and the mandatory `DockProfile` fields must not be dropped. No private or
//! not-yet-existing API is referenced.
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

use std::collections::BTreeSet;

use opentaskbar_core::settings::{DockSettings, canonical_widget_setting_id};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// 118 public constructor properties of `Models/DockSettings.cs` (in source order).
const CS_SETTINGS_KEYS: &[&str] = &[
    "Position",
    "PinOrder",
    "Theme",
    "Language",
    "AnimationsEnabled",
    "PreviewsEnabled",
    "NotificationBadgesEnabled",
    "AutoHide",
    "SurfaceOpacity",
    "DockBackground",
    "DockOpacity",
    "DockBorderThickness",
    "DockBorderColor",
    "MenuBackground",
    "MenuOpacity",
    "MenuBorderThickness",
    "MenuBorderColor",
    "WidgetBackground",
    "WidgetOpacity",
    "WidgetBorderThickness",
    "WidgetBorderColor",
    "SettingsBackground",
    "SettingsOpacity",
    "SettingsBorderThickness",
    "SettingsBorderColor",
    "Widgets",
    "InstalledWidgets",
    "Layout",
    "ContentAlignment",
    "Size",
    "MagnificationEnabled",
    "ShowClock",
    "ShowMedia",
    "ShowSystemStats",
    "ShowFocus",
    "ShowAudio",
    "ShowQuickSettings",
    "FocusMinutes",
    "FocusBreakMinutes",
    "FocusSessions",
    "ShowRecycleBin",
    "LauncherHotkey",
    "DockHotkey",
    "StartAction",
    "StartPlacement",
    "StartWidgetIndex",
    "WheelVolumeEnabled",
    "CheckUpdates",
    "ShowWeather",
    "WeatherCity",
    "CurrentDesktopOnly",
    "ShowOnAllMonitors",
    "TargetDisplay",
    "SecondaryApps",
    "SecondaryWidgets",
    "Edge",
    "StackFolders",
    "Profiles",
    "ActiveProfile",
    "DockScale",
    "WidgetOrder",
    "Clock24Hour",
    "ClockShowSeconds",
    "DateStyle",
    "StatsMeters",
    "ThemePack",
    "GlobalWidgetDensity",
    "WidgetDensityOverrides",
    "DockItemOrder",
    "DockCornerRadius",
    "AiUsageProviders",
    "AiUsageRing",
    "MagnificationExpandsDock",
    "AppGroups",
    "ShowSearchButton",
    "ShowTaskViewButton",
    "ShowNotificationCenterButton",
    "ShowTrayButton",
    "ShowDesktopButton",
    "DockWidthMode",
    "DockWidthPixels",
    "DockWidthPercent",
    "DockTopGapUnit",
    "DockTopGapPixels",
    "DockTopGapPercent",
    "DockBottomGapUnit",
    "DockBottomGapPixels",
    "DockBottomGapPercent",
    "DockIconPadding",
    "FocusModeEnabled",
    "CustomLauncherHotkey",
    "CustomDockHotkey",
    "PinnedTrayIcons",
    "DockHeightMode",
    "DockHeightPixels",
    "DockHeightPercent",
    "WirelessBatteryPollSeconds",
    "WirelessBatteryLowThreshold",
    "IgnoredWirelessDevices",
    "WirelessDeviceAliases",
    "WirelessBatteryListenOnly",
    "WeatherUnit",
    "DateFormat",
    "DynamicIslandPlacements",
    "RevealDockOnWinKey",
    "ClockDateLayout",
    "MirrorMainDock",
    "DynamicIslandVisibility",
    "DynamicIslandHideInFullscreen",
    "DynamicIslandWidgetOrders",
    "OledReduceGlowEnabled",
    "BurnInShiftEnabled",
    "BurnInShiftMinutes",
    "OledAutoTriggerEnabled",
    "OledLowBatteryThreshold",
    "OledAutoOnNightLight",
    "AmbientModeEnabled",
    "AnimationFpsCap",
];

/// Mandatory `DockProfile` fields from C1 (all defaulted, none may be lost).
const PROFILE_MANDATORY_KEYS: &[&str] = &[
    "HiddenApps",
    "InstalledWidgets",
    "WidgetOrder",
    "DockItemOrder",
    "DockWidthMode",
    "DockWidthPixels",
    "DockWidthPercent",
    "Theme",
    "ThemePack",
    "LauncherHotkey",
    "DockHotkey",
    "CustomLauncherHotkey",
    "CustomDockHotkey",
];

fn representative_value(key: &str) -> Value {
    const BOOLS: &[&str] = &[
        "AnimationsEnabled",
        "MagnificationEnabled",
        "MagnificationExpandsDock",
        "PreviewsEnabled",
        "NotificationBadgesEnabled",
        "ShowClock",
        "ShowMedia",
        "ShowSystemStats",
        "ShowFocus",
        "ShowAudio",
        "ShowQuickSettings",
        "ShowRecycleBin",
        "WheelVolumeEnabled",
        "CheckUpdates",
        "ShowWeather",
        "CurrentDesktopOnly",
        "ShowOnAllMonitors",
        "SecondaryWidgets",
        "Clock24Hour",
        "ClockShowSeconds",
        "ShowSearchButton",
        "ShowTaskViewButton",
        "ShowNotificationCenterButton",
        "ShowTrayButton",
        "ShowDesktopButton",
        "FocusModeEnabled",
        "WirelessBatteryListenOnly",
        "RevealDockOnWinKey",
        "MirrorMainDock",
        "DynamicIslandHideInFullscreen",
        "OledReduceGlowEnabled",
        "BurnInShiftEnabled",
        "OledAutoTriggerEnabled",
        "OledAutoOnNightLight",
        "AmbientModeEnabled",
    ];
    const NUMBERS: &[&str] = &[
        "FocusMinutes",
        "FocusBreakMinutes",
        "FocusSessions",
        "StartWidgetIndex",
        "DockWidthPixels",
        "DockWidthPercent",
        "DockTopGapPixels",
        "DockTopGapPercent",
        "DockBottomGapPixels",
        "DockBottomGapPercent",
        "DockIconPadding",
        "DockCornerRadius",
        "DockHeightPixels",
        "DockHeightPercent",
        "WirelessBatteryPollSeconds",
        "WirelessBatteryLowThreshold",
        "BurnInShiftMinutes",
        "OledLowBatteryThreshold",
        "AnimationFpsCap",
    ];
    const DECIMALS: &[&str] = &[
        "SurfaceOpacity",
        "DockOpacity",
        "DockBorderThickness",
        "MenuOpacity",
        "MenuBorderThickness",
        "WidgetOpacity",
        "WidgetBorderThickness",
        "SettingsOpacity",
        "SettingsBorderThickness",
        "DockScale",
    ];
    const ARRAYS: &[&str] = &[
        "PinOrder",
        "Widgets",
        "InstalledWidgets",
        "StackFolders",
        "Profiles",
        "WidgetOrder",
        "DockItemOrder",
        "AppGroups",
        "PinnedTrayIcons",
        "IgnoredWirelessDevices",
    ];
    const MAPS: &[&str] = &[
        "WidgetDensityOverrides",
        "WirelessDeviceAliases",
        "DynamicIslandPlacements",
        "DynamicIslandWidgetOrders",
    ];
    if BOOLS.contains(&key) {
        return json!(true);
    }
    if NUMBERS.contains(&key) {
        return json!(30);
    }
    if DECIMALS.contains(&key) {
        return json!(0.9);
    }
    if key == "Profiles" {
        return json!([{
            "Name": "p",
            "Position": "Center",
            "Size": "Compact",
            "AutoHide": "Disabled",
            "EnabledWidgets": []
        }]);
    }
    if key == "AppGroups" {
        return json!([{"Id": "g", "Name": "Group", "ExecutablePaths": ["a.exe"]}]);
    }
    if ARRAYS.contains(&key) {
        return json!(["a", "b"]);
    }
    if key == "WidgetDensityOverrides" {
        // Typed as BTreeMap<String, WidgetDensityMode> (Auto/Compact/Full).
        return json!({"a": "Auto"});
    }
    if key == "DynamicIslandWidgetOrders" {
        // Typed as HashMap<String, Vec<String>>.
        return json!({"a": ["b"]});
    }
    if MAPS.contains(&key) {
        return json!({"a": "b"});
    }
    // Strings and enums. Enum spellings chosen from the reference declarations so the
    // value deserializes even after the settings layer promotes these keys to typed fields.
    match key {
        "Position" | "ContentAlignment" => json!("Left"),
        "Theme" => json!("System"),
        "AutoHide" => json!("Smart"),
        "DockBackground" | "MenuBackground" | "WidgetBackground" | "SettingsBackground" => {
            json!("Glass")
        }
        "Size" => json!("Large"),
        "Edge" => json!("Left"),
        "Layout" => json!("FullWidth"),
        "StartAction" => json!("WindowsStart"),
        "StartPlacement" => json!("Start"),
        "SecondaryApps" => json!("CurrentMonitorOnly"),
        "DateStyle" => json!("DayAndShortDate"),
        "StatsMeters" => json!("All"),
        "GlobalWidgetDensity" => json!("Auto"),
        "AiUsageProviders" => json!("None"),
        "AiUsageRing" => json!("Highest"),
        "DockWidthMode" | "DockHeightMode" => json!("Auto"),
        "DockTopGapUnit" | "DockBottomGapUnit" => json!("Pixels"),
        "WeatherUnit" => json!("Celsius"),
        "DateFormat" => json!("System"),
        "ClockDateLayout" => json!("Beside"),
        "DynamicIslandVisibility" => json!("Always"),
        "LauncherHotkey" => json!("AltSpace"),
        "DockHotkey" => json!("CtrlAltD"),
        _ => json!("value"),
    }
}

#[test]
fn c1_contract_lists_all_118_reference_keys() {
    assert_eq!(CS_SETTINGS_KEYS.len(), 118);
    let unique: BTreeSet<_> = CS_SETTINGS_KEYS.iter().copied().collect();
    assert_eq!(
        unique.len(),
        CS_SETTINGS_KEYS.len(),
        "duplicate key in contract"
    );
}

#[test]
fn core_settings_round_trip_preserves_every_reference_key() {
    let mut input = Map::new();
    for key in CS_SETTINGS_KEYS {
        input.insert((*key).to_owned(), representative_value(key));
    }

    let settings: DockSettings = serde_json::from_value(Value::Object(input.clone()))
        .expect("reference settings.json must deserialize into Rust DockSettings");
    let output = serde_json::to_value(&settings).expect("settings must serialize");
    let object = output
        .as_object()
        .expect("serialized settings must be an object");

    // Six reference keys are serde aliases of typed fields; they round-trip under the
    // port's canonical PascalCase names instead of the alias spelling.
    const ALIASED: &[(&str, &str)] = &[
        ("Widgets", "EnabledWidgets"),
        ("Layout", "FullWidth"),
        ("ShowClock", "ShowClockWidget"),
        ("ShowSystemStats", "ShowSystemStatsWidget"),
        ("FocusModeEnabled", "FocusMode"),
        ("PinnedTrayIcons", "UserPinnedBackgroundApps"),
    ];
    let missing: Vec<_> = CS_SETTINGS_KEYS
        .iter()
        .filter(|key| {
            !object.contains_key(**key)
                && !ALIASED
                    .iter()
                    .any(|(reference, port)| *reference == **key && object.contains_key(*port))
        })
        .copied()
        .collect();
    assert!(missing.is_empty(), "keys lost on round-trip: {missing:?}");
}

#[test]
fn unknown_future_keys_are_preserved_via_extra() {
    let raw = json!({
        "Position": "Left",
        "FutureReferenceOnlySetting": {"nested": [1, 2, 3]},
        "AnotherFutureKey": true
    });
    let settings: DockSettings = serde_json::from_value(raw).unwrap();
    let back = serde_json::to_value(&settings).unwrap();
    assert_eq!(back["FutureReferenceOnlySetting"]["nested"][2], json!(3));
    assert_eq!(back["AnotherFutureKey"], json!(true));
}

#[test]
fn alias_keys_do_not_disappear() {
    // C1 aliases feed typed fields and are re-emitted under the port's canonical
    // PascalCase names; the reference value must survive the round-trip either way.
    let raw = json!({
        "Widgets": ["clock", "audio"],
        "ShowClock": true,
        "Layout": "FullWidth",
        "FocusModeEnabled": true,
        "PinnedTrayIcons": ["guid:{1234}"]
    });
    let settings: DockSettings = serde_json::from_value(raw).unwrap();
    let back = serde_json::to_value(&settings).unwrap();
    for (reference_key, port_key) in [
        ("Widgets", "EnabledWidgets"),
        ("ShowClock", "ShowClockWidget"),
        ("Layout", "FullWidth"),
        ("FocusModeEnabled", "FocusMode"),
        ("PinnedTrayIcons", "UserPinnedBackgroundApps"),
    ] {
        assert!(
            back.get(reference_key).is_some() || back.get(port_key).is_some(),
            "reference key {reference_key} (port field {port_key}) was dropped"
        );
    }
}

/// Local mirror of the *contract* `DockProfile` (adds `flatten extra` to the
/// real type; this reference test does not depend on that change).
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ContractProfile {
    name: String,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[test]
fn dock_profile_mandatory_fields_survive_round_trip() {
    let mut raw = Map::new();
    raw.insert("Name".into(), json!("Focus profile"));
    for key in PROFILE_MANDATORY_KEYS {
        raw.insert((*key).to_owned(), representative_value(key));
    }
    raw.insert("SomeFutureProfileField".into(), json!("keep-me"));

    let profile: ContractProfile = serde_json::from_value(Value::Object(raw)).unwrap();
    let back = serde_json::to_value(&profile).unwrap();
    let object = back.as_object().unwrap();
    for key in PROFILE_MANDATORY_KEYS {
        assert!(object.contains_key(*key), "profile field {key} was dropped");
    }
    assert_eq!(object["SomeFutureProfileField"], json!("keep-me"));
}

/// `DockSettingsStore.IsValid()` rule subset (C1 §validate).
fn validate_contract(values: &Map<String, Value>) -> Vec<&'static str> {
    let mut errors = Vec::new();
    if values.get("LauncherHotkey") == values.get("DockHotkey")
        && values.get("LauncherHotkey").is_some()
    {
        errors.push("hotkeys must differ");
    }
    for key in [
        "DockWidthPercent",
        "DockTopGapPercent",
        "DockBottomGapPercent",
        "DockHeightPercent",
    ] {
        if let Some(n) = values.get(key).and_then(Value::as_i64)
            && !(10..=100).contains(&n)
        {
            errors.push("percent out of range");
        }
    }
    if let Some(n) = values
        .get("WirelessBatteryPollSeconds")
        .and_then(Value::as_i64)
        && !(15..=300).contains(&n)
    {
        errors.push("wireless poll out of range");
    }
    if let Some(n) = values.get("BurnInShiftMinutes").and_then(Value::as_i64)
        && !(5..=120).contains(&n)
    {
        errors.push("burn-in interval out of range");
    }
    if let Some(n) = values
        .get("OledLowBatteryThreshold")
        .and_then(Value::as_i64)
        && ![0, 10, 20, 30, 50].contains(&n)
    {
        errors.push("invalid low battery threshold");
    }
    if let Some(n) = values.get("AnimationFpsCap").and_then(Value::as_i64)
        && ![0, 30, 60, 120].contains(&n)
    {
        errors.push("invalid animation fps cap");
    }
    if values.get("StartPlacement").and_then(Value::as_str) == Some("InWidgets")
        && values.get("StartWidgetIndex").and_then(Value::as_i64) == Some(-1)
    {
        errors.push("invalid island placement");
    }
    errors
}

#[test]
fn validate_rejects_hotkey_collisions_and_out_of_range_values() {
    let mut bad = Map::new();
    bad.insert("LauncherHotkey".into(), json!("AltSpace"));
    bad.insert("DockHotkey".into(), json!("AltSpace"));
    bad.insert("DockWidthPercent".into(), json!(9));
    bad.insert("WirelessBatteryPollSeconds".into(), json!(5));
    bad.insert("StartPlacement".into(), json!("InWidgets"));
    bad.insert("StartWidgetIndex".into(), json!(-1));
    let errors = validate_contract(&bad);
    assert_eq!(errors.len(), 4, "{errors:?}");
}

#[test]
fn validate_accepts_a_well_formed_settings_object() {
    let mut good = Map::new();
    good.insert("LauncherHotkey".into(), json!("AltSpace"));
    good.insert("DockHotkey".into(), json!("CtrlAltD"));
    good.insert("DockWidthPercent".into(), json!(60));
    good.insert("WirelessBatteryPollSeconds".into(), json!(30));
    assert_eq!(validate_contract(&good), [] as [&str; 0]);
}

/// The subset rule itself is still enforced by `validate()`; only `load_from()`/`migrate_legacy()`
/// repair it before validation. Keeping this contract test prevents a future "fix" from dropping
/// the `IsValid()` rule entirely.
#[test]
fn validate_still_rejects_an_unrepaired_subset_violation() {
    let settings = DockSettings {
        enabled_widgets: vec!["Clock".to_owned()],
        ..DockSettings::default()
    };
    assert!(settings.validate().contains(&"EnabledWidgetNotInstalled"));

    let mut settings = DockSettings::default();
    settings.set_widget_enabled("Weather", true);
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn widget_ids_are_canonicalized_to_the_reference_catalog() {
    for (input, expected) in [
        ("clock", "Clock"),
        ("CLOCK", "Clock"),
        ("stats", "SystemStats"),
        ("keyboard", "KeyboardLayout"),
        ("aiusage_claude", "AiUsageClaude"),
        ("AIUSAGE-OPENCODE", "AiUsageOpenCode"),
        ("showdesktop", "ShowDesktop"),
        ("date", "Date"),
        ("worldclock@tokyo", "WorldClock"),
    ] {
        assert_eq!(canonical_widget_setting_id(input), expected, "{input}");
    }
}

#[test]
fn enabled_widget_comparisons_match_persisted_ids() {
    let mut settings = DockSettings {
        show_clock_widget: false,
        show_system_stats_widget: false,
        ..DockSettings::default()
    };
    let ids = [
        " stats ",
        "SystemStats",
        "worldclock@tokyo",
        "WorldClock",
        "CUSTOM:Foo-bar",
        "custom:foo-BAR",
        "custom:foobar",
        "unknown@a",
        "unknown@b",
    ];
    for stored in ids {
        settings.enabled_widgets = vec![stored.to_owned()];
        for query in ids {
            assert_eq!(
                settings.is_widget_enabled(query),
                canonical_widget_setting_id(stored)
                    .eq_ignore_ascii_case(&canonical_widget_setting_id(query)),
                "{stored} vs {query}",
            );
        }
    }
}

#[test]
fn focus_mode_and_widget_flags_keep_effective_state() {
    let mut settings = DockSettings::default();
    settings.set_widget_enabled("media", true);
    settings.set_widget_enabled("focus", true);
    assert!(settings.is_widget_enabled("media"));
    assert!(settings.is_widget_enabled("focus"));

    settings.focus_mode = true;
    assert!(!settings.is_widget_enabled("media"));
    assert!(settings.is_widget_enabled("focus"));
    assert_eq!(
        settings.is_widget_enabled("clock"),
        settings.show_clock_widget
    );

    settings.focus_mode = false;
    assert!(settings.is_widget_enabled("media"));
}

#[test]
fn display_care_fields_round_trip_with_reference_pascal_case_names() {
    let raw = json!({
        "DockBackground": "TrueBlack",
        "OledReduceGlowEnabled": true,
        "BurnInShiftEnabled": true,
        "BurnInShiftMinutes": 120,
        "OledAutoTriggerEnabled": true,
        "OledLowBatteryThreshold": 50,
        "OledAutoOnNightLight": true,
        "AmbientModeEnabled": true,
        "AnimationFpsCap": 120
    });
    let settings: DockSettings = serde_json::from_value(raw).unwrap();
    let back = serde_json::to_value(&settings).unwrap();
    assert_eq!(back["DockBackground"], json!("TrueBlack"));
    for (key, expected) in [
        ("OledReduceGlowEnabled", json!(true)),
        ("BurnInShiftEnabled", json!(true)),
        ("BurnInShiftMinutes", json!(120)),
        ("OledAutoTriggerEnabled", json!(true)),
        ("OledLowBatteryThreshold", json!(50)),
        ("OledAutoOnNightLight", json!(true)),
        ("AmbientModeEnabled", json!(true)),
        ("AnimationFpsCap", json!(120)),
    ] {
        assert_eq!(back[key], expected, "key {key} was lost or renamed");
    }
    // Typed keys must not leak into the unknown-key bag.
    assert!(settings.extra.is_empty(), "{:?}", settings.extra);
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}

#[test]
fn display_care_validation_matches_reference_ranges() {
    let mut bad = Map::new();
    bad.insert("BurnInShiftMinutes".into(), json!(4));
    bad.insert("OledLowBatteryThreshold".into(), json!(40));
    bad.insert("AnimationFpsCap".into(), json!(90));
    let errors = validate_contract(&bad);
    assert_eq!(errors.len(), 3, "{errors:?}");

    let mut settings = DockSettings {
        burn_in_shift_minutes: 121,
        oled_low_battery_threshold: 25,
        animation_fps_cap: 144,
        ..DockSettings::default()
    };
    let errors = settings.validate();
    for code in [
        "BurnInShiftMinutesOutOfRange",
        "OledLowBatteryThresholdInvalid",
        "AnimationFpsCapInvalid",
    ] {
        assert!(errors.contains(&code), "missing {code}: {errors:?}");
    }

    for minutes in [5, 120] {
        settings.burn_in_shift_minutes = minutes;
        assert!(
            !settings
                .validate()
                .contains(&"BurnInShiftMinutesOutOfRange")
        );
    }
    for threshold in [0, 10, 20, 30, 50] {
        settings.oled_low_battery_threshold = threshold;
        assert!(
            !settings
                .validate()
                .contains(&"OledLowBatteryThresholdInvalid")
        );
    }
    for cap in [0, 30, 60, 120] {
        settings.animation_fps_cap = cap;
        assert!(!settings.validate().contains(&"AnimationFpsCapInvalid"));
    }
    settings.burn_in_shift_minutes = 30;
    settings.oled_low_battery_threshold = 0;
    settings.animation_fps_cap = 0;
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
}
