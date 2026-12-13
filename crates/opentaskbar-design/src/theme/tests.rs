use super::*;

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
    assert_eq!(m.stroke, transparent());
    assert_eq!(m.sheen, transparent());
    assert_eq!(m.border_material, transparent());
    assert_eq!(m.shadow_opacity, 0.0);
    assert_eq!(
        background_for_opacity(SurfaceBackground::TrueBlack, 0.0),
        SurfaceBackground::TrueBlack
    );
}

#[test]
fn user_border_override_wins_over_theme_stroke() {
    let state = ThemeState::default();
    let style = SurfaceStyle::new(
        SurfaceBackground::Glass,
        0.9,
        3.0,
        Some(Rgba::from_rgb(9, 8, 7)),
    );
    let m = state.build_with_style(SurfaceKind::Dock, style);
    assert_eq!(
        m.border_material,
        TokenValue::Solid(Rgba::from_rgb(9, 8, 7))
    );
    assert_eq!(m.border_thickness, 3.0);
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
    assert!(rx.try_recv().is_ok());
    assert!(ThemeManager::set_surface_opacity(f64::NAN).is_err());
    assert!(ThemeManager::set_settings_opacity(0.2).is_err());
    assert!(ThemeManager::set_border(SurfaceKind::Widget, 13.0, None).is_err());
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
