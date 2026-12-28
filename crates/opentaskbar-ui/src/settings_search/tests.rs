use super::*;

fn hit_ids<'a>(entries: &[&'a SettingsSearchEntry]) -> Vec<&'a str> {
    entries.iter().map(|entry| entry.row_id.as_str()).collect()
}

/// Settings under which every conditionally rendered row is on screen:
/// side dock with explicit sizes, in-widgets start button, general density
/// scope with an active widget, and non-empty animation effects.
fn all_visible_settings() -> DockSettings {
    let mut settings = DockSettings::default();
    settings.edge = DockEdge::Left;
    settings.dock_width_mode = opentaskbar_core::settings::DockWidthMode::Pixels;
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

fn full_catalog() -> Vec<SettingsSearchEntry> {
    catalog(&all_visible_settings(), true, &fake_widgets(), true)
}

fn fake_widgets() -> Vec<SearchWidgetRef> {
    vec![
        SearchWidgetRef {
            id: "brightness".to_owned(),
            name: "Brightness".to_owned(),
            category: "System".to_owned(),
            category_label: "System".to_owned(),
        },
        SearchWidgetRef {
            id: "clock".to_owned(),
            name: "Clock".to_owned(),
            category: "Time".to_owned(),
            category_label: "Time".to_owned(),
        },
    ]
}

fn fixture() -> Vec<SettingsSearchEntry> {
    vec![
        SettingsSearchEntry::new(
            SettingsPage::Dock,
            "DockAlignment",
            "Layout",
            "position edge bottom left right",
        ),
        SettingsSearchEntry::new(
            SettingsPage::Themes,
            "Animations",
            "Effects",
            "motion transitions",
        ),
    ]
}

#[test]
fn empty_query_returns_nothing() {
    assert_eq!(search(&fixture(), "  ").len(), 0);
}

#[test]
fn normalizing_ascii_only_folds_the_appended_text() {
    let ascii: String = (0u8..=127).map(char::from).collect();
    let mut out = String::from("ÖNCE 前缀 ");
    normalize_into(&ascii, &mut out);
    normalize_into("", &mut out);
    assert_eq!(out, format!("ÖNCE 前缀 {}", ascii.to_ascii_lowercase()));

    out.clear();
    normalize_into("ICON ", &mut out);
    normalize_into("Iİıi\u{307} Ş", &mut out);
    normalize_into(" DOCK", &mut out);
    assert_eq!(out, "icon iiii ş dock");
}

#[test]
fn all_terms_must_match() {
    let entries = fixture();
    let hits = search(&entries, "dock bottom");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, loc::t(loc::Key::DockAlignment));
    assert_eq!(search(&entries, "bottom effects").len(), 0);
}

#[test]
fn every_entry_has_a_stable_row_id() {
    let catalog = full_catalog();
    assert!(catalog.iter().all(|entry| !entry.row_id.is_empty()));
    // The two opacity controls live in different sections, so they need distinct ids.
    let opacity: Vec<&str> = catalog
        .iter()
        .filter(|entry| entry.row_id.starts_with("SurfaceOpacityLabel"))
        .map(|entry| entry.row_id.as_str())
        .collect();
    assert!(opacity.contains(&"SurfaceOpacityLabel:Dock"));
    assert!(opacity.contains(&"SurfaceOpacityLabel:Surfaces"));
    // Widget results point at their card, not at a locale key.
    assert!(
        catalog
            .iter()
            .any(|entry| entry.widget_filter.is_some() && entry.row_id.starts_with("widget-"))
    );
}

#[test]
fn explicit_row_id_overrides_locale_key() {
    let entry = SettingsSearchEntry::with_row_id(
        SettingsPage::Themes,
        "SurfaceOpacityLabel",
        "SectionTheme",
        "opacity",
        "SurfaceOpacityLabel:Dock",
    );
    assert_eq!(entry.row_id, "SurfaceOpacityLabel:Dock");
    assert_eq!(
        SettingsSearchEntry::new(SettingsPage::Dock, "DockAlignment", "Layout", "alignment").row_id,
        "DockAlignment"
    );
}

#[test]
fn moved_rows_route_to_their_new_page_and_section() {
    let catalog = full_catalog();
    // (row_id, expected page, expected section locale key)
    let expected: &[(&str, SettingsPage, &str)] = &[
        (
            "LauncherHotkey",
            SettingsPage::Preferences,
            "SectionHotkeys",
        ),
        (
            "DynamicIslandSurface",
            SettingsPage::DynamicIsland,
            "Appearance",
        ),
        (
            "DynamicIslandOpacity",
            SettingsPage::DynamicIsland,
            "Appearance",
        ),
        (
            "DynamicIslandUseTheme",
            SettingsPage::DynamicIsland,
            "Appearance",
        ),
        (
            "DynamicIslandBackground",
            SettingsPage::DynamicIsland,
            "Appearance",
        ),
        ("DockAlignment", SettingsPage::Dock, "SectionDockPosition"),
        ("DockSize", SettingsPage::Dock, "SectionDockSizeScale"),
        ("DockBottomGap", SettingsPage::Dock, "SectionDockSpacing"),
        ("StartPlacement", SettingsPage::Dock, "SectionInteractions"),
        (
            "StartWidgetIndex",
            SettingsPage::Dock,
            "SectionInteractions",
        ),
        ("ShowStartButton", SettingsPage::Dock, "SectionInteractions"),
        ("Language", SettingsPage::Preferences, "SectionSystem"),
        (
            "ReplaceWindowsTaskbar",
            SettingsPage::Preferences,
            "SectionSystem",
        ),
        (
            "DynamicIslandFollowMouse",
            SettingsPage::Displays,
            "DisplaySelectedHeading",
        ),
        (
            "CurrentDesktopOnly",
            SettingsPage::Displays,
            "DisplayDockBehaviorHeading",
        ),
    ];
    for &(row_id, page, section_key) in expected {
        let entry = catalog
            .iter()
            .find(|entry| entry.row_id == row_id)
            .unwrap_or_else(|| panic!("missing search entry {row_id}"));
        assert_eq!(entry.page, page, "{row_id} must route to {page:?}");
        assert_eq!(
            entry.section,
            loc::t(section_key),
            "{row_id} section must be the real card title {section_key}"
        );
    }
}

#[test]
fn new_start_placement_and_brush_picker_rows_are_searchable() {
    let catalog = full_catalog();
    for row_id in ["StartPlacement", "StartWidgetIndex", "ThemeBrushPicker"] {
        assert!(
            catalog.iter().any(|entry| entry.row_id == row_id),
            "missing search entry {row_id}"
        );
    }
    let hits = search(&catalog, "start placement");
    assert!(hits.iter().any(|entry| entry.row_id == "StartPlacement"));
    let hits = search(&catalog, "gradient stops alpha");
    assert!(hits.iter().any(|entry| entry.row_id == "ThemeBrushPicker"));
}

#[test]
fn match_is_case_and_locale_insensitive() {
    let entries = vec![SettingsSearchEntry::new(
        SettingsPage::Preferences,
        "Ölçekleme",
        "Görünüm",
        "İstanbul saati",
    )];
    assert_eq!(search(&entries, "ÖLÇEKLEME").len(), 1);
    assert_eq!(search(&entries, "istanbul").len(), 1);
}

#[test]
fn new_runtime_rows_are_searchable() {
    let catalog = full_catalog();
    for row_id in [
        "ContentAlignment",
        "DockWidthMode",
        "DockHeightMode",
        "DockTopGap",
        "PreviewsEnabled",
        "WheelVolume",
        "AnimMasterSwitch",
        "MagnificationExpandsDock",
        "FocusMinutes",
        "FocusBreakMinutes",
        "FocusSessions",
        "AwakeKeepDisplay",
        "AwakeDefaultMinutes",
        "AiUsageRingLabel",
        "CommandPaletteCompat",
        "ShowSearchButton",
        "ShowTaskViewButton",
        "ShowNotificationCenterButton",
        "LauncherHotkey",
        "DockHotkey",
        "HotkeyIslandToggle",
    ] {
        assert!(
            catalog.iter().any(|entry| entry.row_id == row_id),
            "missing search entry {row_id}"
        );
    }
    let wheel = catalog
        .iter()
        .find(|entry| entry.row_id == "WheelVolume")
        .expect("WheelVolume entry");
    assert_eq!(wheel.title, loc::t(loc::Key::WheelVolume));
    assert!(matches!(wheel.page, SettingsPage::Widgets));
    assert_eq!(wheel.expand_widget.as_deref(), Some("audio"));
    let hits = search(&catalog, "ara");
    assert!(
        hits.iter().any(|entry| entry.row_id == "ShowSearchButton"),
        "'ara' must find the search-button hide setting: {:?}",
        hit_ids(&hits)
    );
    let hits = search(&catalog, "gizle");
    assert!(
        hits.iter().any(|entry| entry.row_id == "ShowSearchButton")
            && hits
                .iter()
                .any(|entry| entry.row_id == "ShowTaskViewButton"),
        "'gizle' must find both hide settings: {:?}",
        hit_ids(&hits)
    );
    let hits = search(&catalog, "notification center");
    assert!(
        hits.iter()
            .any(|entry| entry.row_id == "ShowNotificationCenterButton"),
        "'notification center' must find the notification-center-button setting: {:?}",
        hit_ids(&hits)
    );
    let hits = search(&catalog, "task view");
    assert!(
        hits.iter()
            .any(|entry| entry.row_id == "ShowTaskViewButton"),
        "'task view' must find the task-view-button hide setting: {:?}",
        hit_ids(&hits)
    );
    let needle = concat!("antig", "ravity");
    assert!(
        search(&catalog, needle).is_empty(),
        "the {needle} alias must not surface in search results"
    );
    for row_id in [
        "TargetDisplay",
        "AllMonitors",
        "MirrorMainDock",
        "SecondaryApps",
        "SecondaryWidgets",
        "DynamicIslandHorizontalPosition",
        "DynamicIslandFollowMouse",
    ] {
        let entry = catalog
            .iter()
            .find(|entry| entry.row_id == row_id)
            .unwrap_or_else(|| panic!("missing display search entry {row_id}"));
        assert!(
            matches!(entry.page, SettingsPage::Displays),
            "display search entry {row_id} must route to SettingsPage::Displays"
        );
    }
    for query in ["ekran", "monitor", "2", "display"] {
        let hits = search(&catalog, query);
        assert!(
            hits.iter().any(|entry| entry.row_id == "TargetDisplay"),
            "query {query:?} must find TargetDisplay: {:?}",
            hit_ids(&hits)
        );
    }
    let pos_hits = search(&catalog, "konum");
    assert!(
        pos_hits
            .iter()
            .any(|entry| entry.row_id == "DynamicIslandHorizontalPosition"),
        "'konum' must find DynamicIslandHorizontalPosition: {:?}",
        hit_ids(&pos_hits)
    );
}

#[test]
fn conditional_rows_follow_the_current_settings() {
    let has = |list: &[SettingsSearchEntry], row_id: &str| {
        list.iter().any(|entry| entry.row_id == row_id)
    };
    let hidden = catalog(&DockSettings::default(), false, &[], true);
    for row_id in [
        "DockTopGap",
        "DockTopGapValue",
        "StartWidgetIndex",
        "TargetDisplay",
        "DynamicIslandHorizontalPosition",
        "DisplayDockScale",
        "DisplayIslandEnabled",
    ] {
        assert!(
            !has(&hidden, row_id),
            "conditionally hidden row {row_id} must not be catalogued"
        );
    }

    let visible = full_catalog();
    for row_id in [
        "DockTopGap",
        "DockTopGapValue",
        "StartWidgetIndex",
        "DockWidthValue",
        "DockHeightValue",
        "TargetDisplay",
        "DynamicIslandHorizontalPosition",
        "DisplayDockScale",
        "DisplayIslandEnabled",
        "WidgetDensityCompact",
        "AnimMouseoverEffect",
        "AnimMouseoverStrength",
        "AnimMouseoverDuration",
        "AnimMouseoverLoop",
        "AnimMouseoverRepeat",
        "AnimAppearStrength",
        "AnimVanishStrength",
    ] {
        assert!(
            has(&visible, row_id),
            "visible row {row_id} must be catalogued"
        );
    }

    let mut per_widget = all_visible_settings();
    per_widget.set_widget_density_per_widget(true);
    let per_widget_catalog = catalog(&per_widget, true, &[], true);
    assert!(
        !has(&per_widget_catalog, "WidgetDensityCompact"),
        "global density row must disappear in per-widget scope"
    );

    let mut no_mouseover = all_visible_settings();
    no_mouseover.icon_animations.mouseover.effect = IconEffect::None;
    let no_mouseover_catalog = catalog(&no_mouseover, true, &[], true);
    for row_id in [
        "AnimMouseoverStrength",
        "AnimMouseoverDuration",
        "AnimMouseoverLoop",
        "AnimMouseoverRepeat",
    ] {
        assert!(
            !has(&no_mouseover_catalog, row_id),
            "effect-gated row {row_id} must not be catalogued"
        );
    }
    assert!(has(&no_mouseover_catalog, "AnimMouseoverEffect"));
}

#[test]
fn developer_widgets_are_found_by_their_chip_looks() {
    let ids = [
        "dev_github_notifications",
        "githubactivity",
        "dev_github_activity",
        "dev_github_overview",
        "gitstatus",
        "dev_resend",
        "dev_linear",
        "dev_supabase",
        "dev_leetcode",
        "dev_plausible",
        "dev_datafast",
        "dev_dub",
    ];
    let widgets: Vec<_> = ids
        .map(|id| SearchWidgetRef {
            id: id.to_owned(),
            name: id.to_owned(),
            category: "Developer".to_owned(),
            category_label: "Developer".to_owned(),
        })
        .into();
    let entries = catalog(&DockSettings::default(), true, &widgets, true);
    for (query, expected) in [
        ("appearance", &ids[..]),
        ("pull requests badge", &ids[..2]),
        ("streak", &ids[2..3]),
        ("growth", &ids[3..4]),
        ("sync commit", &ids[4..5]),
        ("delivery rate", &ids[5..6]),
        ("priority", &ids[6..7]),
        ("region", &ids[7..8]),
        ("solved", &ids[8..9]),
        ("change badge", &ids[9..]),
        ("trend", &ids[9..]),
    ] {
        let found: Vec<_> = search_widgets(&entries, query)
            .into_iter()
            .map(|entry| entry.row_id.as_str())
            .collect();
        for id in expected {
            let row = format!("widget-{id}");
            assert!(found.contains(&row.as_str()), "{query}: {id}");
        }
    }
}

#[test]
fn stream_and_follower_widgets_are_found_by_their_chip_looks() {
    let ids = [
        "twitch",
        "kick",
        "social_youtube",
        "social_twitch",
        "social_kick",
        "social_instagram",
        "social_x",
    ];
    let widgets: Vec<_> = ids
        .map(|id| SearchWidgetRef {
            id: id.to_owned(),
            name: id.to_owned(),
            category: "Social".to_owned(),
            category_label: "Social".to_owned(),
        })
        .into();
    let entries = catalog(&DockSettings::default(), true, &widgets, true);
    for (query, expected) in [
        ("appearance", &ids[..]),
        ("live viewers", &ids[..2]),
        ("subscribers", &ids[2..3]),
        ("brand stripe", &ids[2..]),
        ("followers badge", &ids[3..]),
        ("following columns", &ids[5..]),
    ] {
        let found: Vec<_> = search_widgets(&entries, query)
            .into_iter()
            .map(|entry| entry.row_id.as_str())
            .collect();
        for id in ids {
            let row = format!("widget-{id}");
            assert_eq!(
                found.contains(&row.as_str()),
                expected.contains(&id),
                "{query}: {id}"
            );
        }
    }
}

#[test]
fn personal_and_custom_widgets_are_found_by_their_chip_looks() {
    let ids = [
        "quicknotes",
        "stickynotes",
        "todo",
        "filedrop",
        "clipboardhistory",
        "email",
        "custom:usd-try",
    ];
    let widgets: Vec<_> = ids
        .map(|id| SearchWidgetRef {
            id: id.to_owned(),
            name: id.to_owned(),
            category: "Productivity".to_owned(),
            category_label: "Productivity".to_owned(),
        })
        .into();
    let entries = catalog(&DockSettings::default(), true, &widgets, true);
    for (query, expected) in [
        ("appearance", &ids[..]),
        ("notes badge", &ids[..2]),
        ("tasks remaining", &ids[2..3]),
        ("shelf types", &ids[3..4]),
        ("clips kind", &ids[4..5]),
        ("unread badge", &ids[5..6]),
        ("look ring", &ids[6..]),
        ("usd-try", &ids[6..]),
    ] {
        let found: Vec<_> = search_widgets(&entries, query)
            .into_iter()
            .map(|entry| entry.row_id.as_str())
            .collect();
        for id in ids {
            let row = format!("widget-{id}");
            assert_eq!(
                found.contains(&row.as_str()),
                expected.contains(&id),
                "{query}: {id}"
            );
        }
    }
}

#[test]
fn finance_widgets_are_found_by_their_chip_looks() {
    let widgets: Vec<_> = ["currency", "crypto", "stockmarket"]
        .map(|id| SearchWidgetRef {
            id: id.to_owned(),
            name: id.to_owned(),
            category: "Finance".to_owned(),
            category_label: "Finance".to_owned(),
        })
        .into();
    let entries = catalog(&DockSettings::default(), true, &widgets, true);
    for query in ["trend", "arrow", "change badge", "appearance"] {
        let found: Vec<_> = search_widgets(&entries, query)
            .into_iter()
            .map(|entry| entry.row_id.as_str())
            .collect();
        for id in ["currency", "crypto", "stockmarket"] {
            let row = format!("widget-{id}");
            assert!(found.contains(&row.as_str()), "{query}: {id}");
        }
    }
}
