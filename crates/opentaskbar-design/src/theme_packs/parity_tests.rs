use super::*;
use crate::tokens::TokenValue;

#[test]
fn built_in_ids_and_install_manifest_count() {
    // Shares the bundled theme files with the widget-pack/i18n tests.
    let _guard = crate::theme::theme_test_guard();
    assert_eq!(built_in_ids().len(), 12);
    assert!(is_built_in_theme("Tokyo-Night"));
    assert!(!is_built_in_theme("unknown"));
    assert_eq!(crate::fonts::embedded_asset_paths("themes").len(), 26);
    for id in built_in_ids() {
        let manifest = ThemePack::load(&Path::new(crate::resource!("themes")).join(id))
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(manifest.id, *id);
        assert_eq!(manifest.problems, [] as [std::string::String; 0]);
    }
}

#[test]
fn manifest_limits_and_safe_ids() {
    let long_author = "a".repeat(MAX_AUTHOR_LEN + 1);
    assert!(
        validate_manifest(&ThemePackManifest {
            author: Some(long_author),
            ..ThemePackManifest::default()
        })
        .is_some()
    );
    assert!(
        validate_manifest(&ThemePackManifest {
            description: Some("d".repeat(MAX_DESCRIPTION_LEN + 1)),
            ..ThemePackManifest::default()
        })
        .is_some()
    );
    assert!(is_safe_id("my-theme_2"));
    assert!(!is_safe_id("../evil"));
    assert!(!is_safe_id("a/b"));
    assert_eq!(sanitize("My Theme!"), Some("My-Theme".to_owned()));
}

#[test]
fn widget_override_is_typed() {
    let _guard = crate::theme::theme_test_guard();
    let pack = ThemePack::load(Path::new(crate::resource!("themes/nord"))).unwrap();
    let tokens = widgets_override(&pack, opentaskbar_core::settings::AppTheme::Dark);
    assert!(tokens.contains_key("WidgetAccent"));
    assert!(matches!(
        tokens.get("DockMaterial"),
        Some(TokenValue::Gradient(_))
    ));
}

#[test]
fn save_custom_theme_validates_and_round_trips_swatches_export_import() {
    let base = std::env::temp_dir().join(format!("ot-custom-theme-{}", unique_suffix()));
    let root = base.join("themes");
    let import_root = base.join("imported");
    fs::create_dir_all(&root).expect("create root");

    let manifest = ThemePackManifest {
        name: Some("Midnight Berry".to_owned()),
        author: Some("OpenTaskbar Test".to_owned()),
        description: Some("Custom theme roundtrip".to_owned()),
    };
    let mut widgets = WidgetPackManifest {
        name: Some("Midnight Berry Widgets".to_owned()),
        ..WidgetPackManifest::default()
    };
    widgets
        .dark
        .insert("DockMaterial".to_owned(), Value::from("#FF21162E"));
    widgets
        .dark
        .insert("SettingsControl".to_owned(), Value::from("#FF312242"));
    widgets
        .dark
        .insert("AccentBrush".to_owned(), Value::from("#FFE06C9F"));
    widgets
        .dark
        .insert("TextPrimary".to_owned(), Value::from("#FFF5EDF7"));
    widgets
        .dark
        .insert("DockBorderMaterial".to_owned(), Value::from("#FF9D6BFF"));

    // Built-in IDs (case-insensitive) and unsafe IDs must be rejected.
    assert!(save_custom_theme(&root, Some("nord"), &manifest, &widgets).is_err());
    assert!(save_custom_theme(&root, Some("Catppuccin"), &manifest, &widgets).is_err());
    assert!(save_custom_theme(&root, Some("../escape"), &manifest, &widgets).is_err());

    let saved = save_custom_theme(&root, None, &manifest, &widgets).expect("save custom");
    assert_eq!(saved.id, "Midnight-Berry");
    assert_eq!(saved.manifest.name, "Midnight Berry");

    let swatches = preview_swatches(&saved, opentaskbar_core::settings::AppTheme::Dark);
    assert_eq!(swatches.surface, TokenRgba::from_rgb(0x21, 0x16, 0x2E));
    assert_eq!(swatches.card, TokenRgba::from_rgb(0x31, 0x22, 0x42));
    assert_eq!(swatches.accent, TokenRgba::from_rgb(0xE0, 0x6C, 0x9F));
    assert_eq!(swatches.text, TokenRgba::from_rgb(0xF5, 0xED, 0xF7));
    assert_eq!(swatches.border, TokenRgba::from_rgb(0x9D, 0x6B, 0xFF));

    let archive = base.join("midnight-berry.ottheme");
    export_theme(&root, &saved.id, &archive).expect("export custom theme");
    let imported_id = import_theme(&import_root, &archive).expect("import custom theme");
    let reloaded = ThemePack::load(&import_root.join(&imported_id)).expect("load imported");
    assert_eq!(
        preview_swatches(&reloaded, opentaskbar_core::settings::AppTheme::Dark),
        swatches
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn preview_swatches_match_live_resolution_for_every_bundled_pack() {
    use opentaskbar_core::settings::{AppTheme, DockSettings};

    let _guard = crate::theme::theme_test_guard();
    let live = |keys: &[&str], visible: bool| -> Option<crate::tokens::Rgba> {
        let value = if visible {
            crate::theme::ThemeManager::resolve_alias_visible(keys)
        } else {
            crate::theme::ThemeManager::resolve_alias(keys)
        };
        value.and_then(|value| crate::theme::token_rgba(&value))
    };
    for theme in [AppTheme::Dark, AppTheme::Light] {
        let layers = ThemePreviewLayers::new(theme);
        for id in built_in_ids() {
            let dir = std::path::Path::new(crate::resource!("themes")).join(id);
            let pack = ThemePack::load(&dir).unwrap_or_else(|e| panic!("{id}: {e}"));
            let detail = layers.detail(&pack);
            crate::theme::sync_from_settings(&DockSettings {
                theme,
                theme_pack: (*id).to_owned(),
                ..DockSettings::default()
            });
            let cases = [
                (
                    "surface",
                    detail.surface,
                    ["DockMaterial"].as_slice(),
                    false,
                ),
                (
                    "card",
                    detail.card,
                    ["SettingsControl", "WidgetCard", "SettingsBackground"].as_slice(),
                    false,
                ),
                (
                    "accent",
                    detail.accent,
                    ["AccentBrush", "WidgetAccent"].as_slice(),
                    true,
                ),
                ("text", detail.text, ["TextPrimary"].as_slice(), true),
                (
                    "border",
                    detail.border,
                    ["DockBorderMaterial", "StrokeSubtle", "WidgetCardStroke"].as_slice(),
                    false,
                ),
            ];
            for (name, swatch, keys, visible) in cases {
                assert_eq!(
                    Some(swatch.summary_rgba()),
                    live(keys, visible),
                    "{id} {name} ({theme:?}) preview differs from the live resolver"
                );
            }
        }
    }
    crate::theme::sync_from_settings(&DockSettings::default());
}

#[cfg(windows)]
#[test]
fn copy_directory_skips_file_symlinks_outside_source() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("opentaskbar-theme-symlink-{stamp}"));
    let src = root.join("src");
    let dst = root.join("dst");
    let secret = root.join("outside.txt");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&src).expect("create src");
    fs::write(src.join("ok.txt"), b"theme-data").expect("write ok");
    fs::write(&secret, b"outside-secret").expect("write secret");

    let link = src.join("escape.txt");
    let created = std::os::windows::fs::symlink_file(&secret, &link);
    if let Err(err) = created {
        // Unprivileged Windows environments without Developer Mode cannot create file symlinks.
        let _ = fs::remove_dir_all(&root);
        if err.raw_os_error() == Some(1314) {
            return;
        }
        panic!("unexpected symlink error: {err}");
    }

    super::copy_directory(&src, &dst).expect("copy_directory");
    assert_eq!(
        fs::read(dst.join("ok.txt")).expect("read ok"),
        b"theme-data"
    );
    assert!(
        !dst.join("escape.txt").exists(),
        "symlink must not be copied"
    );
    let _ = fs::remove_dir_all(&root);
}
