use super::*;

const NOTHING_KNOWN: VisibilityInputs = VisibilityInputs {
    value_percent: None,
    active: None,
    battery: None,
    minute_of_day: 0,
};

fn load(personalization: Value) -> DockSettings {
    let mut value = serde_json::to_value(DockSettings::default()).expect("serialize defaults");
    value
        .as_object_mut()
        .expect("settings object")
        .insert("WidgetPersonalization".to_owned(), personalization);
    serde_json::from_value(value).expect("settings load")
}

fn group(members: &[&str]) -> WidgetGroup {
    WidgetGroup {
        members: members.iter().map(|id| (*id).to_owned()).collect(),
        ..WidgetGroup::default()
    }
}

fn rule(when: VisibilityTrigger, percent: u8) -> VisibilityRule {
    VisibilityRule {
        percent,
        ..VisibilityRule::new(when)
    }
}

#[test]
fn untouched_settings_keep_their_json_and_older_files_load_unchanged() {
    let defaults = DockSettings::default();
    let value = serde_json::to_value(&defaults).expect("serialize defaults");
    assert!(value.get("WidgetPersonalization").is_none());

    // A file written before the key existed.
    let loaded: DockSettings = serde_json::from_value(value).expect("load older file");
    assert_eq!(loaded, defaults);
    assert!(loaded.personalization.is_empty());
    assert!(!loaded.personalization.has_rules());
    assert!(loaded.widget_personal("clock").is_none());
}

#[test]
fn every_choice_survives_a_save_and_load() {
    let mut settings = DockSettings::default();
    let layout = ChipPartLayout::from_parts(
        &[
            ChipPart::Value,
            ChipPart::Icon,
            ChipPart::Graph,
            ChipPart::Text,
        ],
        &[ChipPart::Text],
    )
    .expect("layout with visible parts");
    settings.set_chip_part_layout("stats", Some(layout.clone()));
    settings.set_widget_expand("stats", true);
    settings.set_visibility_rule("battery", Some(rule(VisibilityTrigger::ValueBelow, 30)));
    settings.set_widget_glass("clock", WidgetGlass::new("#a1b2c3", 60));
    settings.personalization.groups = vec![group(&["Clock", "Weather"])];

    let json = serde_json::to_string(&settings).expect("serialize settings");
    let loaded: DockSettings = serde_json::from_str(&json).expect("load settings");
    assert_eq!(loaded.personalization, settings.personalization);

    let stats = loaded.widget_personal("stats").expect("stats choices");
    assert_eq!(stats.layout.as_ref(), Some(&layout));
    assert!(stats.expand);
    assert_eq!(
        loaded
            .widget_personal("clock")
            .and_then(|widget| widget.glass.as_ref())
            .and_then(WidgetGlass::rgb),
        Some((0xA1, 0xB2, 0xC3))
    );
    assert_eq!(loaded.widget_group_index("weather"), Some(0));
}

#[test]
fn clearing_the_last_choice_removes_the_widget_entry() {
    let mut settings = DockSettings::default();
    settings.set_widget_expand("clock", true);
    settings.set_widget_glass("clock", WidgetGlass::new("#000000", 10));
    settings.set_widget_expand("clock", false);
    assert!(settings.widget_personal("clock").is_some());
    settings.set_widget_glass("clock", None);
    assert_eq!(settings, DockSettings::default());

    settings.set_widget_expand("clock", true);
    settings.clear_widget_personal("clock");
    assert_eq!(settings, DockSettings::default());
}

#[test]
fn a_malformed_entry_never_rejects_the_rest_of_the_settings() {
    for broken in [
        Value::Null,
        serde_json::json!("text"),
        serde_json::json!([1, 2]),
        serde_json::json!({ "Widgets": 5, "Groups": "x", "PresetUndo": [] }),
    ] {
        assert!(load(broken).personalization.is_empty());
    }

    let loaded = load(serde_json::json!({
        "Widgets": {
            "Clock": { "Expand": "yes", "Glass": { "Color": "red" } },
            "Weather": { "Layout": { "Order": ["Value", "Sparkle"], "Hidden": 3 }, "Rule": 7 },
            "Battery": { "Rule": { "When": "ValueBelow", "Percent": 900 } },
            "SystemStats": { "Rule": { "When": "FullMoon" }, "Expand": true },
            "NotAWidget": { "Expand": true }
        },
        "Groups": [
            { "Members": ["Clock", 4, "NotAWidget", "Weather"] },
            "broken"
        ]
    }));
    assert!(loaded.widget_personal("clock").is_none());
    let weather = loaded.widget_personal("weather").expect("weather layout");
    assert_eq!(
        weather
            .layout
            .as_ref()
            .map(|layout| layout.visible().collect::<Vec<_>>()),
        Some(vec![ChipPart::Value])
    );
    assert!(weather.rule.is_none());
    // Out of the number's range: the default limit, not a truncated one.
    assert_eq!(
        loaded
            .widget_personal("battery")
            .and_then(|widget| widget.rule)
            .map(|rule| rule.percent),
        Some(DEFAULT_RULE_PERCENT)
    );
    let stats = loaded.widget_personal("stats").expect("stats entry");
    assert!(stats.expand && stats.rule.is_none());
    assert_eq!(loaded.personalization.widgets.len(), 3);
    assert_eq!(
        loaded.personalization.groups,
        vec![group(&["Clock", "Weather"])]
    );
}

#[test]
fn normalizing_applies_the_limits_and_keeps_a_widget_in_one_group() {
    let mut personalization = WidgetPersonalization::default();
    personalization.widgets.insert(
        "QuickSettings".to_owned(),
        WidgetPersonal {
            layout: Some(ChipPartLayout::default()),
            // The original order is not a choice worth storing.
            buttons: Some(QuickSettingsGroup::ALL),
            expand: true,
            // Quick Settings has no percentage.
            rule: Some(rule(VisibilityTrigger::ValueBelow, 30)),
            glass: None,
        },
    );
    personalization.widgets.insert(
        "Screenshot".to_owned(),
        WidgetPersonal {
            layout: Some(ChipPartLayout::default()),
            // Only Quick Settings has buttons to reorder.
            buttons: Some(PANEL_FIRST),
            expand: true,
            // Screenshot has no percentage.
            rule: Some(rule(VisibilityTrigger::ValueBelow, 30)),
            glass: None,
        },
    );
    personalization.widgets.insert(
        "Battery".to_owned(),
        WidgetPersonal {
            rule: Some(VisibilityRule {
                when: VisibilityTrigger::ValueBelow,
                percent: 0,
                start_minute: 5_000,
                end_minute: 0,
            }),
            ..WidgetPersonal::default()
        },
    );
    personalization.groups = vec![
        WidgetGroup {
            members: vec!["Clock".to_owned(), "Clock".to_owned(), "Weather".to_owned()],
            interval_seconds: 1,
        },
        group(&["Weather"]),
        WidgetGroup {
            members: vec!["Weather".to_owned(), "Battery".to_owned()],
            interval_seconds: 0,
        },
    ];
    personalization.normalize();

    let quick_settings = &personalization.widgets["QuickSettings"];
    assert!(quick_settings.layout.is_none() && quick_settings.buttons.is_none());
    assert!(quick_settings.expand);
    assert!(quick_settings.rule.is_none());

    let screenshot = &personalization.widgets["Screenshot"];
    assert_eq!(screenshot.layout, Some(ChipPartLayout::default()));
    assert!(screenshot.expand);
    assert!(screenshot.rule.is_none() && screenshot.buttons.is_none());
    let battery = personalization.widgets["Battery"]
        .rule
        .expect("battery rule");
    assert_eq!((battery.percent, battery.start_minute), (1, 1_439));
    assert_eq!(personalization.groups.len(), 2);
    assert_eq!(personalization.groups[0].members, ["Clock", "Weather"]);
    assert_eq!(
        personalization.groups[0].interval_seconds,
        MIN_ROTATION_SECONDS
    );
    assert_eq!(personalization.groups[1].members, ["Battery"]);
    assert_eq!(personalization.groups[1].interval_seconds, 0);

    let once = personalization.clone();
    personalization.normalize();
    assert_eq!(personalization, once);
}

#[test]
fn chip_parts_move_and_hide_without_ever_emptying_the_chip() {
    let mut layout = ChipPartLayout::default();
    assert!(!layout.move_part(ChipPart::Icon, false));
    assert!(!layout.move_part(ChipPart::Graph, true));
    assert!(layout.set_visible(ChipPart::Text, false));
    // A hidden part takes its state along when it moves.
    assert!(layout.move_part(ChipPart::Text, true));
    assert_eq!(
        layout.parts().collect::<Vec<_>>(),
        [
            (ChipPart::Icon, true),
            (ChipPart::Value, true),
            (ChipPart::Text, false),
            (ChipPart::Graph, true),
        ]
    );
    assert!(!layout.set_visible(ChipPart::Text, false));
    assert!(layout.set_visible(ChipPart::Icon, false));
    assert!(layout.set_visible(ChipPart::Graph, false));
    assert!(!layout.set_visible(ChipPart::Value, false));
    assert_eq!(layout.visible().collect::<Vec<_>>(), [ChipPart::Value]);

    assert!(ChipPartLayout::from_parts(&[ChipPart::Icon], &[ChipPart::Icon]).is_none());
    // A part this file does not know stays hidden instead of changing the chip.
    let partial = ChipPartLayout::from_parts(&[ChipPart::Value, ChipPart::Value], &[])
        .expect("one visible part");
    assert_eq!(partial.visible().collect::<Vec<_>>(), [ChipPart::Value]);
    assert_eq!(partial.parts().count(), ChipPart::ALL.len());
}

#[test]
fn a_rule_hides_only_on_evidence() {
    for when in VisibilityTrigger::ALL {
        if when != VisibilityTrigger::TimeRange {
            assert!(
                VisibilityRule::new(when).is_met(&NOTHING_KNOWN, false),
                "{when:?} hid a chip whose value is unknown"
            );
        }
    }
}

#[test]
fn percentage_rules_need_a_clear_change_to_hide_a_visible_chip() {
    let at = |value| VisibilityInputs {
        value_percent: Some(value),
        ..NOTHING_KNOWN
    };
    let below = rule(VisibilityTrigger::ValueBelow, 30);
    assert!(below.is_met(&at(29), false));
    assert!(!below.is_met(&at(30), false));
    // Already on the dock: stays until the value is clearly past the limit.
    assert!(below.is_met(&at(30 + RULE_HYSTERESIS_POINTS - 1), true));
    assert!(!below.is_met(&at(30 + RULE_HYSTERESIS_POINTS), true));

    let above = rule(VisibilityTrigger::ValueAbove, 80);
    assert!(!above.is_met(&at(80), false));
    assert!(above.is_met(&at(81), false));
    assert!(above.is_met(&at(81 - RULE_HYSTERESIS_POINTS), true));
    assert!(!above.is_met(&at(80 - RULE_HYSTERESIS_POINTS), true));
}

#[test]
fn battery_and_activity_rules_read_their_own_input() {
    let battery = |percent, plugged_in| VisibilityInputs {
        battery: Some(RuleBattery {
            percent,
            plugged_in,
        }),
        ..NOTHING_KNOWN
    };
    let low = rule(VisibilityTrigger::BatteryBelow, 30);
    assert!(low.is_met(&battery(12, true), false));
    assert!(!low.is_met(&battery(90, false), false));
    let unplugged = VisibilityRule::new(VisibilityTrigger::OnBattery);
    assert!(unplugged.is_met(&battery(90, false), false));
    assert!(!unplugged.is_met(&battery(90, true), true));
    let plugged = VisibilityRule::new(VisibilityTrigger::PluggedIn);
    assert!(plugged.is_met(&battery(90, true), false));
    assert!(!plugged.is_met(&battery(90, false), true));

    let active = VisibilityRule::new(VisibilityTrigger::Active);
    for state in [true, false] {
        let inputs = VisibilityInputs {
            active: Some(state),
            ..NOTHING_KNOWN
        };
        assert_eq!(active.is_met(&inputs, true), state);
    }
}

#[test]
fn a_time_window_may_cross_midnight() {
    let window = |start_minute, end_minute| VisibilityRule {
        start_minute,
        end_minute,
        ..VisibilityRule::new(VisibilityTrigger::TimeRange)
    };
    let shown = |rule: VisibilityRule, minute_of_day| {
        rule.is_met(
            &VisibilityInputs {
                minute_of_day,
                ..NOTHING_KNOWN
            },
            true,
        )
    };
    let day = window(9 * 60, 18 * 60);
    assert!(shown(day, 9 * 60) && shown(day, 18 * 60 - 1));
    assert!(!shown(day, 9 * 60 - 1) && !shown(day, 18 * 60));
    let night = window(22 * 60, 6 * 60);
    assert!(shown(night, 23 * 60) && shown(night, 0) && shown(night, 6 * 60 - 1));
    assert!(!shown(night, 6 * 60) && !shown(night, 12 * 60));
    assert!(shown(window(60, 60), 700));
}

#[test]
fn only_rules_a_widget_can_answer_are_stored() {
    let mut settings = DockSettings::default();
    settings.set_visibility_rule("clock", Some(rule(VisibilityTrigger::ValueBelow, 30)));
    settings.set_visibility_rule(
        "clock",
        Some(VisibilityRule::new(VisibilityTrigger::Active)),
    );
    assert!(settings.widget_personal("clock").is_none());
    settings.set_visibility_rule(
        "clock",
        Some(VisibilityRule::new(VisibilityTrigger::OnBattery)),
    );
    assert!(settings.personalization.has_rules());

    // Quick Settings has buttons instead of parts.
    settings.set_chip_part_layout("quicksettings", Some(ChipPartLayout::default()));
    assert!(settings.widget_personal("quicksettings").is_none());
    settings.set_widget_expand("quicksettings", true);
    let quick_settings = settings
        .widget_personal("quicksettings")
        .expect("quicksettings expand");
    assert!(quick_settings.layout.is_none() && quick_settings.expand);

    settings.set_widget_expand("screenshot", true);
    settings.set_chip_part_layout("screenshot", Some(ChipPartLayout::default()));
    let screenshot = settings
        .widget_personal("screenshot")
        .expect("screenshot layout");
    assert!(screenshot.layout.is_some() && screenshot.expand);

    assert!(reports_activity("media") && !reports_percentage("media"));
    assert!(reports_percentage("aiusage_claude"));
    assert!(reports_percentage("custom:disk"));
}

#[test]
fn special_widgets_store_only_supported_personalization_and_round_trip_json() {
    let cases = [
        ("media", true),
        ("quicksettings", false),
        ("screenshot", true),
        ("awake", true),
        ("bluetoothbattery", true),
        ("powermode", true),
        ("stopwatch", true),
        ("countdown", true),
        ("focus", true),
        ("filedrop", true),
    ];

    // Old settings JSON without personalization entries loads clean.
    let old_json = serde_json::to_string(&DockSettings::default()).expect("serialize defaults");
    let loaded_old: DockSettings = serde_json::from_str(&old_json).expect("load old settings");
    assert!(loaded_old.personalization.is_empty());
    for (id, _) in cases {
        assert!(loaded_old.widget_personal(id).is_none(), "{id}");
    }

    let mut layout = ChipPartLayout::default();
    assert!(layout.move_part(ChipPart::Icon, true));
    let mut settings = DockSettings::default();
    for (id, expect_layout) in cases {
        assert_eq!(supports_chip_layout(id), expect_layout, "{id} layout");
        assert_eq!(supports_button_order(id), !expect_layout, "{id} buttons");
        settings.set_chip_part_layout(id, Some(layout.clone()));
        settings.set_widget_expand(id, true);

        let stored = settings
            .widget_personal(id)
            .expect("stored personalization");
        assert_eq!(
            stored.layout.as_ref(),
            expect_layout.then_some(&layout),
            "{id}"
        );
        assert!(stored.expand, "{id}");
    }

    let json = serde_json::to_string(&settings).expect("serialize settings");
    let loaded: DockSettings = serde_json::from_str(&json).expect("load settings");
    assert_eq!(loaded.personalization, settings.personalization);
    for (id, expect_layout) in cases {
        let stored = loaded.widget_personal(id).expect("round-tripped entry");
        assert_eq!(
            stored.layout.as_ref(),
            expect_layout.then_some(&layout),
            "{id}"
        );
        assert!(stored.expand, "{id}");
    }
}

/// A Quick Settings order with the panel button at the start.
const PANEL_FIRST: QuickSettingsOrder = [
    QuickSettingsGroup::Panel,
    QuickSettingsGroup::NightLight,
    QuickSettingsGroup::WiFi,
    QuickSettingsGroup::Bluetooth,
];

#[test]
fn quick_settings_order_is_stored_only_when_changed_and_never_loses_a_button() {
    let mut settings = DockSettings::default();
    assert_eq!(settings.quick_settings_order(), QuickSettingsGroup::ALL);
    let untouched = serde_json::to_string(&settings).expect("serialize defaults");

    settings.set_quick_settings_order(PANEL_FIRST);
    let json = serde_json::to_string(&settings).expect("serialize order");
    let loaded: DockSettings = serde_json::from_str(&json).expect("load order");
    assert_eq!(loaded.quick_settings_order(), PANEL_FIRST);

    settings.set_quick_settings_order(QuickSettingsGroup::ALL);
    assert!(settings.widget_personal("quicksettings").is_none());
    assert_eq!(
        serde_json::to_string(&settings).expect("serialize reset"),
        untouched
    );

    // Unknown and repeated names are skipped, missing groups follow at the end.
    let read = |buttons: &str| {
        let json = format!(
            r#"{{"WidgetPersonalization":{{"Widgets":{{"QuickSettings":{{"Buttons":{buttons}}}}}}}}}"#
        );
        serde_json::from_str::<DockSettings>(&json).expect("load settings")
    };
    assert_eq!(
        read(r#"["Panel","Panel","Hotspot","NightLight"]"#).quick_settings_order(),
        PANEL_FIRST
    );
    for ignored in ["[]", "7", r#"["WiFi","Bluetooth"]"#] {
        let settings = read(ignored);
        assert!(
            settings.widget_personal("quicksettings").is_none(),
            "{ignored}"
        );
        assert_eq!(settings.quick_settings_order(), QuickSettingsGroup::ALL);
    }
}

#[test]
fn widget_glass_accepts_only_plain_hex_colors() {
    let glass = WidgetGlass::new(" #0a0b0c ", 250).expect("valid color");
    assert_eq!((glass.color.as_str(), glass.opacity), ("#0A0B0C", 100));
    for color in ["0A0B0C", "#ABC", "#GG0000", "#11223344", "#ééé", ""] {
        assert!(WidgetGlass::new(color, 40).is_none(), "{color:?}");
    }
}

#[test]
fn a_group_takes_one_place_that_does_not_move_with_its_turn() {
    let chips = ["weather", "clock", "todo", "battery"];
    // The first member of the list gives the place, not the first chip on the dock.
    let groups = [group(&["Todo", "Weather"])];
    let slots = |shown: Option<&str>| {
        rotation_slots(&chips, &groups, &[shown.map(str::to_owned)])
            .into_iter()
            .map(|slot| (chips[slot.chip], chips[slot.anchor], slot.group))
            .collect::<Vec<_>>()
    };
    let at_rest = [
        ("clock", "clock", None),
        ("todo", "todo", Some(0)),
        ("battery", "battery", None),
    ];
    assert_eq!(slots(None), at_rest);
    assert_eq!(slots(Some("gone")), at_rest);
    assert_eq!(
        slots(Some("weather")),
        [
            ("clock", "clock", None),
            ("weather", "todo", Some(0)),
            ("battery", "battery", None),
        ]
    );
}

#[test]
fn a_group_with_one_live_chip_is_a_plain_chip() {
    let chips = ["clock", "weather"];
    let groups = [group(&["Todo", "Weather"]), group(&["Battery"])];
    let slots = rotation_slots(&chips, &groups, &[]);
    assert_eq!(slots.len(), 2);
    assert!(slots.iter().all(|slot| slot.group.is_none()));
    assert_eq!(
        rotated_chip(&chips, &groups[0], Some("weather"), false),
        None
    );
}

#[test]
fn a_group_turns_in_the_order_of_its_list() {
    let chips = ["clock", "battery", "weather"];
    let members = group(&["Weather", "Clock", "Todo", "Battery"]);
    let next = |shown, backwards| rotated_chip(&chips, &members, shown, backwards);
    assert_eq!(next(Some("weather"), false), Some("clock"));
    assert_eq!(next(Some("clock"), false), Some("battery"));
    assert_eq!(next(Some("battery"), false), Some("weather"));
    assert_eq!(next(Some("weather"), true), Some("battery"));
    // Unknown state counts as the first member.
    assert_eq!(next(None, false), Some("clock"));
}
