use super::*;

#[test]
fn bundled_packs_project_authored_colors_into_the_shared_palette() {
    let _guard = theme_test_guard();
    let root = std::path::Path::new(crate::resource!("themes"));
    for &id in crate::theme_packs::built_in_ids() {
        let pack = crate::theme_packs::ThemePack::load(&root.join(id))
            .unwrap_or_else(|error| panic!("{id}: {error}"));
        for (mode, dark) in [(AppTheme::Dark, true), (AppTheme::Light, false)] {
            let resolved = pack.resolve_widgets(mode);
            assert!(
                resolved.problems.is_empty(),
                "{id} {mode:?}: {:?}",
                resolved.problems
            );
            let snapshot = ThemeSnapshot {
                base: default_palette(dark),
                pack: resolved.tokens,
                ..ThemeSnapshot::default()
            };
            let reader = ThemeReader {
                from: &snapshot,
                to: &snapshot,
                t: None,
            };
            let palette = crate::active_palette_in(&reader, dark);
            for (key, actual) in [
                ("AccentBrush", palette.accent),
                ("TextPrimary", palette.text_primary),
                ("TextSecondary", palette.text_secondary),
            ] {
                if let Some(color) = snapshot.pack.get(key).and_then(visible_rgba) {
                    assert_eq!(actual, (color.r, color.g, color.b), "{id} {mode:?} {key}");
                }
            }
            let accent_text = snapshot.pack.get("AccentText").and_then(visible_rgba);
            assert_eq!(
                crate::active_accent_text_in(&reader),
                accent_text,
                "{id} {mode:?}"
            );
        }
    }
}

#[test]
fn palette_and_accent_text_share_the_transition_position() {
    let mut from = ThemeSnapshot::default();
    let mut to = from.clone();
    for (snapshot, accent, ink) in [
        (
            &mut from,
            Rgba::from_rgb(20, 40, 60),
            Rgba::from_rgb(200, 210, 220),
        ),
        (
            &mut to,
            Rgba::from_rgb(100, 120, 140),
            Rgba::from_rgb(40, 50, 60),
        ),
    ] {
        snapshot
            .pack
            .insert("AccentBrush".into(), TokenValue::Solid(accent));
        snapshot
            .pack
            .insert("AccentText".into(), TokenValue::Solid(ink));
    }
    let reader = ThemeReader {
        from: &from,
        to: &to,
        t: Some(0.5),
    };
    assert_eq!(
        crate::active_palette_in(&reader, true).accent,
        (60, 80, 100)
    );
    assert_eq!(
        crate::active_accent_text_in(&reader),
        Some(Rgba::from_rgb(120, 130, 140))
    );
}

#[test]
fn dock_material_token_helpers_distinguish_defaults_from_overrides() {
    let default = default_palette(true);
    let dock_material = default.get("DockMaterial").expect("dock material token");
    assert!(is_default_token("DockMaterial", true, dock_material));
    // Gradient tokens resolve to their leading (pill) stop.
    assert_eq!(
        token_rgba(dock_material),
        Some(Rgba::from_rgb(0x16, 0x16, 0x1a))
    );
    let override_value = TokenValue::Solid(Rgba::from_rgb(0x12, 0x34, 0x56));
    assert!(!is_default_token("DockMaterial", true, &override_value));
    assert_eq!(
        token_rgba(&override_value),
        Some(Rgba::from_rgb(0x12, 0x34, 0x56))
    );
    assert_eq!(token_rgba(&TokenValue::Double(1.0)), None);
}

#[test]
fn exact_palette_roles_have_one_definition() {
    for dark in [true, false] {
        let map = default_palette(dark);
        let p = crate::palette(dark);
        for (key, rgb) in [
            ("WidgetAccent", p.widget_accent),
            ("WidgetWarning", p.warning),
            ("WidgetBlue", p.widget_blue),
            ("WidgetSelectedForeground", p.selected_fg),
        ] {
            assert_eq!(
                map.get(key),
                Some(&TokenValue::Solid(Rgba::from(rgb))),
                "{key} must derive from the palette (dark={dark})"
            );
        }
    }
}

#[test]
fn reference_radius_tokens_come_from_radius_manager() {
    let map = default_palette(true);
    for (key, value) in crate::radius::NineKeys::REFERENCES {
        assert_eq!(
            map.get(key),
            Some(&TokenValue::CornerRadius(CornerRadius::uniform(value))),
            "{key} must come from NineKeys::REFERENCES"
        );
    }
    assert_eq!(
        map.get("DockSheenRadius"),
        Some(&TokenValue::CornerRadius(CornerRadius {
            top_left: crate::radius::RadiusManager::SHEEN_REFERENCE,
            top_right: crate::radius::RadiusManager::SHEEN_REFERENCE,
            bottom_right: 0,
            bottom_left: 0,
        }))
    );
}

#[test]
fn glass_solid_none_alpha_behaviour() {
    // Opacity is general: Solid honours it like Glass (255 at opacity 1.0).
    for (mode, expected_a) in [
        (SurfaceBackground::Glass, scaled_alpha(0.5)),
        (SurfaceBackground::Solid, scaled_alpha(0.5)),
        (SurfaceBackground::None, 0),
    ] {
        let fill = apply_fill(
            TokenValue::Solid(Rgba::from_rgb(10, 20, 30).with_alpha(0x80)),
            SurfaceStyle::new(mode, 0.5, 1.0, None),
        );
        let TokenValue::Solid(color) = fill else {
            panic!("expected solid fill")
        };
        assert_eq!(color.a, expected_a, "{mode:?}");
        if mode != SurfaceBackground::None && mode != SurfaceBackground::TrueBlack {
            assert_eq!((color.r, color.g, color.b), (10, 20, 30));
        }
    }
}

#[test]
fn true_black_is_opaque_black_without_stroke_sheen_or_shadow() {
    let state = ThemeState::default();
    let style = SurfaceStyle::new(SurfaceBackground::TrueBlack, 1.0, 3.0, None);
    let m = state.build_with_style(SurfaceKind::Dock, style);
    assert_eq!(
        m.fill,
        TokenValue::Solid(Rgba::new(0, 0, 0, 255)),
        "TrueBlack must not inherit the accent-tinted dock material"
    );
    // General opacity also applies to TrueBlack: black at the surface alpha.
    let translucent = state.build_with_style(
        SurfaceKind::Dock,
        SurfaceStyle::new(SurfaceBackground::TrueBlack, 0.5, 3.0, None),
    );
    assert_eq!(
        translucent.fill,
        TokenValue::Solid(Rgba::new(0, 0, 0, scaled_alpha(0.5)))
    );
    assert_eq!(
        background_for_opacity(SurfaceBackground::TrueBlack, 0.0),
        SurfaceBackground::TrueBlack
    );
}

#[test]
fn editor_token_overrides_reach_the_real_palette_and_clear() {
    let _guard = theme_test_guard();
    ThemeManager::apply(AppTheme::Dark, None);
    apply_token_overrides(TokenMap::new());
    let baseline = ThemeManager::resolve("AccentBrush");
    let mut values = TokenMap::new();
    values.insert(
        "AccentBrush".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(1, 2, 3)),
    );
    apply_token_overrides(values);
    assert_eq!(
        ThemeManager::resolve("AccentBrush"),
        Some(TokenValue::Solid(Rgba::from_rgb(1, 2, 3)))
    );
    let generation = ThemeManager::generation();
    apply_token_overrides(TokenMap::new());
    assert_eq!(ThemeManager::resolve("AccentBrush"), baseline);
    // Other tests share the global generation counter; only monotonicity is stable.
    assert!(ThemeManager::generation() >= generation);
}

#[test]
fn saved_json_tokens_parse_to_solids_and_gradients_and_ignore_opacity_tokens() {
    use serde_json::{Map, json};
    let mut map = Map::new();
    map.insert("AccentBrush".to_owned(), json!("#102030"));
    map.insert("MenuOpacity".to_owned(), json!(0.75));
    map.insert(
        "DockMaterial".to_owned(),
        json!({"stops": ["#000000", "#FFFFFF"], "angle": 90}),
    );
    let tokens = token_overrides_from_json(&map);
    assert_eq!(
        tokens.get("AccentBrush"),
        Some(&TokenValue::Solid(Rgba::from_rgb(0x10, 0x20, 0x30)))
    );
    // Per-surface opacity is owned by the typed settings fields, not the token
    // registry: a saved token override under that name must be ignored.
    assert_eq!(tokens.get("MenuOpacity"), None);
    let Some(TokenValue::Gradient(g)) = tokens.get("DockMaterial") else {
        panic!("expected gradient")
    };
    assert_eq!(g.stops.len(), 2);
    assert_eq!(g.stops[0].position, 0.0);
    assert_eq!(g.stops[1].position, 1.0);
}

#[test]
fn live_preview_emits_events_and_settings_opacity_is_clamped() {
    let _guard = theme_test_guard();
    ThemeManager::apply(AppTheme::Dark, None);
    let rx = ThemeManager::subscribe();
    assert!(ThemeManager::set_surface(SurfaceKind::Menu, SurfaceBackground::Solid, 0.7).is_ok());
    assert_eq!(
        ThemeManager::get_surface(SurfaceKind::Menu).background,
        SurfaceBackground::Solid
    );
    assert!(rx.try_recv().is_some());
    assert!(ThemeManager::set_surface_opacity(f64::NAN).is_err());
    assert!(ThemeManager::set_settings_opacity(0.2).is_err());
    assert!(ThemeManager::set_border(SurfaceKind::Widget, 13.0, None).is_err());
}

#[test]
fn theme_events_coalesce_to_the_latest_generation() {
    let _guard = theme_test_guard();
    ThemeManager::apply(AppTheme::Dark, None);
    let rx = ThemeManager::subscribe();
    assert!(ThemeManager::set_surface(SurfaceKind::Menu, SurfaceBackground::Glass, 0.7).is_ok());
    assert!(ThemeManager::set_surface(SurfaceKind::Menu, SurfaceBackground::Solid, 0.8).is_ok());
    let latest = rx.try_recv().expect("a pending event");
    assert_eq!(latest.generation, ThemeManager::generation());
    assert_eq!(latest.surface, Some(SurfaceKind::Menu));
    assert!(rx.try_recv().is_none(), "older events were coalesced away");
}

#[test]
fn background_mode_is_derived_from_opacity() {
    assert_eq!(
        background_for_opacity(SurfaceBackground::Glass, 0.0),
        SurfaceBackground::None
    );
    assert_eq!(
        background_for_opacity(SurfaceBackground::Glass, 0.5),
        SurfaceBackground::Glass
    );
    assert_eq!(
        background_for_opacity(SurfaceBackground::Glass, 1.0),
        SurfaceBackground::Solid
    );
    assert_eq!(
        background_for_opacity(SurfaceBackground::Glass, f64::NAN),
        SurfaceBackground::None
    );
    assert_eq!(
        background_for_opacity(SurfaceBackground::Solid, 0.5),
        SurfaceBackground::Solid
    );
    assert_eq!(
        background_for_opacity(SurfaceBackground::None, 0.5),
        SurfaceBackground::None
    );
    assert_eq!(clamp_opacity(-1.0), 0.0);
    assert_eq!(clamp_opacity(2.0), 1.0);
}

#[test]
fn per_surface_opacity_wins_over_global_fallback_and_survives_reapply() {
    let _guard = theme_test_guard();
    ThemeManager::clear_opacity_overrides();
    ThemeManager::apply(AppTheme::Dark, None);

    // Four independent surfaces; a change to one never touches the others.
    assert!(set_opacity(SurfaceKind::Dock, 0.55).is_ok());
    assert!(set_opacity(SurfaceKind::Menu, 0.70).is_ok());
    assert!(ThemeManager::set_opacity(SurfaceKind::Widget, 0.80).is_ok());
    assert!(set_opacity(SurfaceKind::Settings, 0.65).is_ok());
    assert_eq!(opacity(SurfaceKind::Dock), 0.55);
    assert_eq!(opacity(SurfaceKind::Menu), 0.70);
    assert_eq!(ThemeManager::opacity(SurfaceKind::Widget), 0.80);
    assert_eq!(
        ThemeManager::get_surface(SurfaceKind::Settings).opacity,
        0.65
    );
    assert!(set_opacity(SurfaceKind::Dock, f64::NAN).is_err());
    assert!(set_opacity(SurfaceKind::Menu, 1.2).is_err());

    // Legacy global fallback applies only where no per-kind value is usable.
    ThemeManager::clear_opacity_overrides();
    let mut settings = DockSettings {
        menu_opacity: f64::NAN,
        ..DockSettings::default()
    };
    settings
        .extra
        .insert("SurfaceOpacity".into(), serde_json::json!(0.75));
    ThemeManager::apply(AppTheme::Dark, Some(&settings));
    assert_eq!(opacity(SurfaceKind::Menu), 0.75);

    // Explicit per-surface values beat both typed settings and the global key.
    assert!(set_opacity(SurfaceKind::Menu, 0.60).is_ok());
    assert!(set_opacity(SurfaceKind::Settings, 0.85).is_ok());
    ThemeManager::apply(AppTheme::Dark, Some(&settings));
    assert_eq!(opacity(SurfaceKind::Menu), 0.60);
    assert_eq!(opacity(SurfaceKind::Settings), 0.85);

    // The backdrop mode follows the opacity API, not a separate toggle.
    assert_eq!(
        ThemeManager::effective_background(SurfaceKind::Menu),
        SurfaceBackground::Glass
    );
    assert!(set_opacity(SurfaceKind::Menu, 1.0).is_ok());
    assert_eq!(
        ThemeManager::effective_background(SurfaceKind::Menu),
        SurfaceBackground::Solid
    );
    assert!(set_opacity(SurfaceKind::Menu, 0.0).is_ok());
    assert_eq!(
        ThemeManager::effective_background(SurfaceKind::Menu),
        SurfaceBackground::None
    );
    ThemeManager::clear_opacity_overrides();
}

#[test]
fn pack_tokens_reach_the_live_palette_and_materials() {
    let _guard = theme_test_guard();
    ThemeManager::apply(AppTheme::Dark, None);
    let mut pack = TokenMap::new();
    pack.insert(
        "AccentBrush".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(0x12, 0x34, 0x56)),
    );
    pack.insert(
        "WidgetRadius".to_owned(),
        TokenValue::CornerRadius(CornerRadius::uniform(7)),
    );
    apply_pack_tokens_to_palette(&pack);
    assert_eq!(
        ThemeManager::resolve("AccentBrush"),
        Some(TokenValue::Solid(Rgba::from_rgb(0x12, 0x34, 0x56)))
    );
    let materials = ThemeManager::materials(SurfaceKind::Widget);
    assert_eq!(
        materials.tokens.get("AccentBrush"),
        Some(&TokenValue::Solid(Rgba::from_rgb(0x12, 0x34, 0x56)))
    );
    assert_eq!(materials.tokens.len(), crate::tokens::editor_token_count());
    assert_eq!(ThemeManager::radius("WidgetRadius"), Some(7));
    assert_eq!(
        materials.radii.get("WidgetRadius"),
        Some(&CornerRadius::uniform(7))
    );
    apply_pack_tokens_to_palette(TokenMap::new());
    apply_token_overrides(TokenMap::new());
}

#[test]
fn editor_tokens_accept_short_hex_named_colors_and_radial_brushes() {
    let _guard = theme_test_guard();
    use serde_json::{Map, json};
    let mut map = Map::new();
    map.insert("AccentBrush".into(), json!("#0af"));
    map.insert("TextPrimary".into(), json!("Transparent"));
    map.insert(
        "WidgetIsland".into(),
        json!({
            "type": "radial",
            "stops": ["#fff", "#0000"],
            "center": [0.5, 0.75],
            "origin": [0.5, 0.8],
            "radius": [0.6, 0.6],
        }),
    );
    map.insert("UnknownToken".into(), json!("#ffffff"));
    let tokens = token_overrides_from_json(&map);
    assert_eq!(
        tokens.get("AccentBrush"),
        Some(&TokenValue::Solid(Rgba::from_rgb(0, 0xAA, 0xFF)))
    );
    assert_eq!(
        tokens.get("TextPrimary"),
        Some(&TokenValue::Solid(Rgba::new(0, 0, 0, 0)))
    );
    assert!(matches!(
        tokens.get("WidgetIsland"),
        Some(TokenValue::RadialGradient(_))
    ));
    assert!(!tokens.contains_key("UnknownToken"));
    apply_token_overrides(tokens);
    assert!(matches!(
        ThemeManager::resolve("WidgetIsland"),
        Some(TokenValue::RadialGradient(_))
    ));
    apply_token_overrides(TokenMap::new());
}

#[test]
fn style_from_settings_reads_typed_border_colors_and_alpha_hex() {
    let mut settings = DockSettings {
        dock_border_color: Some("#38BDF8".into()),
        menu_border_color: Some("#80FF2244".into()),
        widget_border_color: Some("#112233".into()),
        settings_border_color: None,
        ..DockSettings::default()
    };
    settings
        .extra
        .insert("SettingsBorderColor".into(), serde_json::json!("#CC445566"));
    let overrides = BTreeMap::new();
    assert_eq!(
        style_from_settings(&settings, SurfaceKind::Dock, &overrides).border_color,
        Some(Rgba::from_rgb(0x38, 0xBD, 0xF8))
    );
    assert_eq!(
        style_from_settings(&settings, SurfaceKind::Menu, &overrides).border_color,
        Some(Rgba::new(0xFF, 0x22, 0x44, 0x80))
    );
    assert_eq!(
        style_from_settings(&settings, SurfaceKind::Widget, &overrides).border_color,
        Some(Rgba::from_rgb(0x11, 0x22, 0x33))
    );
    assert_eq!(
        style_from_settings(&settings, SurfaceKind::Settings, &overrides).border_color,
        Some(Rgba::new(0x44, 0x55, 0x66, 0xCC))
    );
}

#[test]
fn typed_surface_opacity_wins_over_extra_copy() {
    let overrides = BTreeMap::new();
    // A finite typed value is the authority; an `extra` copy must not shadow it.
    let mut settings = DockSettings {
        menu_opacity: 0.6,
        widget_opacity: 0.55,
        settings_opacity: 0.7,
        ..DockSettings::default()
    };
    settings
        .extra
        .insert("MenuOpacity".into(), serde_json::json!(0.2));
    settings
        .extra
        .insert("WidgetOpacity".into(), serde_json::json!(0.25));
    settings
        .extra
        .insert("SettingsOpacity".into(), serde_json::json!(0.3));
    assert_eq!(
        style_from_settings(&settings, SurfaceKind::Menu, &overrides).opacity,
        0.6
    );
    assert_eq!(
        style_from_settings(&settings, SurfaceKind::Widget, &overrides).opacity,
        0.55
    );
    assert_eq!(
        style_from_settings(&settings, SurfaceKind::Settings, &overrides).opacity,
        0.7
    );

    // Only a non-finite typed value falls through to the `extra` copy.
    let mut settings = DockSettings {
        menu_opacity: f64::NAN,
        ..DockSettings::default()
    };
    settings
        .extra
        .insert("MenuOpacity".into(), serde_json::json!(0.2));
    assert_eq!(
        style_from_settings(&settings, SurfaceKind::Menu, &overrides).opacity,
        0.2
    );
}

#[test]
fn sync_from_settings_loads_all_built_in_themes_and_clears_back_to_default() {
    let _guard = theme_test_guard();
    ThemeManager::clear_opacity_overrides();

    let base_settings = DockSettings {
        theme: AppTheme::Dark,
        theme_pack: String::new(),
        ..DockSettings::default()
    };
    sync_from_settings(&base_settings);
    assert!(!has_active_theme_customization());
    assert_eq!(
        theme_surface_tint("DockMaterial", "DockBorderMaterial"),
        (None, None)
    );
    let baseline = crate::active_palette(true);
    let stock = crate::palette(true);
    assert_eq!(baseline.dock_pill, stock.dock_pill);

    let expected = [
        ("catppuccin", (0xCB, 0xA6, 0xF7), (0x1E, 0x1E, 0x2E)),
        ("gruvbox", (0xD7, 0x99, 0x21), (0x28, 0x28, 0x28)),
        ("nord", (0x88, 0xC0, 0xD0), (0x2E, 0x34, 0x40)),
        ("prism", (0xC4, 0xB5, 0xFD), (0x1C, 0x1B, 0x29)),
        ("solarized", (0x2A, 0xA1, 0x98), (0x00, 0x2B, 0x36)),
        ("tokyo-night", (0x7D, 0xCF, 0xFF), (0x1A, 0x1B, 0x26)),
    ];
    for (id, expected_accent, expected_pill) in expected {
        let settings = DockSettings {
            theme: AppTheme::Dark,
            theme_pack: id.to_owned(),
            ..DockSettings::default()
        };
        sync_from_settings(&settings);
        assert!(has_active_theme_customization(), "{id}");
        let themed = crate::active_palette(true);
        assert_eq!(themed.accent, expected_accent, "{id} accent");
        assert_eq!(themed.dock_pill, expected_pill, "{id} dock_pill");
        assert_ne!(themed.accent, stock.accent, "{id} accent changed");
        assert_ne!(
            themed.dock_pill, baseline.dock_pill,
            "{id} dock_pill changed"
        );
        let (tint, rim) = theme_surface_tint("DockMaterial", "DockBorderMaterial");
        assert_eq!(tint, Some(expected_pill), "{id} tint");
        assert!(rim.is_some(), "{id} rim");
    }

    // Clearing theme_pack restores the default palette and clears custom tints.
    sync_from_settings(&base_settings);
    assert!(!has_active_theme_customization());
    assert_eq!(
        theme_surface_tint("DockMaterial", "DockBorderMaterial"),
        (None, None)
    );
    let restored = crate::active_palette(true);
    assert_eq!(restored, baseline);
}

#[test]
fn theme_read_path_is_instrumented() {
    let _guard = theme_test_guard();
    sync_from_settings(&DockSettings::default());
    test_counters::reset();
    let _ = crate::active_palette(true);
    assert_eq!(
        test_counters::locks(),
        1,
        "active_palette must resolve from one locked snapshot"
    );
    let _ = ThemeManager::materials(SurfaceKind::Dock);
    assert_eq!(
        test_counters::material_clones(),
        0,
        "a settled material read must share the snapshot instead of deep-cloning it"
    );
    test_counters::reset();
    sync_from_settings(&DockSettings {
        theme: AppTheme::Light,
        ..DockSettings::default()
    });
    assert_eq!(
        test_counters::derivations(),
        1,
        "one theme commit must derive the editor token map exactly once"
    );
}

#[test]
fn theme_status_reads_every_fact_under_one_lock() {
    let _guard = theme_test_guard();
    ThemeManager::apply(AppTheme::Dark, None);
    test_counters::reset();
    let status = ThemeManager::status();
    assert_eq!(
        test_counters::locks(),
        1,
        "status must resolve generation and transition state from one locked snapshot"
    );
    // The combined read must answer exactly what the individual queries answer.
    assert_eq!(status.generation, ThemeManager::generation());
    assert_eq!(
        status.transition_active,
        ThemeManager::theme_transition_active()
    );
    assert_eq!(
        status.transition_exists,
        ThemeManager::theme_transition_exists()
    );
}

#[test]
fn override_json_keys_are_canonicalized() {
    let map: serde_json::Map<String, Value> =
        serde_json::from_str(r##"{"accentbrush":"#FF112233","AccentBrush":"#FF445566"}"##).unwrap();
    let tokens = token_overrides_from_json(&map);
    assert_eq!(
        tokens.get("AccentBrush"),
        Some(&TokenValue::Solid(Rgba::from_rgb(0x44, 0x55, 0x66)))
    );
    assert!(!tokens.contains_key("accentbrush"));
}

#[test]
fn pack_cache_follows_file_changes() {
    let _guard = theme_test_guard();
    let root = std::env::temp_dir().join(format!("ot-pack-cache-{}", std::process::id()));
    let dir = root.join("demo");
    std::fs::create_dir_all(dir.join("widgets")).expect("create pack dir");
    std::fs::write(dir.join("theme.json"), r#"{"name":"Demo"}"#).expect("manifest");
    std::fs::write(
        dir.join("widgets").join("pack.json"),
        r##"{"dark":{"AccentBrush":"#FF112233"}}"##,
    )
    .expect("pack");
    let brush = |tokens: &TokenMap| tokens.get("AccentBrush").cloned();

    let first = pack_tokens_cached(&root, "demo", AppTheme::Dark);
    assert_eq!(
        brush(&first),
        Some(TokenValue::Solid(Rgba::from_rgb(0x11, 0x22, 0x33)))
    );
    assert_eq!(pack_tokens_cached(&root, "demo", AppTheme::Dark), first);

    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(
        dir.join("widgets").join("pack.json"),
        r##"{"dark":{"AccentBrush":"#FF445566","WidgetAccent":"#FF000000"}}"##,
    )
    .expect("edit pack");
    assert_eq!(
        brush(&pack_tokens_cached(&root, "demo", AppTheme::Dark)),
        Some(TokenValue::Solid(Rgba::from_rgb(0x44, 0x55, 0x66)))
    );

    // Atomic replace: write a sibling then rename over the live file.
    let staged = dir.join("widgets").join("pack.json.tmp");
    std::fs::write(
        &staged,
        r##"{"dark":{"AccentBrush":"#FF778899","WidgetAccent":"#FF000000"}}"##,
    )
    .expect("stage");
    std::fs::rename(&staged, dir.join("widgets").join("pack.json")).expect("replace");
    assert_eq!(
        brush(&pack_tokens_cached(&root, "demo", AppTheme::Dark)),
        Some(TokenValue::Solid(Rgba::from_rgb(0x77, 0x88, 0x99)))
    );

    // Deletion resolves to empty; recreation reloads.
    std::fs::remove_file(dir.join("widgets").join("pack.json")).expect("delete");
    assert!(pack_tokens_cached(&root, "demo", AppTheme::Dark).is_empty());
    std::fs::write(
        dir.join("widgets").join("pack.json"),
        r##"{"dark":{"AccentBrush":"#FFAABBCC"}}"##,
    )
    .expect("recreate");
    assert_eq!(
        brush(&pack_tokens_cached(&root, "demo", AppTheme::Dark)),
        Some(TokenValue::Solid(Rgba::from_rgb(0xaa, 0xbb, 0xcc)))
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn windows_palette_comparison_tracks_the_resolved_layer() {
    let _guard = theme_test_guard();
    let palette = crate::windows_palette::read_for(true);
    ThemeManager::set_windows_palette(&palette);
    assert!(!windows_palette_differs(&palette));
}
