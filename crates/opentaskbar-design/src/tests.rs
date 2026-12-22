use super::parse_hex_rgb;

#[test]
fn unrelated_accent_override_does_not_override_danger() {
    use super::theme::{apply_pack_tokens_to_palette, apply_token_overrides, theme_test_guard};
    use super::tokens::{Rgba, TokenMap, TokenValue};

    let _guard = theme_test_guard();
    apply_pack_tokens_to_palette(TokenMap::new());
    apply_token_overrides(TokenMap::new());
    let default_danger = super::active_palette(true).danger;
    let mut overrides = TokenMap::new();
    overrides.insert(
        "WidgetAccent".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(0, 255, 0)),
    );
    apply_token_overrides(overrides.clone());
    assert_eq!(super::active_palette(true).danger, default_danger);
    overrides.insert(
        "SurfaceDanger".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(180, 20, 30)),
    );
    apply_token_overrides(overrides);
    let custom = super::active_palette(true);
    assert_eq!(custom.danger, (180, 20, 30));
    assert_ne!(custom.danger_fg, super::DARK.danger_fg);
    assert_ne!(custom.danger_hover_bg, super::DARK.danger_hover_bg);
    apply_token_overrides(TokenMap::new());
    let restored = super::active_palette(true);
    assert_eq!(restored.danger_fg, super::DARK.danger_fg);
    assert_eq!(restored.danger_hover_bg, super::DARK.danger_hover_bg);
}

#[test]
fn shared_palette_primitive_keeps_semantic_overrides_independent() {
    use super::theme::{apply_pack_tokens_to_palette, apply_token_overrides, theme_test_guard};
    use super::tokens::{Rgba, TokenMap, TokenValue};

    let _guard = theme_test_guard();
    apply_pack_tokens_to_palette(TokenMap::new());
    apply_token_overrides(TokenMap::new());
    let baseline = super::active_palette(true);

    let mut overrides = TokenMap::new();
    overrides.insert(
        "WidgetBlue".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(1, 2, 3)),
    );
    apply_token_overrides(overrides);
    let blue_only = super::active_palette(true);
    assert_eq!(blue_only.widget_blue, (1, 2, 3));
    assert_eq!(
        blue_only.selected_fg, baseline.selected_fg,
        "WidgetBlue must not override WidgetSelectedForeground"
    );

    let mut overrides = TokenMap::new();
    overrides.insert(
        "WidgetSelectedForeground".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(9, 8, 7)),
    );
    apply_token_overrides(overrides);
    let selected_only = super::active_palette(true);
    assert_eq!(selected_only.selected_fg, (9, 8, 7));
    assert_eq!(
        selected_only.widget_blue, baseline.widget_blue,
        "WidgetSelectedForeground must not override WidgetBlue"
    );
    apply_token_overrides(TokenMap::new());
}

#[test]
fn surface_colors_accept_short_hex_and_named_colors() {
    assert_eq!(parse_hex_rgb("#38BDF8"), Some((0x38, 0xBD, 0xF8)));
    assert_eq!(parse_hex_rgb("#0af"), Some((0, 0xAA, 0xFF)));
    assert_eq!(parse_hex_rgb("#80FF0000"), Some((255, 0, 0)));
    assert_eq!(parse_hex_rgb("Transparent"), Some((0, 0, 0)));
    assert_eq!(parse_hex_rgb("not-a-color"), None);
}

#[test]
fn remaining_quota_and_low_capacity_colors() {
    let pal = super::palette(true);
    assert!((super::remaining_quota_ratio(0.76) - 0.24).abs() < 0.001);
    assert_eq!(super::level_color(&pal, 0.24), pal.danger);
    assert_eq!(super::level_color(&pal, 0.4), pal.warning);
    assert_eq!(super::level_color(&pal, 0.8), pal.success);
}

#[test]
fn selected_foreground_reuses_widget_blue() {
    assert_eq!(super::DARK.selected_fg, super::DARK.widget_blue);
    assert_eq!(super::LIGHT.selected_fg, super::LIGHT.widget_blue);
}

#[test]
fn light_palette_meets_wcag_aa_contrast_on_neutral_surfaces() {
    use super::tokens::Rgba;

    let light = super::LIGHT;
    let rgb = |(r, g, b)| Rgba::from_rgb(r, g, b);
    let primary = rgb(light.text_primary);
    let secondary = rgb(light.text_secondary);
    for bg in [light.canvas, light.surface, light.sidebar, light.elevated] {
        let surface = rgb(bg);
        assert!(
            primary.contrast_ratio(surface) >= 4.5,
            "primary text contrast below WCAG AA on {bg:?}"
        );
        assert!(
            secondary.contrast_ratio(surface) >= 4.5,
            "secondary text contrast below WCAG AA on {bg:?}"
        );
    }
}
