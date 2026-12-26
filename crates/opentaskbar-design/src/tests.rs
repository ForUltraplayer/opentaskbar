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
fn opposite_polarity_palette_does_not_inherit_custom_text_primary() {
    use super::theme::{apply_pack_tokens_to_palette, apply_token_overrides, theme_test_guard};
    use super::tokens::{Rgba, TokenMap, TokenValue};

    let _guard = theme_test_guard();
    let mut settings = opentaskbar_core::settings::DockSettings::default();
    settings.theme = opentaskbar_core::settings::AppTheme::Dark;
    super::theme::sync_from_settings(&settings);
    let mut overrides = TokenMap::new();
    overrides.insert(
        "TextPrimary".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(250, 250, 252)),
    );
    apply_token_overrides(overrides);

    assert_eq!(super::active_palette(true).text_primary, (250, 250, 252));
    assert_eq!(
        super::active_palette(false).text_primary,
        super::LIGHT.text_primary
    );

    apply_pack_tokens_to_palette(TokenMap::new());
    apply_token_overrides(TokenMap::new());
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
fn phase3_default_palettes_meet_wcag_aa_contrast_contracts() {
    use super::tokens::Rgba;
    let rgb = |(r, g, b): super::Rgb| Rgba::from_rgb(r, g, b);
    let blend = |fg: super::Rgb, bg: super::Rgb, alpha: f32| {
        let mix = |f: u8, b: u8| {
            (f32::from(f) * alpha + f32::from(b) * (1.0 - alpha))
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Rgba::from_rgb(mix(fg.0, bg.0), mix(fg.1, bg.1), mix(fg.2, bg.2))
    };

    for (name, pal) in [("dark", super::DARK), ("light", super::LIGHT)] {
        let canvas = rgb(pal.canvas);
        let surface = rgb(pal.surface);
        let switch_off = rgb(pal.switch_off);
        let switch_off_canvas = switch_off.contrast_ratio(canvas);
        let switch_off_surface = switch_off.contrast_ratio(surface);
        // WCAG 1.4.11 non-text UI component boundary >= 3.0:1 on canvas and surface.
        assert!(
            switch_off_canvas >= 3.0,
            "{name} switch_off vs canvas = {switch_off_canvas:.2}"
        );
        assert!(
            switch_off_surface >= 3.0,
            "{name} switch_off vs surface = {switch_off_surface:.2}"
        );
        // Primary and secondary text >= 4.5:1.
        let p_ratio = rgb(pal.text_primary).contrast_ratio(surface);
        let s_ratio = rgb(pal.text_secondary).contrast_ratio(surface);
        assert!(p_ratio >= 4.5);
        assert!(s_ratio >= 4.5);
        // `dim_fg` (0.82 alpha secondary text) >= 4.5:1 composited over surface.
        let dim = blend(pal.text_secondary, pal.surface, 0.82);
        let dim_ratio = dim.contrast_ratio(surface);
        assert!(
            dim_ratio >= 4.5,
            "{name} dim_fg (0.82) vs surface = {dim_ratio:.2}"
        );
        // Error banner glyph (`danger_fg`) over translucent danger tint >= 4.5:1.
        let banner_alpha = if name == "dark" { 0.12 } else { 0.09 };
        let banner_bg = blend(pal.danger, pal.surface, banner_alpha);
        let banner_ratio = rgb(pal.danger_fg).contrast_ratio(banner_bg);
        assert!(
            banner_ratio >= 4.5,
            "{name} error banner danger_fg = {banner_ratio:.2}"
        );
        eprintln!(
            "DEFAULT_CONTRAST {name} switch_off_canvas={switch_off_canvas:.2} switch_off_surface={switch_off_surface:.2} primary={p_ratio:.2} secondary={s_ratio:.2} dim_082={dim_ratio:.2} error_banner={banner_ratio:.2}"
        );
        // Primary accent and success foregrounds picked via `best_foreground` >= 4.5:1.
        for fill in [pal.accent, pal.success] {
            let bg = rgb(fill);
            let fg = bg.best_foreground(None, 4.5);
            assert!(
                fg.contrast_ratio(bg) >= 4.5,
                "{name} best_foreground on {fill:?} = {:.2}",
                fg.contrast_ratio(bg)
            );
        }
    }
}

#[test]
fn phase3_all_bundled_theme_packs_clear_aa_with_best_foreground() {
    use super::tokens::Rgba;
    let packs_dir =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources/themes");
    assert!(packs_dir.is_dir(), "expected resources/themes directory");
    let mut checked = 0usize;
    for entry in std::fs::read_dir(&packs_dir).expect("read themes dir") {
        let path = entry.expect("dir entry").path().join("widgets/pack.json");
        if !path.is_file() {
            continue;
        }
        let raw = std::fs::read_to_string(&path).expect("read theme pack");
        let json: serde_json::Value = serde_json::from_str(&raw).expect("parse theme pack");
        let dark = json.get("dark");
        let Some(accent_hex) = dark
            .and_then(|t| t.get("AccentBrush"))
            .and_then(|v| v.as_str())
        else {
            continue;
        };
        let preferred = dark
            .and_then(|t| t.get("AccentText"))
            .and_then(|v| v.as_str())
            .and_then(Rgba::from_hex);
        let accent = Rgba::from_hex(accent_hex).expect("valid AccentBrush hex");
        let white_ratio = Rgba::from_rgb(255, 255, 255).contrast_ratio(accent);
        let fg = accent.best_foreground(preferred, 4.5);
        let chosen_ratio = fg.contrast_ratio(accent);
        eprintln!(
            "PACK_CONTRAST {:?} accent={accent_hex} white={white_ratio:.2} best_fg={chosen_ratio:.2}",
            path.parent()
                .and_then(|p| p.parent())
                .and_then(|p| p.file_name())
                .unwrap_or_default()
        );
        assert!(
            chosen_ratio >= 4.5,
            "pack {path:?} accent {accent_hex} best_foreground contrast = {chosen_ratio:.2}"
        );
        checked += 1;
    }
    assert_eq!(checked, 12, "expected all 12 bundled theme packs");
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
        for role in [
            light.widget_accent,
            light.accent,
            light.widget_blue,
            light.success,
            light.warning,
            light.danger_fg,
        ] {
            assert!(
                rgb(role).contrast_ratio(surface) >= 4.5,
                "{role:?} on {bg:?}"
            );
        }
        assert!(rgb(light.switch_off).contrast_ratio(surface) >= 3.0);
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
