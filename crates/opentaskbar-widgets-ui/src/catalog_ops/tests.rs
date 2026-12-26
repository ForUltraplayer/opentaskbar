use super::*;

#[test]
fn changing_the_last_ring_in_the_active_map_keeps_its_priority() {
    for key in ["AiUsageRingOverrides", "ai_usage_ring_overrides"] {
        let mut settings = DockSettings {
            ai_usage_ring: AiUsageRing::Session,
            ..Default::default()
        };
        settings
            .extra
            .insert(key.into(), serde_json::json!({"opencode": "Weekly"}));
        settings.extra.insert(
            "ai-usage-ring-overrides".into(),
            serde_json::json!({"claude": "Weekly"}),
        );
        for ring in [Some(AiUsageRing::Highest), None] {
            set_ai_usage_ring_override(&mut settings, "opencode", ring);
            assert_eq!(
                crate::resolved_ai_usage_ring(&settings, "opencode"),
                ring.unwrap_or(AiUsageRing::Session),
                "{key} {ring:?}"
            );
            assert_eq!(
                crate::resolved_ai_usage_ring(&settings, "claude"),
                AiUsageRing::Session,
                "{key} {ring:?}"
            );
        }
        assert_eq!(
            settings.extra["ai-usage-ring-overrides"],
            serde_json::json!({"claude": "Weekly"})
        );
    }
}

#[test]
fn ring_edits_clear_shadowed_aliases_and_preserve_other_providers() {
    let mut settings = DockSettings::default();
    settings.extra.insert(
        "ai-usage-ring-overrides".into(),
        serde_json::json!({"claude": "Session", "future": "custom"}),
    );
    settings.extra.insert(
        "AiUsageRingOverrides".into(),
        serde_json::json!({"AiUsageClaude": "Session", "codex": "Highest"}),
    );

    set_ai_usage_ring_override(&mut settings, "claude", Some(AiUsageRing::Weekly));
    assert_eq!(
        crate::resolved_ai_usage_ring(&settings, "aiusage_claude"),
        AiUsageRing::Weekly
    );
    assert_eq!(
        settings.extra["AiUsageRingOverrides"],
        serde_json::json!({"aiusage_claude": "Weekly", "codex": "Highest"})
    );
    set_ai_usage_ring_override(&mut settings, "aiusage_claude", None);
    assert_eq!(
        settings.extra["AiUsageRingOverrides"],
        serde_json::json!({"codex": "Highest"})
    );
    assert_eq!(
        settings.extra["ai-usage-ring-overrides"],
        serde_json::json!({"future": "custom"})
    );
}

#[test]
fn compact_id_and_cached_value_reader_share_one_rule() {
    assert_eq!(compact_id("AiUsage_Claude"), compact_id("aiusage-claude"));
    let root = serde_json::json!({"WeatherCity": "Izmir", "ExtraNum": 7});
    assert_eq!(
        setting_value_from(&root, "weather_city").and_then(|v| v.as_str().map(str::to_owned)),
        Some("Izmir".to_owned())
    );
    assert_eq!(
        setting_value_from(&root, "extra-num").and_then(|v| v.as_i64()),
        Some(7)
    );
    assert!(setting_value_from(&root, "missing").is_none());
}

#[test]
fn settings_helper_reads_typed_and_extra_keys() {
    let mut s = DockSettings::default();
    s.extra.insert("ProbeBool".into(), serde_json::json!(true));
    s.extra.insert("ProbeNum".into(), serde_json::json!(42));
    assert!(setting_bool(&s, "ProbeBool", false));
    assert_eq!(setting_i64(&s, "ProbeNum", 0), 42);
    // Typed key is read through the same catalog helper as the extra JSON keys.
    s.weather_city = "Istanbul".to_owned();
    assert_eq!(setting_str(&s, "weather_city").as_deref(), Some("Istanbul"));
}

#[test]
fn optional_widget_settings_match_the_serialized_lookup() {
    let mut settings = DockSettings::default();
    let root = serde_json::to_value(&settings).unwrap_or_default();
    for key in [
        "PrayerCompactMode",
        "PrayerCountdownHours",
        "NetSpeedCompactMode",
        "NetSpeedPerAppUsage",
        "QuickNotesShowTitle",
        TWITCH_CHANNELS_SETTING,
        KICK_CHANNELS_SETTING,
    ] {
        assert_eq!(
            setting_value(&settings, key),
            setting_value_from(&root, key)
        );
        settings
            .extra
            .insert(key.to_ascii_lowercase(), serde_json::json!(true));
        assert!(setting_bool(&settings, key, false));
    }
}

#[test]
fn typed_authority_keys_win_over_stale_extra_copies() {
    use opentaskbar_core::settings::{AiUsageRing, TemperatureUnit};

    let mut s = DockSettings {
        weather_unit: TemperatureUnit::Fahrenheit,
        wireless_battery_listen_only: true,
        ignored_wireless_devices: vec!["mouse".to_owned()],
        ai_usage_ring: AiUsageRing::Weekly,
        ..Default::default()
    };
    // Stale legacy `extra` copies of the same keys must never shadow the
    // typed fields (core load retires them; the bridge is the second line).
    s.extra
        .insert("WeatherUnit".into(), serde_json::json!("Celsius"));
    s.extra
        .insert("WirelessBatteryListenOnly".into(), serde_json::json!(false));
    s.extra.insert(
        "IgnoredWirelessDevices".into(),
        serde_json::json!(["stale"]),
    );
    s.extra
        .insert("AiUsageRing".into(), serde_json::json!("Session"));

    assert_eq!(
        setting_str(&s, "WeatherUnit").as_deref(),
        Some("Fahrenheit")
    );
    assert!(setting_bool(&s, "WirelessBatteryListenOnly", false));
    assert_eq!(setting_string_list(&s, "IgnoredWirelessDevices"), ["mouse"]);
    assert_eq!(setting_str(&s, "AiUsageRing").as_deref(), Some("Weekly"));
    // The effective weather unit follows the typed field, not the stale copy.
    assert_eq!(
        super::super::island::weather_unit(&s),
        TemperatureUnit::Fahrenheit
    );
}

#[test]
fn enabling_a_widget_updates_the_catalog_view() {
    let mut s = DockSettings::default();
    s.set_widget_enabled("aiusage_claude", true);
    assert!(
        crate::active_widgets(&s)
            .iter()
            .any(|w| w.id == "aiusage_claude"),
        "an installed+enabled widget must be active in the dock"
    );

    // Disabling removes it from the active catalog view.
    s.set_widget_enabled("aiusage_claude", false);
    assert!(
        !crate::active_widgets(&s)
            .iter()
            .any(|w| w.id == "aiusage_claude")
    );
}
