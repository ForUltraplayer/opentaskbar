#![allow(clippy::manual_midpoint)]
use super::*;

#[test]
fn widget_card_radius_respects_surface_and_custom_geometry() {
    use opentaskbar_core::settings::SurfaceBackground;

    let mut style = ChipCardStyle {
        chrome: ChipChrome::Card,
        orientation: ChipCardOrientation::Horizontal,
        themed: Some(ThemedChipCard {
            fill: None,
            hover: None,
            pressed: None,
            stroke: None,
            radius: Some(0.0),
        }),
        surface: design::theme::SurfaceStyle::default(),
    };
    assert_eq!(style.radius(40.0), 0.0);
    if let Some(theme) = &mut style.themed {
        theme.radius = Some(40.0);
    }
    assert_eq!(style.radius(40.0), 20.0);
    style.surface.background = SurfaceBackground::Solid;
    assert_eq!(style.radius(40.0), island_geo::CHIP_RADIUS_DIPS);

    // The default vertical style reads the live palette shared by theme tests.
    let _guard = design::theme::theme_test_guard();
    let vertical = ChipCardStyle::resolve_vertical(ChipChrome::Card);
    assert_eq!(vertical.radius(60.0), 9.0);
}

#[test]
fn battery_fill_preserves_zero_and_low_percentages() {
    let mut previous = 0.0;
    for percent in 0..=100 {
        let fraction = battery_fill_fraction(percent);
        assert!((fraction - percent as f32 / 100.0).abs() < f32::EPSILON);
        assert!(fraction >= previous);
        previous = fraction;
    }
    assert_eq!(battery_fill_fraction(0), 0.0);
    assert_eq!(battery_fill_fraction(101), 1.0);
}

#[test]
fn island_divider_edges_snap_to_one_physical_pixel() {
    for dpi in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0] {
        for center in [-5.25, 0.0, 11.0, 37.3, 120.75] {
            let (left, right) = hairline_bounds_dips(center, dpi);
            let left_px = left * dpi;
            let right_px = right * dpi;
            assert!((left_px - left_px.round()).abs() < 0.0001);
            assert!((right_px - right_px.round()).abs() < 0.0001);
            assert!((right_px - left_px - 1.0).abs() < 0.0001);
            assert!(((left_px + right_px) / 2.0 - center * dpi).abs() <= 0.5001);
        }
    }
}

#[test]
fn details_lines_scale_ai_dual_percentages_and_localize_quicksettings() {
    let ai = WidgetChipSpec::AiDual {
        provider_id: "aiusage_claude",
        brand_color: None,
        rows: vec![("5h".to_owned(), Some(0.42), (0, 0, 0), "2h 15m".to_owned())],
        session_row: 0,
        percent: crate::widgets::telemetry::AiPercentMode::Off,
    };
    let ai_lines = ai.details_lines();
    assert_eq!(ai_lines.len(), 1);
    assert!(
        ai_lines[0].1.contains("58"),
        "AiDual details_lines should show 58% remaining when 42% is consumed, got {:?}",
        ai_lines[0].1
    );
    let missing = WidgetChipSpec::AiDual {
        provider_id: "aiusage_claude",
        brand_color: None,
        rows: vec![("5h".to_owned(), None, (0, 0, 0), "—".to_owned())],
        session_row: 0,
        percent: crate::widgets::telemetry::AiPercentMode::Off,
    };
    assert!(
        missing.details_lines()[0]
            .1
            .contains(&opentaskbar_core::i18n::t("SystemDataUnavailable"))
    );

    let qs = WidgetChipSpec::QuickSettings {
        pills: [
            ("\u{E701}".to_owned(), true),
            ("\u{E702}".to_owned(), false),
            ("\u{E708}".to_owned(), true),
        ],
    };
    let qs_lines = qs.details_lines();
    assert_eq!(qs_lines.len(), 3);
    for (label, _) in &qs_lines {
        assert!(
            !label.contains('\u{E701}')
                && !label.contains('\u{E702}')
                && !label.contains('\u{E708}'),
            "QuickSettings details_lines must not emit raw PUA glyphs: {label:?}"
        );
    }
}

#[test]
fn write_cache_key_incorporates_visual_side_channel_hints() {
    let media = WidgetChipSpec::Media {
        title: "Track".to_owned(),
        artist: "Artist".to_owned(),
        position_text: "0:10".to_owned(),
        duration_text: "3:45".to_owned(),
        progress: 0.05,
    };
    crate::widgets::set_chip_media_hint(crate::widgets::MediaChipHint {
        playing: false,
        progress: 0.1,
        cover_path: None,
        cover_pixels: None,
        has_media: true,
        ..Default::default()
    });
    let mut k1 = String::new();
    media.write_cache_key(&mut k1);

    crate::widgets::set_chip_media_hint(crate::widgets::MediaChipHint {
        playing: true,
        progress: 0.6,
        cover_path: None,
        cover_pixels: None,
        has_media: true,
        ..Default::default()
    });
    let mut k2 = String::new();
    media.write_cache_key(&mut k2);

    assert_ne!(k1, k2);
}

#[test]
fn ai_chip_geometry_never_produces_negative_or_overlapping_rects() {
    for width in [80.0_f32, 90.0, 120.0, 168.0, 216.0] {
        let (lbl_r, bl, bw, reset) = ai_dual_row_geometry(width);
        assert!(lbl_r > 38.0 && bl >= lbl_r, "width={width}");
        assert!(bw >= 0.0 && bl + bw <= width - 7.0 + 0.01, "width={width}");
        if let Some((rl, rr)) = reset {
            assert!(rl < rr && rl >= bl + bw && rr <= width - 7.0 + 0.01);
        }
        let col_w = ai_opencode_column_width(width);
        assert!(col_w >= 1.0);
        let last_col_right = 39.0 + 2.0 * (col_w + 7.0) + col_w;
        if width >= 64.0 {
            assert!(last_col_right <= width - 8.0 + 0.01, "width={width}");
        }
    }
}

#[test]
fn chip_selection_colors_follow_active_palette() {
    let mut pal = design::DARK;
    pal.selected_fill = (0x12, 0x34, 0x56);
    pal.selected_stroke = (0x78, 0x9a, 0xbc);
    let (fill, stroke) = chip_selection_colors(&pal, true);
    assert!((fill.r - 0x12 as f32 / 255.0).abs() < 0.01);
    assert!((stroke.b - 0xbc as f32 / 255.0).abs() < 0.01);
}

#[test]
fn notification_badge_layout_handles_unread_dot_and_numbered_pills() {
    assert_eq!(notification_badge_layout(u32::MAX), (10.0, 10.0, None));
    assert_eq!(
        notification_badge_layout(1),
        (18.0, 18.0, Some(std::borrow::Cow::Borrowed("1")))
    );
    assert_eq!(
        notification_badge_layout(9),
        (18.0, 18.0, Some(std::borrow::Cow::Borrowed("9")))
    );
    assert_eq!(
        notification_badge_layout(42),
        (22.0, 18.0, Some(std::borrow::Cow::Borrowed("42")))
    );
    assert_eq!(
        notification_badge_layout(100),
        (26.0, 18.0, Some(std::borrow::Cow::Borrowed("99+")))
    );
    assert_eq!(
        notification_badge_layout(u32::MAX - 1),
        (26.0, 18.0, Some(std::borrow::Cow::Borrowed("99+")))
    );
}

#[test]
fn ai_copilot_and_cursor_geometries_reserve_non_overlapping_right_reset_spans() {
    let (content_r, bar_w, copilot_reset) = ai_copilot_geometry(152.0);
    let (rl, rr) = copilot_reset.expect("Copilot 152 DIP chip must reserve right-side reset span");
    assert!(bar_w >= 24.0);
    assert!(rl >= content_r + 5.0);
    assert!(rr <= 144.0 + 1e-3);
    assert!(rr - rl >= 32.0);

    let (lbl_r, bar_l, dual_bar_w, cursor_reset) = ai_dual_row_geometry(152.0);
    let (crl, crr) = cursor_reset.expect("Cursor 152 DIP chip must reserve right-side reset span");
    assert!(bar_l > lbl_r);
    assert!(dual_bar_w >= 20.0);
    assert!(crl >= bar_l + dual_bar_w + 4.0);
    assert!(crr <= 145.0 + 1e-3);
    assert!(crr - crl >= 32.0);
}

#[test]
fn ai_dual_geometry_reserves_the_measured_label_width() {
    let (lbl_r, bar_l, _, _) = ai_dual_row_geometry(196.0);
    // A localized "5 godz." label needs more than the 21 DIP default.
    let (lbl_r_wide, bar_l_wide, _, _) = ai_dual_row_geometry_with_label(196.0, 32.0);
    assert!(lbl_r_wide > lbl_r);
    assert!(bar_l_wide > bar_l);
    assert!(bar_l_wide > lbl_r_wide);
}
