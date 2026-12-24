use super::*;

fn rich_custom_settings() -> DockSettings {
    let mut settings = DockSettings::default();
    for id in [
        "Clock",
        "Weather",
        "Media",
        "Audio",
        "Focus",
        "Todo",
        "Email",
        "GitStatus",
        "AiUsageClaude",
        "DevLinear",
        "Twitch",
        "ClipboardHistory",
        "ScreenTime",
        "custom:my_sensor",
    ] {
        settings.set_widget_enabled(id, true);
    }
    settings.widget_order = vec![
        "Clock".to_owned(),
        "Weather".to_owned(),
        "custom:my_sensor".to_owned(),
        "Email".to_owned(),
    ];
    settings.dock_item_order = vec![
        "widget:Clock".to_owned(),
        "widget:Weather".to_owned(),
        "widget:custom:my_sensor".to_owned(),
    ];
    settings.global_widget_density = WidgetDensityMode::Full;
    settings.set_widget_density_per_widget(true);
    settings
        .widget_density_overrides
        .insert("Weather".to_owned(), WidgetDensityMode::Compact);
    settings.set_widget_glass("Weather", WidgetGlass::new("#112233", 55));
    settings.set_widget_expand("Weather", true);
    settings.set_visibility_rule(
        "Audio",
        Some(VisibilityRule::new(VisibilityTrigger::OnBattery)),
    );
    settings.personalization.groups.push(WidgetGroup {
        members: vec!["Weather".to_owned(), "Audio".to_owned()],
        interval_seconds: 20,
    });
    settings.personalization.groups.push(WidgetGroup {
        members: vec!["Todo".to_owned(), "Focus".to_owned()],
        interval_seconds: 30,
    });
    settings.weather_city = "Istanbul".to_owned();
    settings.theme_pack = "custom-pack".to_owned();
    settings
        .extra
        .insert("GitStatusRepoPath".to_owned(), serde_json::json!("C:/repo"));
    settings
}

#[test]
fn apply_then_undo_restores_default_settings_for_every_preset() {
    for preset in WidgetPreset::ALL {
        let original = DockSettings::default();
        let mut settings = original.clone();

        settings.apply_widget_preset(preset);
        assert_eq!(settings.applied_widget_preset(), Some(preset));
        assert!(settings.undo_widget_preset());
        assert_eq!(settings.applied_widget_preset(), None);
        assert_eq!(settings, original, "preset {preset:?} did not undo cleanly");
        assert!(!settings.undo_widget_preset());
    }
}

#[test]
fn apply_then_undo_restores_rich_custom_settings_for_every_preset() {
    for preset in WidgetPreset::ALL {
        let original = rich_custom_settings();
        let mut settings = original.clone();

        settings.apply_widget_preset(preset);
        assert_eq!(settings.applied_widget_preset(), Some(preset));
        assert!(settings.undo_widget_preset());
        assert_eq!(settings.applied_widget_preset(), None);
        assert_eq!(settings, original, "preset {preset:?} did not undo cleanly");
    }
}

#[test]
fn applying_two_presets_in_a_row_undoes_to_original_state() {
    let original = rich_custom_settings();
    let mut settings = original.clone();

    settings.apply_widget_preset(WidgetPreset::Gaming);
    assert_eq!(settings.applied_widget_preset(), Some(WidgetPreset::Gaming));
    settings.apply_widget_preset(WidgetPreset::Work);
    assert_eq!(settings.applied_widget_preset(), Some(WidgetPreset::Work));
    assert!(
        settings
            .personalization
            .preset_undo
            .as_ref()
            .is_some_and(|undo| {
                undo.before.personalization.preset_undo.is_none()
                    && undo
                        .applied
                        .as_ref()
                        .is_some_and(|applied| applied.personalization.preset_undo.is_none())
            })
    );

    assert!(settings.undo_widget_preset());
    assert_eq!(settings, original);
}

#[test]
fn keep_clears_undo_snapshot_and_disables_undo() {
    let mut settings = DockSettings::default();
    settings.apply_widget_preset(WidgetPreset::Minimal);
    assert_eq!(
        settings.applied_widget_preset(),
        Some(WidgetPreset::Minimal)
    );

    settings.keep_widget_preset();
    assert_eq!(settings.applied_widget_preset(), None);
    assert!(!settings.undo_widget_preset());
}

#[test]
fn account_and_tracking_widgets_are_never_newly_enabled() {
    for preset in WidgetPreset::ALL {
        let mut settings = DockSettings::default();
        settings.apply_widget_preset(preset);

        for &id in &SUPPORTED_WIDGET_IDS {
            if preset_needs_account(id) || matches!(id, "ScreenTime" | "ClipboardHistory") {
                assert!(
                    !settings.is_widget_enabled(id),
                    "preset {preset:?} newly enabled {id}"
                );
            }
        }
    }
}

#[test]
fn custom_widgets_and_order_lists_and_unrelated_personalization_are_preserved() {
    for preset in WidgetPreset::ALL {
        let original = rich_custom_settings();
        let mut settings = original.clone();
        settings.apply_widget_preset(preset);

        assert!(
            settings.is_widget_enabled("custom:my_sensor"),
            "preset {preset:?} disabled custom widget"
        );
        assert_eq!(settings.widget_order, original.widget_order);
        assert_eq!(settings.dock_item_order, original.dock_item_order);
        assert_eq!(settings.weather_city, original.weather_city);
        assert_eq!(settings.theme_pack, original.theme_pack);
        assert_eq!(
            settings.extra.get("GitStatusRepoPath"),
            original.extra.get("GitStatusRepoPath")
        );
        assert_eq!(
            settings.widget_personal("Weather"),
            original.widget_personal("Weather")
        );
    }
}

#[test]
fn enabled_is_subset_of_installed_and_settings_validate_after_apply() {
    for preset in WidgetPreset::ALL {
        for base in [DockSettings::default(), rich_custom_settings()] {
            let mut settings = base;
            settings.apply_widget_preset(preset);

            for enabled in &settings.enabled_widgets {
                assert!(
                    settings
                        .installed_widgets
                        .iter()
                        .any(|installed| installed.eq_ignore_ascii_case(enabled)),
                    "preset {preset:?}: enabled widget {enabled} missing from installed_widgets"
                );
            }
            assert_eq!(
                settings.validate(),
                Vec::<&str>::new(),
                "preset {preset:?} failed validate()"
            );
        }
    }
}

#[test]
fn json_round_trip_preserves_applied_preset_and_undo_snapshot() {
    let original = rich_custom_settings();
    let mut settings = original.clone();
    settings.apply_widget_preset(WidgetPreset::Streamer);

    let json = serde_json::to_string(&settings).expect("serialize settings");
    let mut loaded: DockSettings = serde_json::from_str(&json).expect("deserialize settings");
    assert_eq!(loaded.applied_widget_preset(), Some(WidgetPreset::Streamer));
    assert!(loaded.undo_widget_preset());
    assert_eq!(loaded, original);
}

#[test]
fn unknown_preset_name_in_json_only_drops_undo_snapshot() {
    let mut settings = rich_custom_settings();
    settings.apply_widget_preset(WidgetPreset::Gaming);
    let mut value = serde_json::to_value(&settings).expect("to_value");
    let undo = value
        .get_mut("WidgetPersonalization")
        .and_then(Value::as_object_mut)
        .and_then(|personalization| personalization.get_mut("PresetUndo"))
        .and_then(Value::as_object_mut)
        .expect("PresetUndo object");
    undo.insert(
        "Preset".to_owned(),
        Value::String("FutureUnknownPreset".to_owned()),
    );

    let loaded: DockSettings = serde_json::from_value(value).expect("deserialize settings");
    assert_eq!(loaded.applied_widget_preset(), None);
    assert_eq!(
        loaded.widget_personal("Weather"),
        settings.widget_personal("Weather")
    );
    assert_eq!(
        loaded.widget_personal("SystemStats"),
        settings.widget_personal("SystemStats")
    );
}

#[test]
fn preview_does_not_mutate_and_matches_apply_even_under_focus_mode() {
    let mut base = rich_custom_settings();
    base.focus_mode = true;
    let snapshot = base.clone();

    for preset in WidgetPreset::ALL {
        let preview = base.preview_widget_preset(preset);
        assert_eq!(base, snapshot, "preview mutated settings");

        let mut applied = base.clone();
        applied.apply_widget_preset(preset);

        for id in &preview.shown {
            assert!(!is_widget_configured_enabled(&base, id));
            assert!(is_widget_configured_enabled(&applied, id));
        }
        for id in &preview.hidden {
            assert!(is_widget_configured_enabled(&base, id));
            assert!(!is_widget_configured_enabled(&applied, id));
        }
        for id in &preview.restyled {
            assert!(is_widget_configured_enabled(&base, id));
            assert!(is_widget_configured_enabled(&applied, id));
            let changed = resolve_widget_density(&base, id) != resolve_widget_density(&applied, id)
                || base.widget_personal(id) != applied.widget_personal(id)
                || widget_group_for(&base, id) != widget_group_for(&applied, id);
            assert!(
                changed,
                "preset {preset:?}: {id} marked restyled without diff"
            );
        }
        assert!(applied.preview_widget_preset(preset).is_empty());
    }
}

#[test]
fn a_profile_keeps_the_widget_glass_and_hides_a_healthy_battery() {
    let mut settings = DockSettings::default();
    let glass = WidgetGlass::new("#112233", 55);
    settings.set_widget_glass("Battery", glass.clone());
    settings.apply_widget_preset(WidgetPreset::Minimal);

    let battery = settings.widget_personal("Battery").expect("battery style");
    assert_eq!(battery.glass, glass);
    let rule = battery.rule.expect("battery rule");
    assert_eq!(rule.when, VisibilityTrigger::BatteryBelow);
    let at = |percent| VisibilityInputs {
        battery: Some(RuleBattery {
            percent,
            plugged_in: false,
        }),
        ..VisibilityInputs::default()
    };
    assert!(rule.is_met(&at(29), false));
    assert!(!rule.is_met(&at(100), false));
}

#[test]
fn preset_specific_behaviors_match_specification() {
    let mut dev = rich_custom_settings();
    dev.apply_widget_preset(WidgetPreset::Developer);
    assert!(dev.is_widget_enabled("GitStatus"));
    assert!(dev.is_widget_enabled("DevLinear"));
    assert!(dev.is_widget_enabled("AiUsageClaude"));
    assert!(dev.is_widget_enabled("ClipboardHistory"));
    assert!(!dev.is_widget_enabled("ScreenTime"));
    assert!(dev.widget_personal("SystemStats").is_some_and(|p| p.expand));

    let mut work = rich_custom_settings();
    work.apply_widget_preset(WidgetPreset::Work);
    assert!(work.is_widget_enabled("Email"));
    assert!(!work.is_widget_enabled("Twitch"));
    // Non-conflicting user group [Weather, Audio] is kept; conflicting [Todo, Focus] is replaced.
    assert!(
        work.personalization
            .groups
            .iter()
            .any(|g| { g.members == vec!["Weather".to_owned(), "Audio".to_owned()] })
    );
    assert!(
        work.personalization
            .groups
            .iter()
            .any(|g| { g.members == vec!["Todo".to_owned(), "QuickNotes".to_owned()] })
    );
    assert!(
        !work
            .personalization
            .groups
            .iter()
            .any(|g| { g.members == vec!["Todo".to_owned(), "Focus".to_owned()] })
    );
}

#[test]
fn undo_keeps_widget_toggles_and_reordering_while_restoring_hidden_widgets() {
    let mut settings = rich_custom_settings();
    settings.apply_widget_preset(WidgetPreset::Work);

    // Enable a new widget, disable one that was on before and after, and reorder enabled_widgets.
    settings.set_widget_enabled("Stopwatch", true);
    settings.set_widget_enabled("Email", false);
    settings.enabled_widgets.swap(0, 1);

    assert!(settings.undo_widget_preset());
    assert_eq!(
        settings.enabled_widgets,
        vec![
            "Weather".to_owned(),
            "Media".to_owned(),
            "Audio".to_owned(),
            "Clock".to_owned(),
            "Focus".to_owned(),
            "Todo".to_owned(),
            "GitStatus".to_owned(),
            "AiUsageClaude".to_owned(),
            "DevLinear".to_owned(),
            "Twitch".to_owned(),
            "ClipboardHistory".to_owned(),
            "ScreenTime".to_owned(),
            "custom:my_sensor".to_owned(),
            "Stopwatch".to_owned(),
        ]
    );
    assert!(settings.is_widget_enabled("Stopwatch"));
    assert!(!settings.is_widget_enabled("Email"));
    assert!(!settings.is_widget_enabled("QuickNotes"));
    assert!(!settings.is_widget_enabled("Battery"));
}

#[test]
fn undo_does_not_bring_back_a_widget_removed_after_the_profile() {
    let mut settings = rich_custom_settings();
    settings.apply_widget_preset(WidgetPreset::Minimal);
    assert!(!settings.is_widget_enabled("ScreenTime"));
    settings
        .installed_widgets
        .retain(|id| !id.eq_ignore_ascii_case("ScreenTime"));

    assert!(settings.undo_widget_preset());
    let listed = |list: &[String]| list.iter().any(|id| id.eq_ignore_ascii_case("ScreenTime"));
    assert!(!listed(&settings.enabled_widgets));
    assert!(!listed(&settings.installed_widgets));
    assert!(settings.is_widget_enabled("Twitch"));
}

#[test]
fn undo_keeps_profile_added_widget_disabled_and_validates_for_every_preset() {
    let mut gaming = rich_custom_settings();
    gaming.apply_widget_preset(WidgetPreset::Gaming);
    gaming.set_widget_enabled("NetSpeed", false);
    gaming.set_widget_enabled("SystemStats", false);

    assert!(gaming.undo_widget_preset());
    assert!(!gaming.is_widget_enabled("NetSpeed"));
    assert!(!gaming.is_widget_enabled("SystemStats"));
    assert!(!gaming.show_system_stats_widget);

    for preset in WidgetPreset::ALL {
        for base in [DockSettings::default(), rich_custom_settings()] {
            let mut settings = base.clone();
            settings.apply_widget_preset(preset);

            if let Some(added) = settings
                .enabled_widgets
                .iter()
                .find(|id| {
                    !base
                        .enabled_widgets
                        .iter()
                        .any(|orig| orig.eq_ignore_ascii_case(id))
                })
                .cloned()
            {
                settings.set_widget_enabled(&added, false);
            }
            settings.set_widget_enabled("Stopwatch", true);

            assert!(settings.undo_widget_preset());
            assert!(settings.is_widget_enabled("Stopwatch"));
            for enabled in &settings.enabled_widgets {
                assert!(
                    settings
                        .installed_widgets
                        .iter()
                        .any(|installed| installed.eq_ignore_ascii_case(enabled)),
                    "preset {preset:?}: enabled widget {enabled} missing from installed_widgets"
                );
            }
            assert_eq!(
                settings.validate(),
                Vec::<&str>::new(),
                "preset {preset:?} failed validate() after undo"
            );
        }
    }
}

#[test]
fn undo_merges_density_and_overrides_independently() {
    let mut edited = rich_custom_settings();
    edited.apply_widget_preset(WidgetPreset::Gaming);
    edited.global_widget_density = WidgetDensityMode::Auto;
    edited
        .widget_density_overrides
        .insert("Clock".to_owned(), WidgetDensityMode::Full);

    assert!(edited.undo_widget_preset());
    assert_eq!(edited.global_widget_density, WidgetDensityMode::Auto);
    assert!(edited.widget_density_per_widget());
    assert_eq!(
        edited.widget_density_overrides.get("Weather"),
        Some(&WidgetDensityMode::Compact)
    );
    assert_eq!(
        edited.widget_density_overrides.get("Clock"),
        Some(&WidgetDensityMode::Full)
    );

    let mut untouched_global = rich_custom_settings();
    untouched_global.apply_widget_preset(WidgetPreset::Gaming);
    untouched_global
        .widget_density_overrides
        .insert("Clock".to_owned(), WidgetDensityMode::Compact);

    assert!(untouched_global.undo_widget_preset());
    assert_eq!(
        untouched_global.global_widget_density,
        WidgetDensityMode::Full
    );
    assert!(untouched_global.widget_density_per_widget());
    assert_eq!(
        untouched_global.widget_density_overrides.get("Clock"),
        Some(&WidgetDensityMode::Compact)
    );
}

#[test]
fn undo_merges_widget_personal_fields_independently() {
    let mut settings = DockSettings::default();
    settings.apply_widget_preset(WidgetPreset::Minimal);
    let glass = WidgetGlass::new("#224466", 70);
    settings.set_widget_glass("Battery", glass.clone());
    settings.set_widget_expand("Battery", true);

    assert!(settings.undo_widget_preset());
    let battery = settings
        .widget_personal("Battery")
        .expect("battery personal entry");
    assert_eq!(battery.glass, glass);
    assert!(battery.expand);
    assert_eq!(battery.rule, None);

    let mut edited_rule_settings = DockSettings::default();
    edited_rule_settings.apply_widget_preset(WidgetPreset::Minimal);
    let mut edited_rule = VisibilityRule::new(VisibilityTrigger::BatteryBelow);
    edited_rule.percent = 15;
    edited_rule_settings.set_visibility_rule("Battery", Some(edited_rule));

    assert!(edited_rule_settings.undo_widget_preset());
    assert_eq!(
        edited_rule_settings
            .widget_personal("Battery")
            .and_then(|personal| personal.rule),
        Some(edited_rule)
    );

    // The button order from before the profile returns; one chosen after it stays.
    let mut before = QuickSettingsGroup::ALL;
    before.swap(0, 3);
    let mut after = QuickSettingsGroup::ALL;
    after.reverse();
    for edited in [None, Some(after)] {
        let mut settings = DockSettings::default();
        settings.set_quick_settings_order(before);
        settings.apply_widget_preset(WidgetPreset::Minimal);
        if let Some(order) = edited {
            settings.set_quick_settings_order(order);
        }
        assert!(settings.undo_widget_preset());
        assert_eq!(settings.quick_settings_order(), edited.unwrap_or(before));
    }
}

#[test]
fn undo_merges_groups_respecting_edits_additions_and_free_members() {
    // Untouched profile group is removed, dropped user group returns, user-added group stays.
    let mut settings = rich_custom_settings();
    settings.apply_widget_preset(WidgetPreset::Work);
    let user_group = WidgetGroup {
        members: vec!["Clock".to_owned(), "Battery".to_owned()],
        interval_seconds: 25,
    };
    settings.personalization.groups.push(user_group.clone());

    assert!(settings.undo_widget_preset());
    assert_eq!(
        settings.personalization.groups,
        vec![
            WidgetGroup {
                members: vec!["Weather".to_owned(), "Audio".to_owned()],
                interval_seconds: 20,
            },
            WidgetGroup {
                members: vec!["Todo".to_owned(), "Focus".to_owned()],
                interval_seconds: 30,
            },
            user_group,
        ]
    );

    // Edited profile group stays; dropped 3-member group returns with only its free members.
    let mut partial = rich_custom_settings();
    partial.personalization.groups[1]
        .members
        .push("ScreenTime".to_owned());
    partial.apply_widget_preset(WidgetPreset::Work);
    partial.personalization.groups[1].interval_seconds = 45;

    assert!(partial.undo_widget_preset());
    assert_eq!(
        partial.personalization.groups,
        vec![
            WidgetGroup {
                members: vec!["Weather".to_owned(), "Audio".to_owned()],
                interval_seconds: 20,
            },
            WidgetGroup {
                members: vec!["Focus".to_owned(), "ScreenTime".to_owned()],
                interval_seconds: 30,
            },
            WidgetGroup {
                members: vec!["Todo".to_owned(), "QuickNotes".to_owned()],
                interval_seconds: 45,
            },
        ]
    );

    // Edited profile group leaves only one free member of a 2-member dropped group, so it is skipped.
    let mut skipped = rich_custom_settings();
    skipped.apply_widget_preset(WidgetPreset::Work);
    skipped.personalization.groups[1].interval_seconds = 45;

    assert!(skipped.undo_widget_preset());
    assert_eq!(
        skipped.personalization.groups,
        vec![
            WidgetGroup {
                members: vec!["Weather".to_owned(), "Audio".to_owned()],
                interval_seconds: 20,
            },
            WidgetGroup {
                members: vec!["Todo".to_owned(), "QuickNotes".to_owned()],
                interval_seconds: 45,
            },
        ]
    );
}

#[test]
fn applying_two_presets_with_edit_in_between_undoes_to_original_plus_edit() {
    let original = rich_custom_settings();
    let mut settings = original.clone();
    let clock_glass = WidgetGlass::new("#335577", 60);

    settings.apply_widget_preset(WidgetPreset::Gaming);
    settings.set_widget_enabled("Stopwatch", true);
    settings.set_widget_glass("Clock", clock_glass.clone());
    settings.apply_widget_preset(WidgetPreset::Work);

    assert_eq!(settings.applied_widget_preset(), Some(WidgetPreset::Work));
    assert!(settings.undo_widget_preset());

    let mut expected = original;
    expected.set_widget_enabled("Stopwatch", true);
    expected.set_widget_glass("Clock", clock_glass);
    assert_eq!(settings, expected);
}

#[test]
fn json_round_trip_keeps_applied_handles_legacy_undo_and_omits_default_key() {
    let default_value = serde_json::to_value(DockSettings::default()).expect("serialize default");
    assert!(default_value.get("WidgetPersonalization").is_none());

    let original = rich_custom_settings();
    let mut settings = original.clone();
    settings.apply_widget_preset(WidgetPreset::Streamer);

    let value = serde_json::to_value(&settings).expect("to_value");
    assert!(
        value
            .get("WidgetPersonalization")
            .and_then(|personalization| personalization.get("PresetUndo"))
            .and_then(|undo| undo.get("Applied"))
            .is_some_and(Value::is_object)
    );
    let mut loaded: DockSettings = serde_json::from_value(value).expect("from_value");
    assert!(
        loaded
            .personalization
            .preset_undo
            .as_ref()
            .is_some_and(|undo| undo.applied.is_some())
    );
    assert!(loaded.undo_widget_preset());
    assert_eq!(loaded, original);

    // Legacy JSON without `Applied` still computes it at undo time and preserves later edits.
    let mut legacy = rich_custom_settings();
    legacy.apply_widget_preset(WidgetPreset::Gaming);
    legacy.set_widget_enabled("Stopwatch", true);
    let battery_glass = WidgetGlass::new("#123456", 45);
    legacy.set_widget_glass("Battery", battery_glass.clone());

    let mut legacy_value = serde_json::to_value(&legacy).expect("to_value");
    legacy_value
        .get_mut("WidgetPersonalization")
        .and_then(Value::as_object_mut)
        .and_then(|personalization| personalization.get_mut("PresetUndo"))
        .and_then(Value::as_object_mut)
        .expect("PresetUndo object")
        .remove("Applied");

    let mut loaded_legacy: DockSettings =
        serde_json::from_value(legacy_value).expect("deserialize legacy");
    assert!(
        loaded_legacy
            .personalization
            .preset_undo
            .as_ref()
            .is_some_and(|undo| undo.applied.is_none())
    );
    assert!(loaded_legacy.undo_widget_preset());
    assert!(loaded_legacy.is_widget_enabled("Stopwatch"));
    assert_eq!(
        loaded_legacy
            .widget_personal("Battery")
            .and_then(|personal| personal.glass.clone()),
        battery_glass
    );
    assert_eq!(
        loaded_legacy
            .widget_personal("Battery")
            .and_then(|personal| personal.rule),
        None
    );
    assert_eq!(loaded_legacy.global_widget_density, WidgetDensityMode::Full);
}

#[test]
fn undo_leaves_settings_outside_snapshot_untouched() {
    let mut settings = rich_custom_settings();
    settings.apply_widget_preset(WidgetPreset::Developer);

    settings.weather_city = "Ankara".to_owned();
    settings.theme_pack = "night-pack".to_owned();
    settings.widget_order.push("Stopwatch".to_owned());
    settings.dock_item_order.push("widget:Stopwatch".to_owned());

    let expected_widget_order = settings.widget_order.clone();
    let expected_dock_item_order = settings.dock_item_order.clone();

    assert!(settings.undo_widget_preset());
    assert_eq!(settings.weather_city, "Ankara");
    assert_eq!(settings.theme_pack, "night-pack");
    assert_eq!(settings.widget_order, expected_widget_order);
    assert_eq!(settings.dock_item_order, expected_dock_item_order);
}
