use super::{
    DropdownOption, Duration, Instant, SearchDebounce, SharedString, StepKind, StepMode,
    clamp_scroll_top, compute_popover_placement, filter_dropdown_options, fold_search_text,
    no_results_message, options_fingerprint, repeat_delay, scroll_top_for_active,
    scroll_top_from_wheel, step_amount, step_index, visible_row_range,
};

#[test]
fn shadow_layer_preserves_palette_colour_and_logical_geometry() {
    use opentaskbar_design::tokens::ElevationTokens;

    let color = gpui::hsla(0.0, 0.0, 0.0, 0.45);
    let shadow = super::shadow_layer(color, ElevationTokens::POPOVER);
    assert_eq!(shadow.color, color);
    assert_eq!(shadow.offset, gpui::point(gpui::px(0.0), gpui::px(10.0)));
    assert_eq!(shadow.blur_radius, gpui::px(28.0));
    assert_eq!(shadow.spread_radius, gpui::px(0.0));
    assert!(!shadow.inset);
}

fn stock_colors(is_dark: bool) -> super::SettingsColors {
    let palette = opentaskbar_design::palette(is_dark);
    super::SettingsColors {
        palette,
        accent_text: None,
        border: palette.border_rgb,
        focus: None,
        customized: false,
    }
}

#[test]
fn authored_settings_colors_respect_contrast_and_customization() {
    use opentaskbar_design::tokens::Rgba;

    let mut colors = stock_colors(true);
    colors.palette.accent = (255, 255, 255);
    colors.accent_text = Some(Rgba::from_rgb(0, 0, 0));
    colors.border = (12, 34, 56);
    colors.focus = Some(Rgba::from_rgb(120, 200, 255));
    colors.customized = true;
    let theme = super::UiTheme::from_colors(colors, true);
    assert_eq!(theme.accent_fg, 0x0000_00ff);
    assert_eq!(theme.border, 0x0c22_38ff);
    assert_eq!(theme.focus_indicator, 0x78c8_ffff);
    assert_eq!(theme.line_strong, theme.focus_indicator);

    colors.focus = Some(Rgba::from_rgb(24, 24, 28));
    let low_contrast = super::UiTheme::from_colors(colors, true);
    assert_eq!(low_contrast.focus_indicator, 0xffff_ff73);
    colors.focus = Some(Rgba::from_rgb(120, 200, 255));
    colors.customized = false;
    let stock = super::UiTheme::from_colors(colors, true);
    assert_eq!(stock.focus_indicator, 0xffff_ff73);
}

#[test]
fn button_variants_have_distinct_semantics_and_readable_fills() {
    use opentaskbar_design::{self, tokens::Rgba};

    let unpack = |color: u32| {
        Rgba::new(
            (color >> 24) as u8,
            (color >> 16) as u8,
            (color >> 8) as u8,
            color as u8,
        )
    };
    for is_dark in [false, true] {
        let theme = super::UiTheme::from_colors(stock_colors(is_dark), is_dark);
        let primary = super::button_colors(&theme, super::ButtonVariant::Primary);
        let secondary = super::button_colors(&theme, super::ButtonVariant::Secondary);
        let danger = super::button_colors(&theme, super::ButtonVariant::Danger);
        let danger_subtle = super::button_colors(&theme, super::ButtonVariant::DangerSubtle);
        let warning = super::button_colors(&theme, super::ButtonVariant::Warning);

        assert_ne!(primary.bg, secondary.bg);
        assert_ne!(danger.bg, danger_subtle.bg);
        assert_ne!(warning.bg, secondary.bg);
        assert_eq!(danger.bg, theme.destructive);
        assert_eq!(danger_subtle.bg, theme.destructive_soft);
        assert_eq!(warning.bg, theme.warning_soft);
        for bg in [danger.bg, danger.hover_bg] {
            assert!(unpack(bg).contrast_ratio(unpack(danger.fg)) >= 4.5);
        }

        let surface = unpack(theme.surface_muted);
        let warning_bg = unpack(theme.warning_soft).composite_over(surface);
        assert!(warning_bg.contrast_ratio(unpack(warning.fg)) >= 4.5);
    }
}

#[test]
fn settings_controls_share_one_height_and_readable_description_measure() {
    assert_eq!(super::CONTROL_HEIGHT, 32.0);
    assert_eq!(super::INPUT_HEIGHT, 28.0);
    assert_eq!(super::CONTROL_RAIL_WIDTH, 164.0);
    assert!((24.0..=28.0).contains(&super::WIDGET_ICON_SLOT));
    const {
        assert!(super::WIDGET_ICON_GLYPH < super::WIDGET_ICON_SLOT);
        assert!(super::SETTING_ICON_GLYPH < super::SETTING_ICON_SLOT);
    }
    assert_eq!(super::SETTING_ICON_SLOT, 28.0);
    assert!((320.0..=520.0).contains(&super::SETTING_DESCRIPTION_MAX_WIDTH));
}

#[test]
fn primary_button_colors_keep_text_contrast_on_hover() {
    use opentaskbar_design::{self, tokens::Rgba};

    let unpack =
        |color: u32| Rgba::from_rgb((color >> 24) as u8, (color >> 16) as u8, (color >> 8) as u8);
    for is_dark in [false, true] {
        let mut colors = stock_colors(is_dark);
        for accent in [colors.palette.accent, (128, 128, 128), (42, 161, 152)] {
            colors.palette.accent = accent;
            let theme = super::UiTheme::from_colors(colors, is_dark);
            let foreground = unpack(theme.accent_fg);
            assert!(unpack(theme.accent).contrast_ratio(foreground) >= 4.5);
            assert!(unpack(theme.accent_hover).contrast_ratio(foreground) >= 4.5);
            assert!(unpack(theme.accent_pressed).contrast_ratio(foreground) >= 4.5);
            assert_eq!(theme.accent_hover & 0xff, 0xff);
            assert_eq!(theme.accent_pressed & 0xff, 0xff);
        }
    }
}

fn options(labels: &[&str]) -> Vec<DropdownOption> {
    labels
        .iter()
        .map(|label| DropdownOption {
            label: SharedString::from((*label).to_owned()),
            flag_path: None,
            glyph: None,
            selected: false,
            on_select: std::rc::Rc::new(|_, _| {}),
        })
        .collect()
}

#[test]
fn filter_is_case_insensitive_and_matches_every_token() {
    let opts = options(&["Ankara", "İstanbul", "İzmir", "Antalya"]);
    assert_eq!(filter_dropdown_options(&opts, ""), vec![0, 1, 2, 3]);
    assert_eq!(filter_dropdown_options(&opts, "ANKARA"), vec![0]);
    assert_eq!(filter_dropdown_options(&opts, "  an  "), vec![0, 1, 3]);
    assert_eq!(filter_dropdown_options(&opts, "an ar"), vec![0]);
    assert_eq!(filter_dropdown_options(&opts, "istanbul"), vec![1]);
}

#[test]
fn filter_folds_turkish_and_international_case_and_accents() {
    let opts = options(&[
        "İstanbul",
        "İzmir",
        "Türkiye",
        "São Paulo",
        "Zürich",
        "Łódź",
    ]);
    for query in ["Istanbul", "istanbul", "ISTANBUL", "İSTANBUL"] {
        assert_eq!(filter_dropdown_options(&opts, query), vec![0], "{query}");
    }
    for query in ["İzmir", "izmir", "IZMIR"] {
        assert_eq!(filter_dropdown_options(&opts, query), vec![1], "{query}");
    }
    for query in ["Türkiye", "turkiye", "TURKIYE"] {
        assert_eq!(filter_dropdown_options(&opts, query), vec![2], "{query}");
    }
    assert_eq!(filter_dropdown_options(&opts, "sao paulo"), vec![3]);
    assert_eq!(filter_dropdown_options(&opts, "zurich"), vec![4]);
    assert_eq!(filter_dropdown_options(&opts, "lodz"), vec![5]);
    // Display labels stay untouched; only the comparison copy is folded.
    assert_eq!(opts[0].label.as_ref(), "İstanbul");
    assert_eq!(fold_search_text("Türkiye"), "turkiye");
}

#[test]
fn virtual_slice_covers_viewport_with_overscan_clamped_at_both_ends() {
    assert_eq!(visible_row_range(0, 0, 8, 2), 0..0);
    assert_eq!(visible_row_range(1000, 0, 8, 2), 0..10);
    assert_eq!(visible_row_range(1000, 100, 8, 2), 98..110);
    assert_eq!(visible_row_range(1000, 999, 8, 2), 990..1000);
    assert_eq!(visible_row_range(5, 0, 8, 2), 0..5);
    assert_eq!(visible_row_range(1000, 10, 0, 2), 0..0);
    // Exhaustive invariants: bounded work regardless of list size or offset.
    for total in [1usize, 8, 9, 100, 5000] {
        for top in [0usize, 1, total / 2, total] {
            let range = visible_row_range(total, top, 8, 2);
            assert!(range.start <= range.end && range.end <= total);
            assert!(range.end - range.start <= 12);
        }
    }
}

#[test]
fn virtual_scroll_tracks_active_row_without_jitter() {
    assert_eq!(scroll_top_for_active(3, 0, 8), 0);
    assert_eq!(scroll_top_for_active(8, 0, 8), 1);
    assert_eq!(scroll_top_for_active(2, 5, 8), 2);
    assert_eq!(scroll_top_for_active(5, 5, 8), 5);
    assert_eq!(scroll_top_for_active(0, 0, 0), 0);
}

#[test]
fn search_debounce_settles_before_reusing_the_filter() {
    let now = Instant::now();
    let mut debounce = SearchDebounce::new(Duration::from_millis(120));
    assert!(debounce.observe("a", now));
    assert!(!debounce.observe("a", now + Duration::from_millis(10)));
    assert!(!debounce.settled(now + Duration::from_millis(10)));
    assert!(debounce.observe("an", now + Duration::from_millis(20)));
    assert!(!debounce.settled(now + Duration::from_millis(139)));
    assert!(debounce.settled(now + Duration::from_millis(140)));
    assert!(!debounce.observe("an", now + Duration::from_millis(200)));
}

#[test]
fn no_results_uses_the_shared_search_no_results_key() {
    let message = no_results_message();
    assert_eq!(
        &message[..],
        super::loc::t(super::loc::Key::SearchNoResults)
    );
    assert_ne!(message.len(), 0);
}

#[test]
fn stepper_modifiers_select_fine_normal_and_coarse_increments() {
    assert_eq!(StepKind::from_modifiers(false, false), StepKind::Normal);
    assert_eq!(StepKind::from_modifiers(true, false), StepKind::Fine);
    assert_eq!(StepKind::from_modifiers(false, true), StepKind::Coarse);
    assert_eq!(StepKind::from_modifiers(true, true), StepKind::Coarse);
    assert_eq!(step_amount(1, StepKind::Normal), 1);
    assert_eq!(step_amount(1, StepKind::Fine), 1);
    assert_eq!(step_amount(1, StepKind::Coarse), 10);
    assert_eq!(step_amount(200, StepKind::Fine), 20);
    assert_eq!(step_amount(200, StepKind::Normal), 200);
    assert_eq!(step_amount(200, StepKind::Coarse), 2000);
    assert_eq!(step_amount(0, StepKind::Normal), 1);
}

#[test]
fn stepper_repeat_starts_delayed_then_accelerates() {
    assert_eq!(repeat_delay(0), Duration::from_millis(350));
    assert_eq!(repeat_delay(1), Duration::from_millis(110));
    let mut previous = repeat_delay(1);
    for tick in 2..=8 {
        let delay = repeat_delay(tick);
        assert!(delay <= previous, "repeat must not slow down");
        assert!(delay >= Duration::from_millis(25));
        previous = delay;
    }
    assert_eq!(repeat_delay(100), Duration::from_millis(25));
}

#[test]
fn index_stepping_preserves_wrap_and_clamp_policies() {
    assert_eq!(step_index(0, 5, -1, StepMode::Wrap), 4);
    assert_eq!(step_index(4, 5, 1, StepMode::Wrap), 0);
    assert_eq!(step_index(0, 5, -1, StepMode::Clamp), 0);
    assert_eq!(step_index(4, 5, 1, StepMode::Clamp), 4);
    assert_eq!(step_index(2, 0, 1, StepMode::Wrap), 0);
}

#[test]
fn option_fingerprint_detects_same_length_replacement() {
    let before = options(&["Ankara", "Izmir"]);
    let mut after = options(&["Ankara", "Izmir"]);
    assert_eq!(options_fingerprint(&before), options_fingerprint(&after));
    after[1].label = SharedString::from("İzmir".to_owned());
    assert_ne!(options_fingerprint(&before), options_fingerprint(&after));
    let mut selected = options(&["Ankara", "Izmir"]);
    selected[0].selected = true;
    assert_ne!(options_fingerprint(&before), options_fingerprint(&selected));
}

#[test]
fn scroll_top_uses_one_bound_for_keyboard_and_wheel() {
    assert_eq!(clamp_scroll_top(50, 100, 8), 50);
    assert_eq!(clamp_scroll_top(120, 100, 8), 92);
    assert_eq!(clamp_scroll_top(3, 5, 8), 0);
    assert_eq!(clamp_scroll_top(0, 0, 8), 0);
}

#[test]
fn wheel_delta_moves_rows_and_clamps_at_both_ends() {
    // The virtualized list uses a 30 px row and a 6-row viewport.
    // GPUI delivers negative delta_y when scrolling down and positive when scrolling up.
    let (len, viewport) = (100, 6);
    assert_eq!(scroll_top_from_wheel(0, 0.0, len, viewport), 0);
    assert_eq!(
        scroll_top_from_wheel(0, 30.0, len, viewport),
        0,
        "scrolling up at top clamps to 0"
    );
    assert_eq!(
        scroll_top_from_wheel(0, -30.0, len, viewport),
        1,
        "negative delta scrolls one row down"
    );
    assert_eq!(
        scroll_top_from_wheel(2, 15.0, len, viewport),
        1,
        "positive half row rounds up"
    );
    assert_eq!(scroll_top_from_wheel(2, -15.0, len, viewport), 3);
    assert_eq!(
        scroll_top_from_wheel(3, -90.0, len, viewport),
        6,
        "negative delta scrolls three rows down"
    );
    assert_eq!(
        scroll_top_from_wheel(94, -90.0, len, viewport),
        94,
        "bottom clamps at len - viewport"
    );
    // Short list never scrolls past its last row.
    assert_eq!(scroll_top_from_wheel(0, -300.0, 3, 6), 0);
    assert_eq!(scroll_top_from_wheel(0, -300.0, 0, 6), 0);
    // Monotonic: larger negative deltas never move the offset upward.
    let mut prev = 0;
    for rows in 0..20 {
        let top = scroll_top_from_wheel(0, -(rows as f32) * 30.0, len, viewport);
        assert!(top >= prev);
        prev = top;
    }
}

#[test]
fn switch_thumb_is_muted_only_when_off() {
    let theme = super::UiTheme::new(true);
    assert_eq!(super::switch_thumb_color(&theme, true), theme.switch_thumb);
    let off = super::switch_thumb_color(&theme, false);
    assert_ne!(off, theme.switch_thumb);
    assert_eq!(off & 0xffff_ff00, theme.switch_thumb & 0xffff_ff00);
    assert!((off & 0xff) < (theme.switch_thumb & 0xff));
}

#[test]
fn switch_off_boundary_contrasts_with_default_surfaces() {
    use opentaskbar_design::tokens::Rgba;

    for is_dark in [false, true] {
        let palette = opentaskbar_design::palette(is_dark);
        let stroke = Rgba::from_rgb(
            palette.text_secondary.0,
            palette.text_secondary.1,
            palette.text_secondary.2,
        );
        for surface in [palette.surface, palette.elevated] {
            let background = Rgba::from_rgb(surface.0, surface.1, surface.2);
            assert!(stroke.contrast_ratio(background) >= 3.0);
        }
    }
}

#[test]
fn settings_theme_distinguishes_glass_solid_none_and_true_black() {
    use super::UiTheme;
    use opentaskbar_core::settings::SurfaceBackground;
    // `UiTheme` reads the live palette; serialize with the theme tests.
    let _guard = opentaskbar_design::theme::theme_test_guard();
    let glass = UiTheme::for_settings_background(true, SurfaceBackground::Glass, 0.5);
    let solid = UiTheme::for_settings_background(false, SurfaceBackground::Solid, 1.0);
    let none = UiTheme::for_settings_background(true, SurfaceBackground::None, 1.0);
    let black = UiTheme::for_settings_background(false, SurfaceBackground::TrueBlack, 1.0);
    assert_eq!(glass.canvas_bg, 0x0000_0000);
    assert_ne!(solid.canvas_bg & 0xff, 0);
    assert_eq!(none.canvas_bg & 0xff, 0xff);
    assert_eq!(none.sidebar_bg & 0xff, 0xff);
    assert_eq!(black.canvas_bg, 0x0000_00ff);
    assert_eq!(black.sidebar_bg, 0x0000_00ff);
    assert_eq!(black.text_primary, 0xf4f4_f5ff);
}

#[test]
fn settings_theme_glass_opacity_boundaries_follow_effective_background() {
    use super::UiTheme;
    use opentaskbar_core::settings::SurfaceBackground;
    let _guard = opentaskbar_design::theme::theme_test_guard();
    // Glass at full opacity: the glass host detaches, so the canvas must be the
    // opaque Solid canvas, not transparent.
    let at_full = UiTheme::for_settings_background(true, SurfaceBackground::Glass, 1.0);
    let solid = UiTheme::for_settings_background(true, SurfaceBackground::Solid, 1.0);
    assert_eq!(at_full.canvas_bg, solid.canvas_bg);
    assert_ne!(at_full.canvas_bg & 0xff, 0);
    // Glass at zero opacity resolves to the opaque flat None canvas.
    let at_zero = UiTheme::for_settings_background(true, SurfaceBackground::Glass, 0.0);
    let none = UiTheme::for_settings_background(true, SurfaceBackground::None, 1.0);
    assert_eq!(at_zero.canvas_bg & 0xff, 0xff);
    assert_eq!(at_zero.canvas_bg, none.canvas_bg);
    // Mid opacity stays on the transparent Glass canvas.
    let mid = UiTheme::for_settings_background(true, SurfaceBackground::Glass, 0.5);
    assert_eq!(mid.canvas_bg, 0x0000_0000);
    // Opacity is general: Solid/TrueBlack canvases carry the surface alpha
    // instead of forcing opaque (text tokens stay opaque).
    let solid_half = UiTheme::for_settings_background(true, SurfaceBackground::Solid, 0.5);
    assert_eq!(solid_half.canvas_bg & 0xff, 0x80);
    assert_eq!(solid_half.sidebar_bg & 0xff, 0x80);
    let black_half = UiTheme::for_settings_background(true, SurfaceBackground::TrueBlack, 0.5);
    assert_eq!(black_half.canvas_bg, 0x0000_0080);
    assert_eq!(black_half.text_primary & 0xff, 0xff);
}

#[test]
fn settings_theme_follows_applied_pack_tokens() {
    use super::UiTheme;
    use opentaskbar_core::settings::{AppTheme, SurfaceBackground};
    use opentaskbar_design::theme::{
        ThemeManager, apply_pack_tokens_to_palette, apply_token_overrides,
        has_active_theme_customization, theme_test_guard,
    };
    use opentaskbar_design::tokens::{Rgba, TokenMap, TokenValue};

    let _guard = theme_test_guard();
    ThemeManager::apply(AppTheme::Dark, None);
    apply_token_overrides(TokenMap::new());
    apply_pack_tokens_to_palette(TokenMap::new());
    let stock_solid = UiTheme::for_settings_background(true, SurfaceBackground::Solid, 1.0);
    let stock_glass = UiTheme::for_settings_background(true, SurfaceBackground::Glass, 0.5);

    let mut pack = TokenMap::new();
    pack.insert(
        "AccentBrush".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(0x12, 0x34, 0x56)),
    );
    pack.insert(
        "SettingsBackground".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(0x20, 0x30, 0x40)),
    );
    pack.insert(
        "SurfacePopup".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(0x10, 0x20, 0x30)),
    );
    pack.insert(
        "TextPrimary".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(0xee, 0xdd, 0xcc)),
    );
    pack.insert(
        "StrokeFocus".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(0x00, 0xe5, 0xff)),
    );
    apply_pack_tokens_to_palette(&pack);
    assert!(has_active_theme_customization());

    let solid = UiTheme::for_settings_background(true, SurfaceBackground::Solid, 1.0);
    let glass = UiTheme::for_settings_background(true, SurfaceBackground::Glass, 0.5);
    let black = UiTheme::for_settings_background(true, SurfaceBackground::TrueBlack, 1.0);

    assert_eq!(solid.accent, 0x1234_56ff);
    assert_ne!(solid.accent, stock_solid.accent);
    assert_eq!(solid.canvas_bg, 0x2030_40ff);
    assert_ne!(solid.canvas_bg, stock_solid.canvas_bg);
    assert_eq!(solid.text_primary, 0xeedd_ccff);
    assert_eq!(solid.focus_indicator, 0x00e5_ffff);
    assert_eq!(solid.line_strong, solid.focus_indicator);
    assert_eq!(glass.accent, 0x1234_56ff);
    assert_ne!(glass.accent, stock_glass.accent);
    assert_eq!(glass.canvas_bg, 0x0000_0000);
    assert_eq!(black.canvas_bg, 0x0000_00ff);
    assert_eq!(black.sidebar_bg, 0x0000_00ff);
    assert_eq!(black.surface, 0x1020_30ff);
    assert_eq!(black.text_primary, 0xeedd_ccff);
    assert_eq!(black.accent, 0x1234_56ff);
    assert_eq!(black.focus_indicator, 0x00e5_ffff);

    apply_pack_tokens_to_palette(TokenMap::new());
    apply_token_overrides(TokenMap::new());
}

#[test]
fn popover_opens_downward_when_there_is_room_below() {
    // Trigger near the top of the 740 px Settings window, 240 px menu.
    let (x, y, flipped) = compute_popover_placement(
        120.0, 900.0, 32.0, 216.0, 240.0, 960.0, 740.0, 4.0, 8.0, 36.0,
    );
    assert!(!flipped);
    assert_eq!(y, 120.0 + 32.0 + 4.0);
    assert_eq!(x, 900.0 - 216.0);
    assert!(y + 240.0 <= 740.0 - 8.0);
}

#[test]
fn popover_flips_upward_near_the_bottom_without_covering_the_trigger() {
    // "Tüm ekranlar" style trigger at the bottom of a 740 px window.
    let trigger_top = 680.0;
    let (x, y, flipped) = compute_popover_placement(
        trigger_top,
        900.0,
        32.0,
        216.0,
        240.0,
        960.0,
        740.0,
        4.0,
        8.0,
        36.0,
    );
    assert!(flipped);
    assert_eq!(y, trigger_top - 4.0 - 240.0);
    // Bottom edge of the menu stays above the trigger (no overlap).
    assert!(y + 240.0 <= trigger_top);
    assert!(y >= 36.0 + 8.0);
    assert_eq!(x, 900.0 - 216.0);

    // Same behaviour for the 216 px searchable menu under a 30 px trigger.
    let (_, y, flipped) = compute_popover_placement(
        650.0, 900.0, 30.0, 196.0, 216.0, 960.0, 740.0, 4.0, 8.0, 36.0,
    );
    assert!(flipped);
    assert!(y + 216.0 <= 650.0);
}

#[test]
fn popover_stays_inside_a_small_viewport() {
    let (vp_w, vp_h) = (540.0, 540.0);
    let (gap, margin, clearance) = (4.0, 8.0, 36.0);
    for trigger_top in [40.0_f32, 120.0, 250.0, 380.0, 500.0] {
        for trigger_right in [60.0_f32, 200.0, 540.0, 700.0] {
            let (x, y, _) = compute_popover_placement(
                trigger_top,
                trigger_right,
                32.0,
                240.0,
                240.0,
                vp_w,
                vp_h,
                gap,
                margin,
                clearance,
            );
            assert!(y >= clearance + margin, "under titlebar at {trigger_top}");
            assert!(
                y + 240.0 <= vp_h - margin,
                "clipped bottom at {trigger_top}"
            );
            assert!(x >= margin, "off left edge at {trigger_right}");
            assert!(
                x + 240.0 <= vp_w - margin,
                "off right edge at {trigger_right}"
            );
        }
    }
    // A menu taller than the whole viewport pins to the titlebar instead of escaping it.
    let (_, y, _) = compute_popover_placement(
        300.0, 400.0, 32.0, 240.0, 900.0, vp_w, vp_h, gap, margin, clearance,
    );
    assert_eq!(y, clearance + margin);
}

#[test]
fn bounded_popover_shrinks_inside_tiny_viewports() {
    for (vp_w, vp_h) in [
        (250.0_f32, 250.0),
        (320.0, 360.0),
        (360.0, 320.0),
        (680.0, 450.0),
        (1040.0, 740.0),
    ] {
        let p = super::compute_popover_placement_bounded(
            100.0, 240.0, 32.0, 216.0, 240.0, vp_w, vp_h, 4.0, 8.0, 36.0,
        );
        assert!(p.x >= 8.0 && p.x + p.max_w <= vp_w - 8.0 + 0.01);
        assert!(p.y >= 44.0 && p.y + p.max_h <= vp_h - 8.0 + 0.01);
    }
}

#[gpui::test]
fn text_segments_follow_arrow_keys(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    struct Choices {
        focus: gpui::FocusHandle,
        selected: usize,
    }
    impl gpui::Render for Choices {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let select = cx.listener(|this, index: &usize, _, cx| {
                this.selected = *index;
                cx.notify();
            });
            super::segmented_item(
                &super::UiTheme::new(false),
                false,
                "Scope",
                self.focus.clone(),
                self.selected,
                [("first", "One"), ("second", "Two")],
                move |index, win, app| select(&index, win, app),
            )
        }
    }
    let (host, cx) = cx.add_window_view(|window, cx| {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Choices { focus, selected: 0 }
    });
    cx.run_until_parked();
    for (key, expected) in [("right", 1), ("left", 0)] {
        cx.simulate_keystrokes(key);
        assert_eq!(cx.update(|_, app| host.read(app).selected), expected);
    }
}

#[gpui::test]
fn sidebar_hover_does_not_notify_parent(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{div, px};
    struct Host;
    impl gpui::Render for Host {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div().w(px(200.0)).child(super::sidebar_nav_item(
                "nav",
                &super::UiTheme::new(false),
                "+",
                "Widgets",
                super::SidebarNavState {
                    count_badge: None,
                    active: false,
                    icon_only: false,
                },
                42.0,
                |_, _, _| panic!("hover activated navigation"),
            ))
        }
    }
    let (host, cx) = cx.add_window_view(|_, _| Host);
    cx.run_until_parked();
    let notifications = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = notifications.clone();
    let _observer = cx.update(|_, app| app.observe(&host, move |_, _| count.set(count.get() + 1)));
    for x in [250.0, 12.0, 100.0, 250.0] {
        cx.simulate_mouse_move(gpui::point(px(x), px(12.0)), None, gpui::Modifiers::none());
        cx.run_until_parked();
    }
    assert_eq!(notifications.get(), 0);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn provider_rows_share_the_left_edge_and_full_hit_area(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{div, px};
    struct Host(std::rc::Rc<std::cell::Cell<usize>>);
    impl gpui::Render for Host {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div().flex().flex_col().w(px(300.0)).children(
                [
                    ("short", "GitHub", false),
                    ("long", "Instagram Followers", true),
                ]
                .map(|(id, label, active)| {
                    let clicks = self.0.clone();
                    crate::pages::ai_auth::provider_button(
                        &super::UiTheme::new(false),
                        id,
                        label.to_owned(),
                        active,
                        None,
                        div().size(px(20.0)).debug_selector(|| id.to_owned()),
                        move |_, _, _| clicks.set(clicks.get() + 1),
                    )
                }),
            )
        }
    }
    let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
    let (_, cx) = cx.add_window_view(|_, _| Host(clicks.clone()));
    cx.run_until_parked();
    for id in ["short", "long"] {
        let icon = cx.debug_bounds(id).expect("provider icon");
        assert_eq!(icon.origin.x, px(10.0));
        cx.simulate_click(
            gpui::point(px(295.0), icon.origin.y + px(10.0)),
            gpui::Modifiers::none(),
        );
        cx.run_until_parked();
    }
    assert_eq!(clicks.get(), 2);
}

#[gpui::test]
fn sidebar_and_card_actions_activate_once_per_key(cx: &mut gpui::TestAppContext) {
    use gpui::prelude::*;
    use gpui::{div, px};
    fn press(cx: &mut gpui::VisualTestContext, key: &'static str) {
        let keystroke = gpui::Keystroke {
            key: key.into(),
            ..Default::default()
        };
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(gpui::KeyUpEvent { keystroke });
        cx.run_until_parked();
    }
    struct Actions([std::rc::Rc<std::cell::Cell<usize>>; 3]);
    impl gpui::Render for Actions {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let t = super::UiTheme::new(false);
            let [nav, card, compact] = self.0.clone();
            let slot = |top: f32, item: gpui::AnyElement| {
                div()
                    .absolute()
                    .top(px(top))
                    .left(px(0.0))
                    .h(px(60.0))
                    .w(px(200.0))
                    .flex()
                    .items_start()
                    .child(item)
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(slot(
                    0.0,
                    super::sidebar_nav_item(
                        "nav",
                        &t,
                        "+",
                        "Widgets",
                        super::SidebarNavState {
                            count_badge: Some("3".into()),
                            active: true,
                            icon_only: false,
                        },
                        42.0,
                        move |_, _, _| nav.set(nav.get() + 1),
                    )
                    .into_any_element(),
                ))
                .child(slot(
                    60.0,
                    super::card_button("card", &t, Some("+"), "Icons", true, move |_, _, _| {
                        card.set(card.get() + 1);
                    })
                    .into_any_element(),
                ))
                .child(slot(
                    120.0,
                    super::compact_card_button(
                        "compact",
                        &t,
                        "Edit",
                        super::ButtonVariant::Secondary,
                        move |_, _, _| compact.set(compact.get() + 1),
                    )
                    .into_any_element(),
                ))
        }
    }
    let (host, cx) = cx.add_window_view(|_, _| Actions(Default::default()));
    cx.run_until_parked();
    for index in 0..3 {
        cx.update(gpui::Window::focus_next);
        cx.run_until_parked();
        for (key, expected) in [("enter", 1), ("space", 2)] {
            press(cx, key);
            assert_eq!(
                cx.update(|_, app| host.read(app).0[index].get()),
                expected,
                "{key} {index}"
            );
        }
    }
    // Draw the hover frame before clicking so hit testing uses the new pointer position.
    for (index, y) in [10.0, 70.0, 130.0].into_iter().enumerate() {
        let position = gpui::point(px(10.0), px(y));
        cx.simulate_mouse_move(position, None, gpui::Modifiers::none());
        cx.run_until_parked();
        cx.update(|window, app| {
            window.refresh();
            window.draw(app).clear(app);
        });
        cx.simulate_click(position, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| host.read(app).0[index].get()),
            3,
            "click {index} at {position:?}"
        );
        press(cx, "enter");
        assert_eq!(
            cx.update(|_, app| host.read(app).0[index].get()),
            4,
            "focus after click {index}"
        );
    }
}

#[test]
fn component_layer_font_literals_do_not_grow() {
    // Source-level guard (the component layer is the one place typography must
    // stay role-driven): bare `scaled_size(literal)` calls in the card/row
    // components and the Settings render skeleton may only shrink. Page bodies
    // still carry many literals; they are deliberately out of this baseline.
    let cards = include_str!("cards.rs");
    let render = include_str!("../render.rs");
    for (name, source, baseline) in [
        ("components/cards.rs", cards, 3usize),
        ("../render.rs", render, 6usize),
    ] {
        let count = source.matches("fonts::scaled_size(").count();
        assert!(
            count <= baseline,
            "{name} has {count} bare scaled_size literals (baseline {baseline}); \
             use a TypeRole instead of adding a literal"
        );
    }
    // Section headers are typed by PlainUI's `SettingGroup` title now.
    assert!(cards.contains("SettingGroup::new()"));
    assert!(cards.contains("TypeRole::RowTitle"));
    assert!(cards.contains("TypeRole::Metadata"));
}

#[test]
fn button_size_metrics_preserve_exact_tiers_and_monotonic_scale() {
    let _font_lock = opentaskbar_design::fonts::lock_font_size();
    opentaskbar_design::fonts::set_font_size(13.0);
    let default = super::ButtonSize::Default.metrics();
    let card = super::ButtonSize::Card.metrics();
    let compact = super::ButtonSize::Compact.metrics();
    let dialog = super::ButtonSize::Dialog.metrics();

    assert_eq!(default.px, 12.0);
    assert_eq!(default.py, 7.0);
    assert_eq!(default.radius, super::CONTROL_RADIUS);
    assert_eq!(default.font_size, super::CONTROL_FONT_SIZE);
    assert_eq!(default.min_height(), None);

    assert_eq!(card.px, 9.0);
    assert_eq!(card.py, 4.0);
    assert_eq!(card.radius, 7.0);
    assert_eq!(card.font_size, 11.5);
    assert_eq!(
        card.min_height(),
        Some(opentaskbar_design::fonts::control_min_height(
            28.0, 11.5, 4.0
        ))
    );

    assert_eq!(compact.px, 7.0);
    assert_eq!(compact.py, 4.0);
    assert_eq!(compact.radius, 6.0);
    assert_eq!(compact.font_size, 10.5);
    assert_eq!(
        compact.min_height(),
        Some(opentaskbar_design::fonts::control_min_height(
            24.0, 10.5, 3.0
        ))
    );

    assert_eq!(dialog.px, 12.0);
    assert_eq!(dialog.py, 14.0);
    assert_eq!(dialog.radius, 10.0);
    assert_eq!(dialog.font_size, 12.0);
    assert_eq!(dialog.min_height(), Some(48.0));

    assert!(default.radius > card.radius && card.radius > compact.radius);
    assert!(default.font_size > card.font_size && card.font_size > compact.font_size);
    assert!(default.px > card.px && card.px > compact.px);
}

#[test]
fn component_radius_and_opacity_tokens_maintain_hierarchy() {
    assert_eq!(super::DISABLED_OPACITY, 0.45);
    assert_eq!(super::BUTTON_ACTIVE_OPACITY, 0.84);
    assert_eq!(super::CONTROL_INNER_RADIUS, super::CONTROL_RADIUS - 3.0);
    // Settings section cards take their radius from the PlainUI theme scale
    // (`Radius::Lg`), so the largest card surface still authored here is the widget card.
    const {
        assert!(super::widget_card::RADIUS > super::POPOVER_RADIUS);
        assert!(super::POPOVER_RADIUS > super::CONTROL_RADIUS);
        assert!(super::CONTROL_RADIUS > super::CONTROL_INNER_RADIUS);
        assert!(super::CONTROL_INNER_RADIUS > 0.0);
    }
}

#[test]
fn widget_card_tokens_match_the_gallery_layout() {
    use super::{spacing, widget_card};

    assert_eq!(widget_card::RADIUS, 12.0);
    assert_eq!(widget_card::COLUMN_GAP, 14.0);
    assert_eq!(widget_card::STATUS_SIZE, 11.0);
    const {
        assert!(spacing::XS < spacing::SM);
        assert!(spacing::SM < spacing::MD);
        assert!(spacing::MD < spacing::LG);
        assert!(spacing::LG < spacing::XL);
        assert!(spacing::XL < spacing::XXL);
    }
}

#[test]
fn modal_scrim_tints_with_the_active_canvas_and_keeps_alpha() {
    use super::{UiTheme, modal_scrim};
    let theme = UiTheme::new(true);
    let scrim = modal_scrim(&theme, 0x99);
    assert_eq!(scrim, (theme.canvas_bg & 0xffff_ff00) | 0x99);
    assert_eq!(scrim & 0xff, 0x99);
}

#[test]
fn focus_indicator_token_is_declared_independently_of_line_strong() {
    let theme = super::UiTheme::new(true);
    // At the reference palette the two neutral lines coincide, so this commit is
    // visually inert. Having two fields prevents later border changes from
    // redefining the accessibility affordance by accident.
    assert_eq!(theme.focus_indicator, theme.line_strong);
    assert!(theme.focus_visible);
    assert!(!theme.with_focus_visible(false).focus_visible);
}

#[test]
fn focus_indicator_remains_legible_across_light_dark_oled_and_glass_themes() {
    use super::UiTheme;
    use opentaskbar_core::settings::SurfaceBackground;
    use opentaskbar_design::tokens::Rgba;

    let unpack = |c: u32| Rgba::new((c >> 24) as u8, (c >> 16) as u8, (c >> 8) as u8, c as u8);
    let _guard = opentaskbar_design::theme::theme_test_guard();

    for (is_dark, bg) in [
        (false, SurfaceBackground::Solid),
        (true, SurfaceBackground::Solid),
        (true, SurfaceBackground::TrueBlack),
        (false, SurfaceBackground::None),
        (true, SurfaceBackground::None),
    ] {
        let theme = UiTheme::for_settings_background(is_dark, bg, 1.0);
        let ring = unpack(theme.focus_indicator);
        assert!(ring.a >= 0x70, "focus ring alpha too faint for {bg:?}");
        for surface_u32 in [theme.surface, theme.surface_muted] {
            let surface = unpack(surface_u32);
            let composited = ring.composite_over(surface);
            assert!(
                composited.contrast_ratio(surface) >= 3.0,
                "focus ring contrast below 3.0 for is_dark={is_dark} bg={bg:?}"
            );
        }
    }

    for is_dark in [false, true] {
        let glass = UiTheme::for_settings_background(is_dark, SurfaceBackground::Glass, 0.5);
        let ring = unpack(glass.focus_indicator);
        assert!(ring.a >= 0x70);
        assert_ne!(glass.focus_indicator, glass.border);
    }
}

#[test]
fn focus_modality_registry_isolates_windows_and_skips_redundant_repaints() {
    use super::{FocusModalityRegistry, InputModality};

    let mut reg = FocusModalityRegistry::default();
    let win1 = 101_u64;
    let win2 = 202_u64;

    // Unseen windows default to pointer modality without showing rings.
    assert_eq!(reg.modality(win1), InputModality::Pointer);
    assert_eq!(reg.modality(win2), InputModality::Pointer);
    assert!(!reg.set_modality(win1, InputModality::Pointer));

    // Switching win1 to keyboard notifies once and leaves win2 isolated.
    assert!(reg.set_modality(win1, InputModality::Keyboard));
    assert!(!reg.set_modality(win1, InputModality::Keyboard));
    assert_eq!(reg.modality(win1), InputModality::Keyboard);
    assert_eq!(reg.modality(win2), InputModality::Pointer);

    // Pointer activity in win2 does not clear win1's keyboard state.
    assert!(reg.set_modality(win2, InputModality::Keyboard));
    assert!(reg.set_modality(win2, InputModality::Pointer));
    assert_eq!(reg.modality(win1), InputModality::Keyboard);
    assert_eq!(reg.modality(win2), InputModality::Pointer);

    // Closing win1 drops only win1's entry.
    reg.remove_window(win1);
    assert_eq!(reg.modality(win1), InputModality::Pointer);
    assert_eq!(reg.window_count(), 1);
}

#[test]
fn focus_policy_distinguishes_focus_visible_controls_from_text_inputs() {
    use super::{FocusPolicy, InputModality, is_keyboard_focus_trigger, should_show_focus_ring};

    assert!(!should_show_focus_ring(
        FocusPolicy::FocusVisible,
        InputModality::Pointer
    ));
    assert!(should_show_focus_ring(
        FocusPolicy::FocusVisible,
        InputModality::Keyboard
    ));
    // Text inputs preserve their caret and focus border on pointer clicks as well.
    assert!(should_show_focus_ring(
        FocusPolicy::Always,
        InputModality::Pointer
    ));
    assert!(should_show_focus_ring(
        FocusPolicy::Always,
        InputModality::Keyboard
    ));

    for key in [
        "tab", "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "enter", "space",
    ] {
        assert!(is_keyboard_focus_trigger(key, false, false, false));
        assert!(!is_keyboard_focus_trigger(key, true, false, false));
        assert!(!is_keyboard_focus_trigger(key, false, true, false));
        assert!(!is_keyboard_focus_trigger(key, false, false, true));
    }
    assert!(!is_keyboard_focus_trigger("escape", false, false, false));
    assert!(!is_keyboard_focus_trigger("shift", false, false, false));
    assert!(!is_keyboard_focus_trigger("a", false, false, false));
}

#[test]
fn forced_colors_project_onto_every_semantic_role() {
    use super::UiTheme;

    let mut theme = UiTheme::new(true);
    theme.apply_forced_colors(0xffff_ffff, 0x0000_00ff);
    assert_eq!(theme.canvas_bg, 0x0000_00ff);
    assert_eq!(theme.surface, 0x0000_00ff);
    assert_eq!(theme.border, 0xffff_ffff);
    assert_eq!(theme.text_primary, 0xffff_ffff);
    assert_eq!(theme.text_secondary, 0xffff_ffff);
    assert_eq!(theme.accent, 0xffff_ffff);
    assert_eq!(theme.accent_fg, 0x0000_00ff);
    assert_eq!(theme.destructive_fg, 0x0000_00ff);
    assert_eq!(theme.scrollbar_thumb, 0xffff_ffff);
    // Every button variant must stay legible at rest and on hover in High Contrast.
    for variant in [
        super::ButtonVariant::Primary,
        super::ButtonVariant::Secondary,
        super::ButtonVariant::Danger,
        super::ButtonVariant::DangerSubtle,
        super::ButtonVariant::Warning,
    ] {
        let colors = super::button_colors(&theme, variant);
        assert_ne!(colors.bg, colors.fg, "{variant:?} rest contrast collapsed");
        assert_ne!(
            colors.hover_bg, colors.fg,
            "{variant:?} hover contrast collapsed"
        );
    }
}

#[test]
fn forced_colors_keep_button_labels_readable_in_every_state() {
    use opentaskbar_design::tokens::Rgba;

    let unpack = |color: u32| {
        let [r, g, b, a] = color.to_be_bytes();
        Rgba::new(r, g, b, a)
    };
    for (foreground, background) in [
        (0xffff_ffff, 0x0000_00ff),
        (0x0000_00ff, 0xffff_ffff),
        (0xffff_00ff, 0x0000_80ff),
    ] {
        let mut theme = super::UiTheme::new(true);
        theme.apply_forced_colors(foreground, background);
        for variant in [
            super::ButtonVariant::Primary,
            super::ButtonVariant::Secondary,
            super::ButtonVariant::Danger,
            super::ButtonVariant::DangerSubtle,
            super::ButtonVariant::Warning,
        ] {
            let colors = super::button_colors(&theme, variant);
            for fill in [colors.bg, colors.hover_bg, colors.pressed_bg] {
                let fill = unpack(fill).composite_over(unpack(background));
                assert!(unpack(colors.fg).contrast_ratio(fill) >= 4.5);
            }
        }
        assert_eq!(theme.warning_solid_fg, background);
        assert_eq!(theme.warning, foreground);
    }
}

#[test]
fn style_card_check_stays_visible_in_every_theme() {
    use super::UiTheme;
    use crate::widget_cards::{style_card_hover, style_check_colors};

    let mut themes = vec![UiTheme::new(true), UiTheme::new(false)];
    for (dark, ink, back) in [
        (true, 0xffff_ffff, 0x0000_00ff),
        (false, 0x0000_00ff, 0xffff_ffff),
    ] {
        let mut theme = UiTheme::new(dark);
        theme.apply_forced_colors(ink, back);
        let (ring, check) = style_check_colors(true, &theme);
        assert_eq!((ring, check), (ink, Some((ink, back))));
        assert_eq!(
            theme.accent_soft, back,
            "selected card keeps the background"
        );
        assert_eq!(style_card_hover(&theme), back, "hovered text stays visible");
        themes.push(theme);
    }
    for theme in &themes[..2] {
        assert_eq!(style_card_hover(theme), theme.surface_hover);
    }
    for theme in &themes {
        let (_, check) = style_check_colors(true, theme);
        assert_eq!(check, Some((theme.accent, theme.accent_fg)));
        assert_eq!(style_check_colors(false, theme), (theme.border, None));
    }
}

/// Text on every level of the glass Settings window, over the backdrop that is hardest
/// to read on, with and without the live blur.
#[test]
fn settings_glass_text_stays_readable_on_every_level() {
    use super::UiTheme;
    use opentaskbar_core::settings::SurfaceBackground;
    use opentaskbar_design::spatial_glass::{FrostedSurface, SpatialGlassConfig};
    use opentaskbar_design::tokens::Rgba;

    let unpack = |color: u32| {
        let [r, g, b, a] = color.to_be_bytes();
        Rgba::new(r, g, b, a)
    };
    let _guard = opentaskbar_design::theme::theme_test_guard();
    let mut weak = Vec::new();
    for dark in [true, false] {
        let theme = UiTheme::for_settings_background(dark, SurfaceBackground::Glass, 0.9)
            .with_frosted_levels(dark);
        for (live, remote) in [(true, false), (true, true), (false, false)] {
            let config = SpatialGlassConfig::default_glass(dark, 0.9).with_frosted_body(
                FrostedSurface::Window,
                0.9,
                live,
            );
            let (r, g, b) = config.frosted.unwrap().hardest_body(dark);
            let bare = if dark { 255 } else { 0 };
            let alpha = (config.frosted_opacity(remote) * 255.0).round() as u8;
            let body = Rgba::new(r, g, b, alpha).composite_over(Rgba::from_rgb(bare, bare, bare));
            let over = |level: u32, base: Rgba| unpack(level).composite_over(base);
            let sidebar = over(theme.sidebar_bg, body);
            let card = over(theme.surface, body);
            let control = over(theme.surface_muted, card);
            let hovered = over(theme.surface_hover, card);
            for (name, base) in [
                ("page", body),
                ("sidebar", sidebar),
                ("selected nav", over(theme.surface_muted, sidebar)),
                ("card", card),
                ("control", control),
                ("hover", hovered),
                ("popover", over(theme.popover_bg, card)),
            ] {
                for ink in [theme.text_primary, theme.text_secondary] {
                    let ratio = over(ink, base).contrast_ratio(base);
                    if ratio < 4.5 {
                        weak.push(format!(
                            "{name} dark={dark} live={live} remote={remote}: {ratio:.2}"
                        ));
                    }
                }
            }
            for (name, a, b) in [
                ("sidebar/page", sidebar, body),
                ("card/page", card, body),
                ("control/card", control, card),
            ] {
                let step = a.r.abs_diff(b.r).max(a.g.abs_diff(b.g));
                if step < 5 {
                    weak.push(format!(
                        "{name} dark={dark} live={live} remote={remote}: step {step}"
                    ));
                }
            }
        }
    }
    assert!(weak.is_empty(), "{weak:#?}");
}
