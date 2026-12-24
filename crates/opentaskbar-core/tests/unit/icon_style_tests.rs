use std::collections::BTreeSet;

use super::*;
use crate::i18n;
use crate::settings::{DockSettings, merge_edited_settings};

#[test]
fn defaults_are_original_and_empty() {
    let settings = DockSettings::default();
    assert_eq!(settings.icon_style, IconStyle::Original);
    assert_eq!(settings.app_icon_styles, Vec::<AppIconStyle>::new());
}

#[test]
fn json_round_trip_uses_pascal_case_fields() {
    let mut settings = DockSettings {
        icon_style: IconStyle::LiquidGlass,
        ..DockSettings::default()
    };
    assert!(settings.set_app_icon_style("C:\\Apps\\Foo.exe", IconStyle::Neon));
    assert!(settings.set_app_icon_style("shell:AppsFolder\\Bar", IconStyle::Original));

    let value = serde_json::to_value(&settings).unwrap();
    assert_eq!(value["IconStyle"], "LiquidGlass");
    let overrides = value["AppIconStyles"].as_array().unwrap();
    assert_eq!(overrides.len(), 2);
    assert_eq!(overrides[0]["App"], "C:\\Apps\\Foo.exe");
    assert_eq!(overrides[0]["Style"], "Neon");
    assert_eq!(overrides[1]["App"], "shell:AppsFolder\\Bar");
    assert_eq!(overrides[1]["Style"], "Original");

    let json = serde_json::to_string(&settings).unwrap();
    let restored: DockSettings = serde_json::from_str(&json).unwrap();
    assert_eq!(restored.icon_style, IconStyle::LiquidGlass);
    assert_eq!(restored.app_icon_styles, settings.app_icon_styles);
}

#[test]
fn unknown_style_resolves_to_original_without_failing_settings() {
    let raw = r#"{
        "IconStyle": "FutureHologram",
        "AppIconStyles": [
            {"App": "a.exe", "Style": "FuturePrism"},
            {"App": "b.exe", "Style": "frosted-glass"},
            {"App": "c.exe", "Style": "minimal_line"}
        ],
        "DockOpacity": 0.75
    }"#;
    let parsed: DockSettings = serde_json::from_str(raw).unwrap();
    assert_eq!(parsed.icon_style, IconStyle::Unknown);
    assert_eq!(parsed.icon_style.resolved(), IconStyle::Original);
    assert_eq!(parsed.dock_opacity, 0.75);
    assert_eq!(parsed.app_icon_style("a.exe"), Some(IconStyle::Unknown));
    assert_eq!(
        parsed.app_icon_style("a.exe").map(IconStyle::resolved),
        Some(IconStyle::Original)
    );
    assert_eq!(
        parsed.app_icon_style("b.exe"),
        Some(IconStyle::FrostedGlass)
    );
    assert_eq!(parsed.app_icon_style("c.exe"), Some(IconStyle::MinimalLine));
}

#[test]
fn null_app_icon_styles_loads_empty() {
    let parsed: DockSettings = serde_json::from_str(r#"{"AppIconStyles": null}"#).unwrap();
    assert_eq!(parsed.app_icon_styles, Vec::<AppIconStyle>::new());
}

#[test]
fn set_replace_reset_are_case_insensitive_and_report_changes() {
    let mut settings = DockSettings::default();

    assert!(!settings.set_app_icon_style("   ", IconStyle::Neon));
    assert_eq!(settings.app_icon_styles, Vec::<AppIconStyle>::new());

    assert!(settings.set_app_icon_style(" C:\\Tools\\App.exe ", IconStyle::Round));
    assert_eq!(
        settings.app_icon_style("c:\\tools\\app.exe"),
        Some(IconStyle::Round)
    );
    assert!(!settings.set_app_icon_style("C:\\TOOLS\\APP.EXE", IconStyle::Round));

    assert!(settings.set_app_icon_style("c:\\tools\\app.exe", IconStyle::Original));
    assert_eq!(
        settings.app_icon_style("C:\\Tools\\App.exe"),
        Some(IconStyle::Original)
    );
    assert_eq!(settings.app_icon_styles.len(), 1);

    assert!(settings.reset_app_icon_style("C:\\TOOLS\\APP.EXE"));
    assert_eq!(settings.app_icon_style("C:\\Tools\\App.exe"), None);
    assert!(!settings.reset_app_icon_style("C:\\Tools\\App.exe"));
    assert!(!settings.reset_app_icon_style("  "));
}

#[test]
fn set_app_icon_style_enforces_cap_for_new_entries_only() {
    let mut settings = DockSettings::default();
    for i in 0..MAX_APP_ICON_STYLES {
        assert!(settings.set_app_icon_style(&format!("app-{i}.exe"), IconStyle::Neon));
    }
    assert!(!settings.set_app_icon_style("overflow.exe", IconStyle::Round));
    assert_eq!(settings.app_icon_styles.len(), MAX_APP_ICON_STYLES);

    // Updating an existing entry at the cap still succeeds.
    assert!(settings.set_app_icon_style("APP-0.EXE", IconStyle::Squircle));
    assert_eq!(
        settings.app_icon_style("app-0.exe"),
        Some(IconStyle::Squircle)
    );
}

#[test]
fn normalize_trims_dedups_keeps_unknown_and_caps() {
    let mut list = vec![
        AppIconStyle {
            app: "   ".to_owned(),
            style: IconStyle::Neon,
        },
        AppIconStyle {
            app: " C:\\One.exe ".to_owned(),
            style: IconStyle::Unknown,
        },
        AppIconStyle {
            app: "c:\\one.exe".to_owned(),
            style: IconStyle::Round,
        },
    ];
    for i in 0..(MAX_APP_ICON_STYLES + 10) {
        list.push(AppIconStyle {
            app: format!("extra-{i}.exe"),
            style: IconStyle::Monochrome,
        });
    }

    normalize_app_icon_styles(&mut list);

    assert_eq!(list.len(), MAX_APP_ICON_STYLES);
    assert_eq!(list[0].app, "C:\\One.exe");
    assert_eq!(list[0].style, IconStyle::Unknown);
    assert_eq!(list[1].app, "extra-0.exe");
}

#[test]
fn three_way_merge_keeps_both_additions_and_honours_reset() {
    let mut baseline = DockSettings::default();
    assert!(baseline.set_app_icon_style("shared.exe", IconStyle::Round));
    assert!(baseline.set_app_icon_style("removed.exe", IconStyle::Neon));

    let mut edited = baseline.clone();
    assert!(edited.set_app_icon_style("left.exe", IconStyle::FrostedGlass));
    assert!(edited.reset_app_icon_style("removed.exe"));

    let mut latest = baseline.clone();
    assert!(latest.set_app_icon_style("right.exe", IconStyle::Squircle));

    let merged = merge_edited_settings(&baseline, &edited, latest).unwrap();
    assert_eq!(merged.app_icon_style("shared.exe"), Some(IconStyle::Round));
    assert_eq!(
        merged.app_icon_style("left.exe"),
        Some(IconStyle::FrostedGlass)
    );
    assert_eq!(
        merged.app_icon_style("right.exe"),
        Some(IconStyle::Squircle)
    );
    assert_eq!(merged.app_icon_style("removed.exe"), None);
}

#[test]
fn every_style_has_distinct_locale_keys_present_in_en_us() {
    // Catalog keys are listed as `Category.Key`.
    let catalog: BTreeSet<String> = i18n::keys(i18n::DEFAULT_LANGUAGE)
        .iter()
        .filter_map(|key| Some(key.split_once('.')?.1.to_owned()))
        .collect();
    let mut labels = BTreeSet::new();
    let mut descs = BTreeSet::new();

    for style in IconStyle::ALL {
        assert_eq!(style.resolved(), style);
        let label = style.label_key();
        let desc = style.desc_key();
        assert!(labels.insert(label), "duplicate label key {label}");
        assert!(descs.insert(desc), "duplicate desc key {desc}");
        assert_ne!(label, desc);
        assert!(catalog.contains(label), "missing en-US key {label}");
        assert!(catalog.contains(desc), "missing en-US key {desc}");
    }

    assert_eq!(
        IconStyle::Unknown.label_key(),
        IconStyle::Original.label_key()
    );
    assert_eq!(
        IconStyle::Unknown.desc_key(),
        IconStyle::Original.desc_key()
    );

    for extra_key in [
        "SectionIconAppearance",
        "IconStyleLabel",
        "SettingDescIconStyle",
        "AppIconStylesLabel",
        "SettingDescAppIconStyles",
        "AppIconStyleUseGlobal",
        "AppIconStylesResetAll",
        "AppIconStylesEmpty",
        "IconStyleHighContrastNote",
        "IconStyleMenu",
        "ErrorSaveIconStyle",
    ] {
        assert!(catalog.contains(extra_key), "missing en-US key {extra_key}");
    }
}
