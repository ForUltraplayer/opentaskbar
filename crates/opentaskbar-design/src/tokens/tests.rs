use super::*;

#[test]
fn elevation_layers_preserve_the_settings_surface_geometry() {
    let geometry = |layer: ShadowLayer| (layer.offset_y, layer.blur);
    assert_eq!(geometry(ElevationTokens::PREVIEW), (2.0, 4.0));
    assert_eq!(geometry(ElevationTokens::POPOVER), (10.0, 28.0));
    assert_eq!(geometry(ElevationTokens::DIALOG_CONTACT), (3.0, 12.0));
    assert_eq!(geometry(ElevationTokens::DIALOG_LIFT), (26.0, 80.0));
}

#[test]
fn parses_argb_and_rrggbb_hex() {
    assert_eq!(
        Rgba::from_hex("#FF112233"),
        Some(Rgba::new(0x11, 0x22, 0x33, 0xFF))
    );
    assert_eq!(
        Rgba::from_hex("80AABBCC"),
        Some(Rgba::new(0xAA, 0xBB, 0xCC, 0x80))
    );
    assert_eq!(Rgba::from_hex("#fff"), Some(Rgba::from_rgb(255, 255, 255)));
    assert_eq!(Rgba::from_hex("#0f0"), Some(Rgba::from_rgb(0, 255, 0)));
    assert_eq!(Rgba::from_hex("#8f00"), Some(Rgba::new(255, 0, 0, 0x88)));
    assert_eq!(Rgba::from_hex("Transparent"), Some(Rgba::new(0, 0, 0, 0)));
    assert_eq!(
        Rgba::from_hex("  slategray "),
        Some(Rgba::from_rgb(112, 128, 144))
    );
    assert_eq!(Rgba::from_hex("#12"), None);
}

#[test]
fn unicode_and_non_ascii_hex_input_returns_none_without_panicking() {
    // Regression: `from_hex` used byte-length dispatch but sliced `&str` at
    // byte offsets, panicking on multi-byte input inside the UI thread.
    assert_eq!(Rgba::from_hex("aééa"), None); // 6 bytes, split mid-character.
    assert_eq!(Rgba::from_hex("éééé"), None); // 8 bytes, non-ASCII nibbles.
    assert_eq!(Rgba::from_hex("#éé"), None);
    assert_eq!(Rgba::from_hex(" café "), None);
    assert_eq!(Rgba::from_hex("😀😀"), None);
    // Valid input is unaffected.
    assert_eq!(
        Rgba::from_hex("#A1B2C3"),
        Some(Rgba::new(0xA1, 0xB2, 0xC3, 0xFF))
    );
}

#[test]
fn opacity_helpers_share_one_non_finite_rule() {
    assert_eq!(clamp_opacity(f64::NAN), 0.0);
    assert_eq!(clamp_opacity(f64::INFINITY), 0.0); // non-finite = no surface
    assert_eq!(clamp_opacity(-2.0), 0.0);
    assert_eq!(alpha_from_opacity(f64::NAN), 0);
    assert_eq!(alpha_from_opacity(0.5), 128);
    assert_eq!(Rgba::from_rgb(1, 2, 3).scaled_alpha(f64::NAN).a, 0);
}

#[test]
fn editor_token_registry_covers_the_reference_editor_and_pack_keys() {
    assert_eq!(editor_token_count(), 48);
    assert_eq!(
        editor_token_kind("DockBackgroundMode"),
        Some(TokenKind::Mode)
    );
    assert_eq!(
        editor_token_kind("Dockradius"),
        Some(TokenKind::CornerRadius)
    );
    assert_eq!(editor_token_kind("WidgetAccent"), Some(TokenKind::Brush));
    assert_eq!(editor_token_kind("NoSuchToken"), None);
    // Keys without a live consumer were removed from the registry. The
    // per-surface opacity keys are owned by the typed settings fields, so a
    // token override must never shadow them.
    for removed in [
        "InterfaceFont",
        "SettingsPageInset",
        "TextSizeBody",
        "MenuOpacity",
        "WidgetOpacity",
        "SettingsOpacity",
    ] {
        assert_eq!(
            editor_token_kind(removed),
            None,
            "{removed} must stay unregistered"
        );
    }
}

#[test]
fn gradient_angle_convention_has_one_source() {
    // reference: 0 = bottom→top, 90 = left→right, 180 = top→bottom.
    let (start, end) = gradient_endpoints(0.0);
    assert!((start.1 - 1.0).abs() < 1e-9 && (end.1 - 0.0).abs() < 1e-9);
    let (start, end) = gradient_endpoints(90.0);
    assert!((start.0 - 0.0).abs() < 1e-9 && (end.0 - 1.0).abs() < 1e-9);
    let (start, end) = gradient_endpoints(180.0);
    assert!((start.1 - 0.0).abs() < 1e-9 && (end.1 - 1.0).abs() < 1e-9);
    assert_eq!(picker_to_theme_angle(90.0), 180.0);
    assert_eq!(theme_to_picker_angle(180.0), 90.0);
    let g = Gradient::angled(
        vec![
            GradientStop {
                color: Rgba::from_rgb(0, 0, 0),
                position: 0.0,
            },
            GradientStop {
                color: Rgba::from_rgb(255, 255, 255),
                position: 1.0,
            },
        ],
        180.0,
    );
    assert!((g.start.0 - 0.5).abs() < 1e-9 && (g.start.1 - 0.0).abs() < 1e-9);
    assert!((g.end.0 - 0.5).abs() < 1e-9 && (g.end.1 - 1.0).abs() < 1e-9);
}

#[test]
fn typography_roles_match_the_figma_foundation_metrics() {
    let metrics = [
        (TypeRole::Display, 30.0, 40.0, 600),
        (TypeRole::PageTitle, 24.0, 32.0, 600),
        (TypeRole::SectionTitle, 18.0, 26.0, 600),
        (TypeRole::Subheading, 16.0, 24.0, 600),
        (TypeRole::Body, 14.0, 20.0, 400),
        (TypeRole::Control, 13.0, 18.0, 500),
        (TypeRole::ControlNumeric, 11.5, 16.0, 600),
        (TypeRole::Compact, 12.0, 16.0, 500),
        (TypeRole::Caption, 12.0, 16.0, 400),
        (TypeRole::Metadata, 11.0, 16.0, 400),
        (TypeRole::ChipPrimary, 13.0, 18.0, 600),
        (TypeRole::ChipSecondary, 11.0, 16.0, 400),
        (TypeRole::ChipNumeric, 14.0, 18.0, 600),
        (TypeRole::SectionHeader, 13.0, 18.0, 600),
        (TypeRole::RowTitle, 13.0, 18.0, 600),
        (TypeRole::StatusText, 12.0, 16.0, 500),
    ];

    for (role, size, line, weight) in metrics {
        assert_eq!(
            role.spec(),
            TypeSpec {
                size_dip: size,
                line_dip: line,
                weight,
            }
        );
    }
}

#[test]
fn tabular_figures_are_limited_to_numeric_roles() {
    assert!(TypeRole::ControlNumeric.tabular_figures());
    assert!(TypeRole::ChipNumeric.tabular_figures());
    for role in [
        TypeRole::Body,
        TypeRole::Control,
        TypeRole::Metadata,
        TypeRole::ChipPrimary,
    ] {
        assert!(!role.tabular_figures());
    }
}

#[test]
fn wcag_luminance_picks_foreground() {
    assert_eq!(
        Rgba::from_rgb(0, 0, 0).contrast_foreground(),
        Rgba::from_rgb(255, 255, 255)
    );
    assert_eq!(
        Rgba::from_rgb(255, 255, 255).contrast_foreground(),
        Rgba::from_rgb(0, 0, 0)
    );
}

#[test]
fn foreground_meets_normal_text_contrast_for_opaque_colors() {
    for channel in 0..=255 {
        let color = Rgba::from_rgb(channel, channel, channel);
        assert!(color.contrast_ratio(color.contrast_foreground()) >= 4.5);
    }
    for color in [
        Rgba::from_rgb(56, 189, 248),
        Rgba::from_rgb(215, 153, 33),
        Rgba::from_rgb(42, 161, 152),
        Rgba::from_rgb(255, 0, 0),
        Rgba::from_rgb(0, 255, 0),
        Rgba::from_rgb(0, 0, 255),
    ] {
        assert!(color.contrast_ratio(color.contrast_foreground()) >= 4.5);
    }
}

#[test]
fn composite_over_and_best_foreground_honor_wcag_minimum() {
    let backdrop = Rgba::from_rgb(24, 24, 28);
    let overlay = Rgba::new(56, 189, 248, 128);
    let composited = overlay.composite_over(backdrop);
    assert_eq!(composited.a, 255);
    assert!(composited.r > backdrop.r && composited.r < overlay.r);

    // Authored foreground passing >= 4.5 is preserved.
    let catppuccin_dark_accent = Rgba::from_rgb(0xCB, 0xA6, 0xF7);
    let authored_fg = Rgba::from_rgb(0x1E, 0x1E, 0x2E);
    assert_eq!(
        catppuccin_dark_accent.best_foreground(Some(authored_fg), 4.5),
        authored_fg
    );

    // Low-contrast authored foreground falls back to highest-contrast candidate.
    let low_contrast_fg = Rgba::from_rgb(0xE0, 0xE0, 0xE0);
    let chosen = catppuccin_dark_accent.best_foreground(Some(low_contrast_fg), 4.5);
    assert!(catppuccin_dark_accent.contrast_ratio(chosen) >= 4.5);
}

#[test]
fn corner_radius_forms() {
    assert_eq!(
        CornerRadius::parse("17,17,0,0"),
        Some(CornerRadius {
            top_left: 17,
            top_right: 17,
            bottom_right: 0,
            bottom_left: 0
        })
    );
    assert_eq!(
        CornerRadius::parse("8,4"),
        Some(CornerRadius {
            top_left: 8,
            top_right: 4,
            bottom_right: 8,
            bottom_left: 4
        })
    );
    assert_eq!(CornerRadius::parse("6"), Some(CornerRadius::uniform(6)));
}

#[test]
fn interaction_overlay_alphas_keep_hover_below_pressed() {
    for dark in [true, false] {
        let hover = InteractionTokens::hover_overlay_alpha(dark);
        let pressed = InteractionTokens::pressed_overlay_alpha(dark);
        assert!(hover > 0 && hover < pressed, "dark={dark}");
    }
    assert!(
        InteractionTokens::hover_overlay_alpha(true)
            > InteractionTokens::hover_overlay_alpha(false)
    );
    assert!(
        InteractionTokens::pressed_overlay_alpha(true)
            > InteractionTokens::pressed_overlay_alpha(false)
    );
}

#[test]
fn layered_lookup_orders_packs_above_windows() {
    let mut base = TokenMap::new();
    base.insert(
        "AccentBrush".into(),
        TokenValue::Solid(Rgba::from_rgb(1, 2, 3)),
    );
    let mut pack = TokenMap::new();
    pack.insert(
        "AccentBrush".into(),
        TokenValue::Solid(Rgba::from_rgb(9, 9, 9)),
    );
    let value = resolve_layered(&[&base, &pack], "AccentBrush");
    assert_eq!(value, Some(&TokenValue::Solid(Rgba::from_rgb(9, 9, 9))));
}

#[test]
fn shared_f32_easing_curves_clamp_and_handle_nan() {
    assert_eq!(cubic_ease_out(-1.0), 0.0);
    assert_eq!(cubic_ease_out(2.0), 1.0);
    assert_eq!(cubic_ease_out(f32::NAN), 0.0);
    assert!(cubic_ease_out(0.5) > 0.5);
    assert_eq!(ease_in_out_f32(-1.0), 0.0);
    assert_eq!(ease_in_out_f32(2.0), 1.0);
    assert_eq!(ease_in_out_f32(f32::NAN), 0.0);
    assert!((ease_in_out_f32(0.5) - 0.5).abs() < 1e-6);
}

#[test]
fn best_foreground_guarantees_wcag_aa_across_accent_matrix_and_rgb_gamut() {
    let white = Rgba::from_rgb(255, 255, 255);
    let black = Rgba::from_rgb(0, 0, 0);
    let accents = [
        ("white", Rgba::from_rgb(255, 255, 255)),
        ("black", Rgba::from_rgb(0, 0, 0)),
        ("light_gray", Rgba::from_rgb(209, 213, 219)),
        ("dark_gray", Rgba::from_rgb(55, 65, 81)),
        ("pink", Rgba::from_rgb(236, 72, 153)),
        ("purple", Rgba::from_rgb(139, 92, 246)),
        ("blue", Rgba::from_rgb(59, 130, 246)),
        ("red", Rgba::from_rgb(239, 68, 68)),
        ("orange", Rgba::from_rgb(249, 115, 22)),
        ("yellow", Rgba::from_rgb(250, 204, 21)),
        ("green", Rgba::from_rgb(34, 197, 94)),
        ("cyan", Rgba::from_rgb(6, 182, 212)),
        ("low_sat_lavender", Rgba::from_rgb(186, 184, 204)),
        ("high_sat_lime", Rgba::from_rgb(83, 252, 24)),
        ("boundary_mid", Rgba::from_rgb(118, 118, 118)),
        ("boundary_warm", Rgba::from_rgb(160, 110, 60)),
    ];
    let backdrops = [
        ("dark", Rgba::from_rgb(0x18, 0x18, 0x1c)),
        ("light", Rgba::from_rgb(0xfa, 0xfa, 0xfa)),
    ];

    for (name, bg) in accents {
        let fg_text = bg.best_foreground(Some(white), 4.5);
        assert!(
            bg.contrast_ratio(fg_text) >= 4.5,
            "{name} text contrast too low: bg={bg:?} fg={fg_text:?} ratio={:.3}",
            bg.contrast_ratio(fg_text)
        );
        let fg_icon = bg.best_foreground(Some(black), 3.0);
        assert!(
            bg.contrast_ratio(fg_icon) >= 3.0,
            "{name} icon contrast too low: bg={bg:?} fg={fg_icon:?} ratio={:.3}",
            bg.contrast_ratio(fg_icon)
        );
        for (bd_name, backdrop) in backdrops {
            for alpha in [255_u8, 217, 160, 128] {
                let fill = Rgba::new(bg.r, bg.g, bg.b, alpha);
                let composited = fill.composite_over(backdrop);
                let fg = fill.best_foreground_over(backdrop, Some(white), 4.5);
                assert!(
                    composited.contrast_ratio(fg) >= 4.5,
                    "{name}@{alpha} over {bd_name} contrast too low: comp={composited:?} fg={fg:?} ratio={:.3}",
                    composited.contrast_ratio(fg)
                );
            }
        }
    }

    // Broad 17x17x17 RGB gamut property sweep (4,913 colors).
    let steps = (0..=16_u16).map(|i| (i * 16).min(255) as u8);
    for r in steps.clone() {
        for g in steps.clone() {
            for b in steps.clone() {
                let bg = Rgba::from_rgb(r, g, b);
                let fg = bg.best_foreground(None, 4.5);
                assert!(
                    bg.contrast_ratio(fg) >= 4.5,
                    "gamut failure at ({r},{g},{b}): fg={fg:?} ratio={:.3}",
                    bg.contrast_ratio(fg)
                );
            }
        }
    }
}
