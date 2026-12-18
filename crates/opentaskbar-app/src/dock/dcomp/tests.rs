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
fn group_overflow_badge_layout_shows_extra_members_and_caps_large_counts() {
    assert_eq!(
        group_overflow_badge_layout(1),
        (30.0, 20.0, "+1".to_owned())
    );
    assert_eq!(
        group_overflow_badge_layout(9),
        (30.0, 20.0, "+9".to_owned())
    );
    assert_eq!(
        group_overflow_badge_layout(10),
        (35.0, 20.0, "+10".to_owned())
    );
    assert_eq!(
        group_overflow_badge_layout(100),
        (35.0, 20.0, "+99+".to_owned())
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

#[test]
fn count_chips_match_exact_measured_directwrite_width_and_equal_padding() {
    use opentaskbar_ui::chip_spec::{
        AUDIO_CHIP_ICON, AUDIO_CHIP_ICON_GAP, AUDIO_CHIP_PAD, DEV_PILL_DUAL_ICON,
        DEV_PILL_DUAL_ICON_GAP, DEV_PILL_DUAL_PAD, DEV_PILL_DUAL_SEP, DEV_PILL_ICON,
        DEV_PILL_ICON_GAP, DEV_PILL_PAD, DEV_PILL_SEC_GAP, PR_ISSUES_DIV_GAP, PR_ISSUES_DIV_WIDTH,
        PR_ISSUES_ICON, PR_ISSUES_ICON_GAP, PR_ISSUES_PAD, STAR_CHIP_ICON, STAR_CHIP_ICON_GAP,
        STAR_CHIP_PAD, STREAM_COUNT_ICON, STREAM_COUNT_ICON_GAP, STREAM_COUNT_PAD,
        dev_pill_dual_layout, pr_issues_chip_layout,
    };

    let engine = DcompEngine::for_previews().expect("DcompEngine::for_previews");
    let measure_ui = |text: &str, pt: f32, bold: bool| {
        engine
            .measure_cached_chip_text(text, design::fonts::scaled_size(pt), bold, 38.0)
            .expect("DirectWrite text width")
    };

    // 1. Star count chip (single count pill) for "0", "2", "10", "100", "728", "9999", "1.2k".
    let sample_counts = ["0", "2", "10", "100", "728", "9999", "1.2k"];
    let mut star_widths = Vec::new();
    for val in sample_counts {
        let spec = WidgetChipSpec::IslandDevPill {
            icon: crate::widgets::IslandDevIcon::Star,
            primary: val.to_owned(),
            secondary: None,
            secondary_icon: None,
            secondary_positive: false,
            primary_mono: false,
            progress: None,
            heatmap_strip: None,
        };
        let text_w = measure_ui(val, 12.0, true);
        let width = engine
            .dock_count_chip_width(&spec)
            .expect("star count chip must measure width");
        let expected = DEV_PILL_PAD + DEV_PILL_ICON + DEV_PILL_ICON_GAP + text_w + DEV_PILL_PAD;
        assert!(
            (width - expected).abs() < 1e-3,
            "star chip '{val}': width={width} != expected={expected} (text_w={text_w})"
        );
        let trailing = width - (DEV_PILL_PAD + DEV_PILL_ICON + DEV_PILL_ICON_GAP + text_w);
        assert!((trailing - DEV_PILL_PAD).abs() < 1e-3);
        println!("star_pill[{val}]: text_w={text_w:.1} chip_w={width:.1}");
        star_widths.push(width);
    }
    // Tabular digits: "0" == "2" < "10" < "100" == "728" < "9999".
    assert_eq!(star_widths[0], star_widths[1]);
    assert!(star_widths[1] < star_widths[2]);
    assert!(star_widths[2] < star_widths[3]);
    assert_eq!(star_widths[3], star_widths[4]);
    assert!(star_widths[4] < star_widths[5]);

    // 2. Dual-count PR & Issues chip.
    let pr_issue_pairs = [
        ("0", "2"),
        ("0", "10"),
        ("10", "100"),
        ("100", "728"),
        ("728", "9999"),
    ];
    let mut pr_widths = Vec::new();
    for (prs, issues) in pr_issue_pairs {
        let spec = WidgetChipSpec::GitHubPrIssues {
            prs: prs.to_owned(),
            issues: issues.to_owned(),
            available: true,
            issues_muted: false,
        };
        let pr_w = measure_ui(prs, 12.0, true);
        let issue_w = measure_ui(issues, 12.0, true);
        let width = engine
            .dock_count_chip_width(&spec)
            .expect("pr/issues chip must measure width");
        let expected = PR_ISSUES_PAD
            + PR_ISSUES_ICON
            + PR_ISSUES_ICON_GAP
            + pr_w
            + PR_ISSUES_DIV_GAP
            + PR_ISSUES_DIV_WIDTH
            + PR_ISSUES_DIV_GAP
            + PR_ISSUES_ICON
            + PR_ISSUES_ICON_GAP
            + issue_w
            + PR_ISSUES_PAD;
        assert!(
            (width - expected).abs() < 1e-3,
            "pr_issues '{prs}/{issues}': width={width} != expected={expected}"
        );
        let layout = pr_issues_chip_layout(width, pr_w, issue_w);
        assert_eq!(layout.logo_x, None);
        assert!((layout.pr_icon_x.0 - PR_ISSUES_PAD).abs() < 1e-3);
        assert!(((width - layout.issue_text_x.1) - PR_ISSUES_PAD).abs() < 1e-3);
        assert!(
            ((layout.div_x - layout.pr_text_x.1)
                - (layout.issue_icon_x.0 - (layout.div_x + PR_ISSUES_DIV_WIDTH)))
                .abs()
                < 1e-3
        );
        println!(
            "pr_issues[{prs}|{issues}]: pr_w={pr_w:.1} issue_w={issue_w:.1} chip_w={width:.1}"
        );
        pr_widths.push(width);
    }
    for pair in pr_widths.windows(2) {
        assert!(
            pair[0] < pair[1],
            "expected strictly growing widths: {pr_widths:?}"
        );
    }

    // 3. Dual-icon island count pill.
    let mut island_dual_widths = Vec::new();
    for (prs, issues) in [("0", "2"), ("10", "100"), ("728", "9999")] {
        let spec = WidgetChipSpec::IslandDevPill {
            icon: crate::widgets::IslandDevIcon::PullRequest,
            primary: prs.to_owned(),
            secondary: Some(issues.to_owned()),
            secondary_icon: Some(crate::widgets::IslandDevIcon::Issue),
            secondary_positive: false,
            primary_mono: false,
            progress: None,
            heatmap_strip: None,
        };
        let pr_w = measure_ui(prs, 12.0, true);
        let issue_w = measure_ui(issues, 12.0, true);
        let width = engine
            .dock_count_chip_width(&spec)
            .expect("island dual pill must measure width");
        let expected = DEV_PILL_DUAL_PAD
            + DEV_PILL_DUAL_ICON
            + DEV_PILL_DUAL_ICON_GAP
            + pr_w
            + DEV_PILL_DUAL_SEP
            + DEV_PILL_DUAL_ICON
            + DEV_PILL_DUAL_ICON_GAP
            + issue_w
            + DEV_PILL_DUAL_PAD;
        assert!((width - expected).abs() < 1e-3);
        let layout = dev_pill_dual_layout(width, pr_w, issue_w);
        assert!(!layout.compact);
        assert!((layout.pri_icon_x.0 - DEV_PILL_DUAL_PAD).abs() < 1e-3);
        assert!(((width - layout.sec_text_x.1) - DEV_PILL_DUAL_PAD).abs() < 1e-3);
        island_dual_widths.push(width);
    }
    assert!(
        island_dual_widths[0] < island_dual_widths[1]
            && island_dual_widths[1] < island_dual_widths[2]
    );

    // 4. Analytics / label+count pills.
    let mut analytics_widths = Vec::new();
    for val in ["0", "10", "728", "9999"] {
        let spec = WidgetChipSpec::Analytics {
            provider_id: "dev_dub",
            brand_color: (255, 255, 255),
            label: "Short · 7d".to_owned(),
            value_text: val.to_owned(),
            trend_text: None,
            trend_positive: None,
            active: true,
        };
        let pri_w = measure_ui("Short", 12.0, true);
        let sec_w = measure_ui(val, 11.5, false);
        let width = engine
            .dock_count_chip_width(&spec)
            .expect("analytics count pill must measure width");
        let expected = DEV_PILL_PAD
            + DEV_PILL_ICON
            + DEV_PILL_ICON_GAP
            + pri_w
            + DEV_PILL_SEC_GAP
            + sec_w
            + DEV_PILL_PAD;
        assert!((width - expected).abs() < 1e-3);
        println!("analytics[{val}]: pri_w={pri_w:.1} sec_w={sec_w:.1} chip_w={width:.1}");
        analytics_widths.push(width);
    }
    for pair in analytics_widths.windows(2) {
        assert!(pair[0] < pair[1]);
    }

    // 5. Offline stream count chip.
    let mut stream_widths = Vec::new();
    for val in ["0", "2", "10", "100", "728", "9999"] {
        let spec = WidgetChipSpec::Twitch {
            live_count: 0,
            configured: true,
            label: val.to_owned(),
            live: None,
        };
        let count_w = measure_ui(val, 15.0, true);
        let width = engine
            .dock_count_chip_width(&spec)
            .expect("offline stream count chip must measure width");
        let expected = STREAM_COUNT_PAD
            + STREAM_COUNT_ICON
            + STREAM_COUNT_ICON_GAP
            + count_w
            + STREAM_COUNT_PAD;
        assert!((width - expected).abs() < 1e-3);
        println!("stream[{val}]: text_w={count_w:.1} chip_w={width:.1}");
        stream_widths.push(width);
    }
    assert_eq!(stream_widths[0], stream_widths[1]);
    assert!(stream_widths[1] < stream_widths[2]);
    assert!(stream_widths[2] < stream_widths[3]);
    assert_eq!(stream_widths[3], stream_widths[4]);
    assert!(stream_widths[4] < stream_widths[5]);

    // 6. Audio volume chip.
    let mut audio_widths = Vec::new();
    for vol in [0u32, 5, 67, 100] {
        let spec = WidgetChipSpec::Audio {
            volume: vol,
            muted: false,
        };
        let txt = crate::widgets::format_percent(vol);
        let text_w = measure_ui(&txt, 12.0, true);
        let width = engine
            .dock_count_chip_width(&spec)
            .expect("audio chip must measure width");
        let expected =
            AUDIO_CHIP_PAD + AUDIO_CHIP_ICON + AUDIO_CHIP_ICON_GAP + text_w + AUDIO_CHIP_PAD;
        assert!((width - expected).abs() < 1e-3);
        println!("audio[{txt}]: text_w={text_w:.1} chip_w={width:.1}");
        audio_widths.push(width);
    }
    assert_eq!(audio_widths[0], audio_widths[1]);
    assert!(audio_widths[1] < audio_widths[2]);
    assert!(audio_widths[2] < audio_widths[3]);

    // 7. Standalone star chip without sparkline.
    let mut standalone_star_widths = Vec::new();
    for val in ["0", "10", "728", "9999"] {
        let spec = WidgetChipSpec::GitHubStars {
            stars: val.to_owned(),
            delta: None,
            sparkline: Vec::new(),
            available: true,
        };
        let text_w = measure_ui(val, 12.0, true);
        let width = engine
            .dock_count_chip_width(&spec)
            .expect("star chip must measure width");
        let expected = STAR_CHIP_PAD + STAR_CHIP_ICON + STAR_CHIP_ICON_GAP + text_w + STAR_CHIP_PAD;
        assert!((width - expected).abs() < 1e-3);
        standalone_star_widths.push(width);
    }
    for pair in standalone_star_widths.windows(2) {
        assert!(pair[0] < pair[1]);
    }

    // 8. Pixel-level proof via Direct2D readback on transparent (Bare) chrome:
    // verify rendered icon + glyphs have balanced left and right margins with zero trailing void.
    let measure_ink_margins = |spec: &WidgetChipSpec, width_dips: f32| -> (f32, f32) {
        let scale = 2.0_f32;
        let img = engine
            .paint_widget_chip_surface(
                spec,
                width_dips,
                38.0,
                scale,
                true,
                WidgetInteraction::Idle,
                None,
                1.0,
                ChipChrome::Bare,
                &opentaskbar_ui::chip_spec::ChipPaintData::Live,
                |engine, width, height, paint| {
                    engine.preview_pixels(width, height, &mut |dc| paint(dc))
                },
            )
            .expect("paint bare chip");
        let mut min_x = img.width();
        let mut max_x = 0u32;
        for (x, _, px) in img.enumerate_pixels() {
            if px.0[3] > 8 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
            }
        }
        assert!(min_x < max_x, "chip rendered no visible pixels");
        let left_margin = min_x as f32 / scale;
        let right_margin = (img.width() - 1 - max_x) as f32 / scale;
        (left_margin, right_margin)
    };

    for val in ["0", "10", "728", "9999"] {
        let spec = WidgetChipSpec::IslandDevPill {
            icon: crate::widgets::IslandDevIcon::Star,
            primary: val.to_owned(),
            secondary: None,
            secondary_icon: None,
            secondary_positive: false,
            primary_mono: false,
            progress: None,
            heatmap_strip: None,
        };
        let w = engine.dock_count_chip_width(&spec).unwrap();
        let (left_m, right_m) = measure_ink_margins(&spec, w);
        println!("pixel_margins star[{val}] w={w:.1}: left={left_m:.1} right={right_m:.1}");
        assert!(
            (left_m - right_m).abs() <= 3.5,
            "star[{val}] unbalanced ink margins: left={left_m:.1} right={right_m:.1} at width={w:.1}"
        );
    }

    for (prs, issues) in [("0", "2"), ("10", "100"), ("728", "9999")] {
        let spec = WidgetChipSpec::GitHubPrIssues {
            prs: prs.to_owned(),
            issues: issues.to_owned(),
            available: true,
            issues_muted: false,
        };
        let w = engine.dock_count_chip_width(&spec).unwrap();
        let (left_m, right_m) = measure_ink_margins(&spec, w);
        println!(
            "pixel_margins pr_issues[{prs}|{issues}] w={w:.1}: left={left_m:.1} right={right_m:.1}"
        );
        assert!(
            (left_m - right_m).abs() <= 3.5,
            "pr_issues[{prs}|{issues}] unbalanced ink margins: left={left_m:.1} right={right_m:.1} at width={w:.1}"
        );
    }

    if std::env::var_os("OPENTASKBAR_DUMP_CHIP_CHECK").is_some() {
        let out_dir = std::path::Path::new(r"C:\AIS\OpenTaskbar\artifacts-pool-d\chip-check");
        std::fs::create_dir_all(out_dir).expect("create chip-check dir");
        let save = |name: &str, spec: &WidgetChipSpec| {
            let width = engine.dock_count_chip_width(spec).expect("chip width");
            let bgra = engine
                .paint_widget_chip_surface(
                    spec,
                    width,
                    38.0,
                    2.0,
                    true,
                    WidgetInteraction::Idle,
                    None,
                    1.0,
                    ChipChrome::FrostedPill,
                    &opentaskbar_ui::chip_spec::ChipPaintData::Live,
                    |engine, width, height, paint| {
                        engine.preview_pixels(width, height, &mut |dc| paint(dc))
                    },
                )
                .expect("paint frosted chip");
            let pad = 16u32;
            let mut canvas = image::RgbaImage::from_pixel(
                bgra.width() + pad * 2,
                bgra.height() + pad * 2,
                image::Rgba([28, 38, 28, 255]),
            );
            for (x, y, px) in bgra.enumerate_pixels() {
                let [b, g, r, a] = px.0;
                let dst = canvas.get_pixel_mut(x + pad, y + pad);
                let af = f32::from(a) / 255.0;
                let inv = 1.0 - af;
                dst.0[0] = (f32::from(r) * af + f32::from(dst.0[0]) * inv).round() as u8;
                dst.0[1] = (f32::from(g) * af + f32::from(dst.0[1]) * inv).round() as u8;
                dst.0[2] = (f32::from(b) * af + f32::from(dst.0[2]) * inv).round() as u8;
                dst.0[3] = 255;
            }
            canvas.save(out_dir.join(name)).expect("save after png");
        };

        for (file, val) in [
            ("after_stars_0.png", "0"),
            ("after_stars_728.png", "728"),
            ("after_stars_9999.png", "9999"),
        ] {
            save(
                file,
                &WidgetChipSpec::IslandDevPill {
                    icon: crate::widgets::IslandDevIcon::Star,
                    primary: val.to_owned(),
                    secondary: None,
                    secondary_icon: None,
                    secondary_positive: false,
                    primary_mono: false,
                    progress: None,
                    heatmap_strip: None,
                },
            );
        }
        for (file, prs, issues) in [
            ("after_pr_issues_0_2.png", "0", "2"),
            ("after_pr_issues_728_9999.png", "728", "9999"),
        ] {
            save(
                file,
                &WidgetChipSpec::GitHubPrIssues {
                    prs: prs.to_owned(),
                    issues: issues.to_owned(),
                    available: true,
                    issues_muted: false,
                },
            );
        }
        save(
            "after_stream_0.png",
            &WidgetChipSpec::Twitch {
                live_count: 0,
                configured: true,
                label: "0".to_owned(),
                live: None,
            },
        );
        save(
            "after_audio_5.png",
            &WidgetChipSpec::Audio {
                volume: 5,
                muted: false,
            },
        );
        save(
            "after_analytics_0.png",
            &WidgetChipSpec::Analytics {
                provider_id: "dev_dub",
                brand_color: (255, 255, 255),
                label: "Links · 7d".to_owned(),
                value_text: "0".to_owned(),
                trend_text: None,
                trend_positive: None,
                active: true,
            },
        );
    }
}
