use super::*;

#[test]
fn dark_layers_override_common_tokens() {
    let manifest = WidgetPackManifest::from_str(
        r##"{
                "tokens": {"WidgetRadius": 12, "WidgetAccent": "#FF112233"},
                "dark": {"WidgetRadius": 14, "TextPrimary": "#FFFFFFFF"},
                "light": {"WidgetRadius": 8}
            }"##,
    )
    .unwrap();
    let dark = resolve_widget_tokens(&manifest, AppTheme::Dark, |_| None);
    assert_eq!(dark.problems, [] as [std::string::String; 0]);
    assert_eq!(
        dark.tokens.get("WidgetRadius"),
        Some(&TokenValue::CornerRadius(CornerRadius::uniform(14)))
    );
    assert_eq!(
        dark.tokens.get("WidgetAccent"),
        Some(&TokenValue::Solid(Rgba::from_rgb(0x11, 0x22, 0x33)))
    );
    let light = resolve_widget_tokens(&manifest, AppTheme::Light, |_| None);
    assert_eq!(
        light.tokens.get("WidgetRadius"),
        Some(&TokenValue::CornerRadius(CornerRadius::uniform(8)))
    );
    assert!(!light.tokens.contains_key("TextPrimary"));
}

#[test]
fn gradient_stops_positions_and_angle() {
    let value: Value = serde_json::from_str(
            r##"{"stops":["#FF000000","#FFFFFFFF","#80808080"],"positions":[0,50,100],"direction":"diagonal"}"##,
        )
        .unwrap();
    let TokenValue::Gradient(gradient) = convert(&value, TokenKind::Brush).unwrap() else {
        panic!("expected gradient")
    };
    assert_eq!(gradient.stops.len(), 3);
    assert_eq!(gradient.stops[1].position, 0.5);
    assert_eq!(gradient.end, (1.0, 1.0));

    let angled: Value =
        serde_json::from_str(r##"{"stops":["#FF000000","#FFFFFFFF"],"angle":90}"##).unwrap();
    let TokenValue::Gradient(gradient) = convert(&angled, TokenKind::Brush).unwrap() else {
        panic!("expected gradient")
    };
    assert!((gradient.start.0 - 0.0).abs() < 1e-9 && (gradient.start.1 - 0.5).abs() < 1e-9);
    assert!((gradient.end.0 - 1.0).abs() < 1e-9 && (gradient.end.1 - 0.5).abs() < 1e-9);
}

#[test]
fn bounds_and_problems_are_reported() {
    let manifest = WidgetPackManifest::from_str(
            r#"{"tokens":{"WidgetRadius":3000,"UnknownToken":5,"DockBackgroundMode":"Glass","CustomFont":"Inter"}}"#,
        )
        .unwrap();
    let result = resolve_widget_tokens(&manifest, AppTheme::Dark, |key| {
        if key == "UnknownToken" {
            None
        } else {
            Some(TokenKind::for_key(key))
        }
    });
    assert_eq!(result.problems.len(), 2);
    assert_eq!(
        result.tokens.get("DockBackgroundMode"),
        Some(&TokenValue::Mode("Glass".into()))
    );
    assert_eq!(
        result.tokens.get("CustomFont"),
        Some(&TokenValue::FontFamily("Inter".into()))
    );
    assert!(convert(&Value::from(4096.0), TokenKind::Double).is_none());
    assert!(parse_numbers(&Value::from("1,2,3,4,5")).is_none());
}

#[test]
fn radial_gradient_and_short_hex_colors_parse() {
    let value: Value = serde_json::from_str(
            r##"{"type":"radial","stops":["#fff","Transparent"],"center":[0.5,0.75],"origin":[0.5,0.8],"radius":[0.6,0.6]}"##,
        )
        .unwrap();
    let TokenValue::RadialGradient(g) = convert(&value, TokenKind::Brush).unwrap() else {
        panic!("expected radial gradient")
    };
    assert_eq!(g.stops[0].color, Rgba::from_rgb(255, 255, 255));
    assert_eq!(g.stops[1].color, Rgba::new(0, 0, 0, 0));
    assert_eq!(g.center, (0.5, 0.75));
    assert_eq!(g.origin, (0.5, 0.8));
    assert_eq!(g.radius, (0.6, 0.6));
    assert_eq!(
        convert(&Value::from("#ABCDEF"), TokenKind::Brush),
        Some(TokenValue::Solid(Rgba::from_rgb(0xAB, 0xCD, 0xEF)))
    );
}

#[test]
fn block_comments_are_stripped_without_touching_string_literals() {
    let manifest = WidgetPackManifest::from_str(
        r##"{
                /* a block comment with "quotes" and // inside */
                "tokens": { "WidgetAccent": "#12AB34", // line comment
                            "TextPrimary": "#FFF" },
            }"##,
    )
    .unwrap();
    assert_eq!(manifest.tokens.len(), 2);
    let resolved = resolve_widget_tokens(&manifest, AppTheme::Dark, |_| None);
    assert!(resolved.problems.is_empty(), "{:?}", resolved.problems);
    assert_eq!(
        resolved.tokens.get("WidgetAccent"),
        Some(&TokenValue::Solid(Rgba::from_rgb(0x12, 0xAB, 0x34)))
    );
}

#[test]
fn unknown_tokens_are_reported_instead_of_accepted() {
    let manifest = WidgetPackManifest::from_str(
        r##"{"tokens":{"NoSuchToken":5,"WidgetRadius":8,"AlsoUnknown":"#fff"}}"##,
    )
    .unwrap();
    let result = resolve_widget_tokens(&manifest, AppTheme::Dark, |_| None);
    assert_eq!(result.tokens.len(), 1);
    assert_eq!(result.problems.len(), 2);
    assert!(
        result
            .problems
            .iter()
            .any(|p| p.contains("Unknown token 'NoSuchToken'"))
    );
    assert!(
        result
            .problems
            .iter()
            .any(|p| p.contains("Unknown token 'AlsoUnknown'"))
    );
}

#[test]
fn solarized_dark_text_has_contrast_on_settings_surfaces() {
    let _guard = crate::theme::theme_test_guard();
    let root = Path::new(crate::resource!("themes"));
    let pack = WidgetPackManifest::load(&root.join("solarized").join("widgets"))
        .expect("load Solarized widget pack");
    let resolved = resolve_widget_tokens(&pack, AppTheme::Dark, |_| None);
    let color = |key: &str| {
        resolved
            .tokens
            .get(key)
            .and_then(crate::theme::token_rgba)
            .unwrap_or_else(|| panic!("missing Solarized color {key}"))
    };
    let primary = color("TextPrimary");
    let secondary = color("TextSecondary");
    for key in [
        "SettingsBackground",
        "SettingsControl",
        "SettingsControlHover",
    ] {
        let surface = color(key);
        assert!(secondary.contrast_ratio(surface) >= 4.5, "{key}");
        assert!(
            primary.contrast_ratio(surface) > secondary.contrast_ratio(surface),
            "{key}"
        );
    }
}

#[test]
fn bundled_packs_have_valid_manifests() {
    // Bundled files are shared with the other theme-parity tests; serialize so
    // a concurrent install/import cannot be observed half-written.
    let _guard = crate::theme::theme_test_guard();
    let root = Path::new(crate::resource!("themes"));
    for id in crate::fonts::BUNDLED_THEME_IDS {
        let pack = WidgetPackManifest::load(&root.join(id).join("widgets"))
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(pack.raw_for(AppTheme::Dark).len() <= MAX_TOKENS);
        assert!(pack.raw_for(AppTheme::Light).len() <= MAX_TOKENS);
        for theme in [AppTheme::Dark, AppTheme::Light] {
            let resolved = resolve_widget_tokens(&pack, theme, |_| None);
            assert!(
                resolved.problems.is_empty(),
                "{id} {theme:?}: {:?}",
                resolved.problems
            );
        }
        for (_key, value) in pack.raw_for(AppTheme::Dark) {
            let kind = TokenKind::for_key(_key);
            assert!(
                value.is_object() || value.is_string() || value.is_number(),
                "{_key} ({kind:?}) has an unsupported JSON value"
            );
        }
    }
}

#[test]
fn all_bundled_themes_meet_wcag_primary_button_contrast_across_modes_and_states() {
    let _guard = crate::theme::theme_test_guard();
    let root = Path::new(crate::resource!("themes"));
    for id in crate::fonts::BUNDLED_THEME_IDS {
        let pack = WidgetPackManifest::load(&root.join(id).join("widgets"))
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        for theme in [AppTheme::Dark, AppTheme::Light] {
            let resolved = resolve_widget_tokens(&pack, theme, |_| None);
            let accent = resolved
                .tokens
                .get("AccentBrush")
                .and_then(crate::theme::token_rgba)
                .unwrap_or_else(|| panic!("{id} {theme:?} missing AccentBrush"));
            let authored_fg = resolved
                .tokens
                .get("AccentText")
                .and_then(crate::theme::token_rgba);
            let fg = accent.best_foreground(authored_fg, 4.5);
            let fg_is_light = fg.luminance() > 0.5;
            let hover = if fg_is_light {
                accent.darken(0.1)
            } else {
                accent.lighten(0.1)
            };
            let pressed = if fg_is_light {
                accent.darken(0.2)
            } else {
                accent.lighten(0.2)
            };
            for (state, bg) in [("normal", accent), ("hover", hover), ("pressed", pressed)] {
                let ratio = bg.contrast_ratio(fg);
                assert!(
                    ratio >= 4.5,
                    "{id} {theme:?} {state} primary contrast {ratio:.2} < 4.5"
                );
            }
        }
    }
}

#[test]
fn token_keys_are_stored_canonically_and_canonical_wins() {
    let manifest = WidgetPackManifest::from_str(
        r##"{"dark": {
            "accentbrush": "#FF112233",
            "AccentBrush": "#FF445566",
            "WidgetAccent": "#FF111111",
            "widgetaccent": "#FF000000",
            "TEXTPRIMARY": "#FFFFFFFF"
        }}"##,
    )
    .unwrap();
    let dark = resolve_widget_tokens(&manifest, AppTheme::Dark, |_| None);
    assert_eq!(
        dark.tokens.get("AccentBrush"),
        Some(&TokenValue::Solid(Rgba::from_rgb(0x44, 0x55, 0x66))),
        "the canonical spelling must win over a case variant"
    );
    assert_eq!(
        dark.tokens.get("WidgetAccent"),
        Some(&TokenValue::Solid(Rgba::from_rgb(0x11, 0x11, 0x11))),
        "a later case variant must not override the canonical spelling"
    );
    assert_eq!(
        dark.tokens.get("TextPrimary"),
        Some(&TokenValue::Solid(Rgba::from_rgb(0xff, 0xff, 0xff))),
        "an uppercase variant must be stored under the canonical key"
    );
    assert!(!dark.tokens.contains_key("accentbrush"));
    assert!(!dark.tokens.contains_key("widgetaccent"));
}
