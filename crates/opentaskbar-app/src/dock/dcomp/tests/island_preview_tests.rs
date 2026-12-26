use super::*;
use crate::dock::dynamic_island::{IslandDetailLayout, island_detail_layout, island_fill_rgb};
use crate::widgets::{IslandDetailAction, IslandDetailRow, IslandDetailSpec};
use opentaskbar_core::settings::DockSettings;

#[test]
fn island_widget_text_uses_the_capsule_system_colour() {
    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("preview engine");
    let spec = WidgetChipSpec::Audio {
        volume: 67,
        muted: false,
    };
    for is_dark in [false, true] {
        for dpi in [1.0_f32, 1.5, 2.0] {
            let text = (240_u8, 190_u8, 20_u8);
            let render = |colors| {
                engine
                    .paint_widget_chip_surface_with_colors(
                        &spec,
                        100.0,
                        38.0,
                        dpi,
                        is_dark,
                        WidgetInteraction::Idle,
                        None,
                        1.0,
                        ChipChrome::Bare,
                        &ChipPaintData::Live,
                        colors,
                        |engine, width, height, paint| {
                            engine.preview_pixels(width, height, &mut |dc| paint(dc))
                        },
                    )
                    .expect("render Island widget")
            };
            let forced = render(Some((text, (15, 25, 35))));
            let normal = render(None);
            let has_text_colour = |image: &image::RgbaImage| {
                image.enumerate_pixels().any(|(x, _, pixel)| {
                    let [b, g, r, a] = pixel.0;
                    let alpha = u16::from(a);
                    x as f32 / dpi > 35.0
                        && a > 100
                        && (i32::from(r) - i32::from(text.0) * i32::from(alpha) / 255).abs() <= 3
                        && (i32::from(g) - i32::from(text.1) * i32::from(alpha) / 255).abs() <= 3
                        && (i32::from(b) - i32::from(text.2) * i32::from(alpha) / 255).abs() <= 3
                })
            };
            assert!(has_text_colour(&forced), "system text missing at dpi={dpi}");
            assert!(!has_text_colour(&normal), "normal palette changed");
        }
    }
}

#[test]
fn island_chrome_uses_opaque_system_colours_and_inverts_hovered_controls() {
    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("preview engine");
    let header = crate::dock::dynamic_island::island_header_layout(440.0, 60.0, 3, 1, true);
    let text = (255, 230, 0);
    let background = (12, 34, 56);
    for dpi in [1.0_f32, 1.25, 2.0] {
        let mut render = IslandChromeRender {
            width_dips: 440.0,
            height_dips: 60.0,
            dpi,
            is_dark: false,
            system_colors: Some((text, background)),
            opacity: 0.1,
            background: SurfaceBackground::None,
            fill_rgb: (255, 0, 255),
            top_flush: false,
            radius_dips: 12.0,
            layout: &header,
            current_page: 1,
            expanded: false,
            maximized: false,
            hovered_btn: None,
            pressed_btn: None,
            controls_visible: true,
            border_rgb: (255, 0, 255),
            border_width_dips: 0.0,
            glass_host_active: false,
            dividers_dips: &[],
            show_pin: false,
            pinned: false,
            waveform_active: false,
            minimal: false,
            lyric_pill: None,
            bare: false,
        };
        let pixels = |render: &IslandChromeRender<'_>| {
            engine
                .with_island_chrome_paint(render, |width, height, paint| {
                    engine.preview_pixels(width, height, paint)
                })
                .expect("render capsule")
        };
        let resting = pixels(&render);
        // Preview readback is BGRA.
        assert_eq!(
            resting
                .get_pixel((100.0 * dpi) as u32, (30.0 * dpi) as u32)
                .0,
            [background.2, background.1, background.0, 255]
        );
        assert!(
            resting
                .pixels()
                .any(|pixel| pixel.0 == [text.2, text.1, text.0, 255])
        );
        render.hovered_btn = Some(IslandButton::Expand);
        let hovered = pixels(&render);
        let (l, t, r, b) = header.expand.expect("expand button");
        let mut changed = 0;
        for (x, y, pixel) in hovered.enumerate_pixels() {
            if pixel != resting.get_pixel(x, y) {
                let (x, y) = (x as f32 / dpi, y as f32 / dpi);
                assert!(x >= l - 1.0 && x <= r + 1.0 && y >= t - 1.0 && y <= b + 1.0);
                changed += 1;
            }
        }
        assert!(changed > 0, "hover must remain visible in forced colours");
        let (page, (l, t, r, b)) = header.dots.first().expect("page indicator");
        render.hovered_btn = Some(IslandButton::Dot(*page as u8));
        let dot_hovered = pixels(&render);
        let mut dot_changed = 0;
        for (x, y, pixel) in dot_hovered.enumerate_pixels() {
            if pixel != resting.get_pixel(x, y) {
                let (x, y) = (x as f32 / dpi, y as f32 / dpi);
                assert!(x >= l - 3.0 && x <= r + 3.0 && y >= t - 3.0 && y <= b + 3.0);
                dot_changed += 1;
            }
        }
        assert!(dot_changed > 0, "page indicator hover must be visible");

        render.expanded = true;
        render.hovered_btn = None;
        let expanded = pixels(&render);
        render.maximized = true;
        let maximized = pixels(&render);
        let (l, t, r, b) = header.maximize.expect("maximize button");
        let mut changed = 0;
        for (x, y, pixel) in maximized.enumerate_pixels() {
            if pixel != expanded.get_pixel(x, y) {
                let (x, y) = (x as f32 / dpi, y as f32 / dpi);
                assert!(x >= l - 1.0 && x <= r + 1.0 && y >= t - 1.0 && y <= b + 1.0);
                changed += 1;
            }
        }
        assert!(
            changed > 0,
            "maximize and restore must have distinct glyphs"
        );
    }
}

fn detail_fixture() -> IslandDetailSpec {
    IslandDetailSpec {
        widget_id: "preview".to_owned(),
        title: "System status".to_owned(),
        headline: "Connected".to_owned(),
        subtitle: "Current connection".to_owned(),
        rows: vec![
            IslandDetailRow {
                label: "Download".into(),
                value: "42 Mbps".into(),
                progress: Some(0.42),
            },
            IslandDetailRow {
                label: "Upload".into(),
                value: "18 Mbps".into(),
                progress: None,
            },
        ],
        actions: vec![IslandDetailAction {
            id: "details".to_owned(),
            label: "Details".into(),
            primary: false,
        }],
        has_full_flyout: false,
        stats: None,
        live: None,
        productivity: None,
        dev: None,
        empty: None,
    }
}

#[test]
fn island_detail_uses_system_colours_for_text_and_action_states() {
    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("preview engine");
    let mut spec = detail_fixture();
    spec.actions.push(IslandDetailAction {
        id: "open".to_owned(),
        label: "Open".into(),
        primary: true,
    });
    let layout = island_detail_layout(440.0, 34.0, 246.0, spec.rows.len(), spec.actions.len());
    let text = (255_u8, 230_u8, 0_u8);
    let background = (12_u8, 34_u8, 56_u8);
    for is_dark in [false, true] {
        for dpi in [1.0_f32, 1.25, 2.0] {
            let render = |system_colors, hovered_button, pressed_button| {
                let render = IslandDetailRender {
                    spec: &spec,
                    layout: &layout,
                    dpi,
                    is_dark,
                    system_colors,
                    hovered_button,
                    pressed_button,
                    open_full_label: "",
                    media: None,
                    prayer: None,
                    clock: None,
                    weather: None,
                    stats: None,
                    quotes: None,
                    live: None,
                    pack7: None,
                };
                engine
                    .with_island_detail_paint(&render, |width, height, paint| {
                        engine.preview_pixels(width, height, paint)
                    })
                    .expect("render Island detail")
            };
            let resting = render(Some((text, background)), None, None);
            let hovered = render(Some((text, background)), Some(0), None);
            let pressed = render(Some((text, background)), None, Some(0));
            let normal = render(None, None, None);
            let has_colour = |image: &image::RgbaImage,
                              colour: (u8, u8, u8),
                              area: (f32, f32, f32, f32)| {
                image.enumerate_pixels().any(|(x, y, pixel)| {
                    let px = x as f32 / dpi + layout.panel.0;
                    let py = y as f32 / dpi + layout.panel.1;
                    let [b, g, r, a] = pixel.0;
                    let alpha = u16::from(a);
                    px >= area.0
                        && px < area.2
                        && py >= area.1
                        && py < area.3
                        && a > 150
                        && (i32::from(r) - i32::from(colour.0) * i32::from(alpha) / 255).abs() <= 3
                        && (i32::from(g) - i32::from(colour.1) * i32::from(alpha) / 255).abs() <= 3
                        && (i32::from(b) - i32::from(colour.2) * i32::from(alpha) / 255).abs() <= 3
                })
            };
            assert!(has_colour(&resting, text, layout.title));
            assert!(!has_colour(&normal, text, layout.title));
            assert!(has_colour(&resting, text, layout.buttons[1]));
            assert!(has_colour(&hovered, background, layout.buttons[0]));
            assert!(has_colour(&pressed, background, layout.buttons[0]));
            assert_ne!(resting, hovered);
            assert_ne!(hovered, pressed);
            assert_ne!(resting, render(Some((text, background)), Some(1), None));
        }
    }
}

// Reconstruct the previous two-column candidate for the same content and panel.
fn columns_layout(mut layout: IslandDetailLayout) -> IslandDetailLayout {
    let (left, top, right, _) = layout.panel;
    let (left, top, right) = (left + 14.0, top + 12.0, right - 14.0);
    let left_w = ((right - left) * 0.38).clamp(120.0, 220.0);
    layout.title = (left, top, left + left_w, top + 16.0);
    layout.headline = (left, top + 18.0, left + left_w, top + 48.0);
    layout.subtitle = (left, top + 50.0, left + left_w, top + 68.0);
    let row_height =
        ((layout.buttons[0].1 - 10.0 - top) / layout.rows.len() as f32).clamp(18.0, 30.0);
    for (index, row) in layout.rows.iter_mut().enumerate() {
        let y = top + index as f32 * row_height;
        *row = (left + left_w + 18.0, y, right, y + row_height - 2.0);
    }
    layout
}

fn render_variants() -> Vec<(&'static str, image::RgbaImage)> {
    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("headless preview engine");
    let spec = detail_fixture();
    let stacked = island_detail_layout(440.0, 34.0, 246.0, spec.rows.len(), spec.actions.len());
    let columns = columns_layout(stacked.clone());
    let mut images = Vec::new();
    for (name, layout, is_dark) in [
        ("columns-dark", &columns, true),
        ("stacked-dark", &stacked, true),
        ("columns-light", &columns, false),
        ("stacked-light", &stacked, false),
    ] {
        let render = IslandDetailRender {
            spec: &spec,
            layout,
            dpi: 1.0,
            is_dark,
            system_colors: None,
            hovered_button: None,
            pressed_button: None,
            open_full_label: "",
            media: None,
            prayer: None,
            clock: None,
            weather: None,
            stats: None,
            quotes: None,
            live: None,
            pack7: None,
        };
        let mut pixels = engine
            .with_island_detail_paint(&render, |width, height, paint| {
                engine.preview_pixels(width, height, paint)
            })
            .expect("render Island detail");
        assert!(pixels.pixels().any(|pixel| pixel[3] != 0));
        // The preview readback is straight-alpha BGRA for GPUI. PNG expects RGBA.
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        // The detail surface is transparent over the capsule. Use the configured
        // solid capsule fill to make the exported detail legible in isolation.
        let fill = island_fill_rgb(&DockSettings::default(), is_dark);
        let mut composite = image::RgbaImage::from_pixel(
            pixels.width(),
            pixels.height(),
            image::Rgba([fill.0, fill.1, fill.2, 255]),
        );
        image::imageops::overlay(&mut composite, &pixels, 0, 0);
        images.push((name, composite));
    }
    images
}

fn maximized_github_fixture() -> (IslandDetailSpec, IslandDetailLayout) {
    use crate::dock::dynamic_island::{card_kit, island_github_columns_layout};
    use crate::widgets::telemetry::GitHubItemSummary;
    use crate::widgets::{IslandDevBody, IslandDevDetail, IslandDevIcon, IslandGitHubColumn};

    let columns: Vec<_> = ["Pull requests", "Issues", "Reviews"]
        .into_iter()
        .enumerate()
        .map(|(index, label)| IslandGitHubColumn {
            label: label.to_owned(),
            count: 2,
            items: (1..=2)
                .map(|number| GitHubItemSummary {
                    number: (index as u32) * 2 + number,
                    title: format!("{label} item {number}"),
                    html_url: String::new(),
                })
                .collect(),
        })
        .collect();
    let (mut layout, height) =
        island_github_columns_layout(440.0, 34.0, 16.0, &columns, "Refresh", Some("Details"));
    let extra = card_kit::expand_measured_panel(&mut layout, height, 500.0, 1.0);
    card_kit::expand_github_content(&mut layout, extra, &columns);
    let mut spec = detail_fixture();
    spec.actions[0].label = "Refresh".into();
    spec.dev = Some(IslandDevDetail {
        icon: IslandDevIcon::GitHub,
        title: "GitHub activity".to_owned(),
        meta: String::new(),
        meta_positive: false,
        body: IslandDevBody::GitHubColumns { columns },
    });
    (spec, layout)
}

fn render_measured_maximized_variants() -> Vec<(&'static str, image::RgbaImage)> {
    use crate::dock::dynamic_island::card_kit;
    use crate::widgets::IslandEmptyState;
    use crate::widgets::island_quotes::QuoteRow;

    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("headless preview engine");
    let mut empty_spec = detail_fixture();
    empty_spec.title = "Calendar".to_owned();
    empty_spec.actions[0].label = "Open settings".into();
    let empty = IslandEmptyState {
        glyph: "\u{E787}",
        message: "Calendar setup required".to_owned(),
        caption: "Open settings to configure the calendar".to_owned(),
        meta: String::new(),
    };
    empty_spec.empty = Some(empty);
    let (mut empty_layout, empty_height) = card_kit::empty_state_layout(
        &empty_spec,
        empty_spec.empty.as_ref().expect("empty fixture"),
        None,
        440.0,
        16.0,
    );
    let extra = card_kit::expand_measured_panel(&mut empty_layout, empty_height, 500.0, 1.0);
    card_kit::expand_empty_content(&mut empty_layout, extra);

    let mut quote_spec = detail_fixture();
    quote_spec.widget_id = "crypto".to_owned();
    quote_spec.title = "Crypto".to_owned();
    let quotes: Vec<_> = ["BTC", "ETH", "SOL", "ADA", "DOGE", "AVAX"]
        .into_iter()
        .map(|ticker| QuoteRow {
            ticker: ticker.to_owned(),
            price: "$42.00".to_owned(),
            change: Some("+2.4%".to_owned()),
        })
        .collect();
    let (mut quote_layout, quote_height) = card_kit::quote_card_layout(
        440.0,
        16.0,
        quotes.len(),
        card_kit::CRYPTO_ROW_H,
        None,
        true,
        0.0,
    );
    let extra = card_kit::expand_measured_panel(&mut quote_layout, quote_height, 500.0, 1.0);
    card_kit::expand_quote_content(&mut quote_layout, extra, card_kit::CRYPTO_ROW_H, 0.0);
    let (github_spec, github_layout) = maximized_github_fixture();

    let mut images = Vec::new();
    for (name, spec, layout, rows, is_dark) in [
        ("empty-dark", &empty_spec, &empty_layout, None, true),
        ("empty-light", &empty_spec, &empty_layout, None, false),
        (
            "quotes-dark",
            &quote_spec,
            &quote_layout,
            Some(quotes.as_slice()),
            true,
        ),
        (
            "quotes-light",
            &quote_spec,
            &quote_layout,
            Some(quotes.as_slice()),
            false,
        ),
        ("github-dark", &github_spec, &github_layout, None, true),
        ("github-light", &github_spec, &github_layout, None, false),
    ] {
        let render = IslandDetailRender {
            spec,
            layout,
            dpi: 1.0,
            is_dark,
            system_colors: None,
            hovered_button: None,
            pressed_button: None,
            open_full_label: "Details",
            media: None,
            prayer: None,
            clock: None,
            weather: None,
            stats: None,
            quotes: rows,
            live: None,
            pack7: None,
        };
        let mut pixels = engine
            .with_island_detail_paint(&render, |width, height, paint| {
                engine.preview_pixels(width, height, paint)
            })
            .expect("render maximized measured card");
        assert!(pixels.pixels().any(|pixel| pixel[3] != 0));
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let fill = island_fill_rgb(&DockSettings::default(), is_dark);
        let mut composite = image::RgbaImage::from_pixel(
            pixels.width(),
            pixels.height(),
            image::Rgba([fill.0, fill.1, fill.2, 255]),
        );
        image::imageops::overlay(&mut composite, &pixels, 0, 0);
        images.push((name, composite));
    }
    images
}

#[test]
fn maximized_measured_cards_render_in_both_themes() {
    let images = render_measured_maximized_variants();
    assert_eq!(images.len(), 6);
    assert_ne!(images[0].1, images[1].1);
    assert_ne!(images[2].1, images[3].1);
    assert_ne!(images[4].1, images[5].1);
}

#[test]
#[ignore = "Exports maximized card review images to the main repository's ignored reports directory"]
fn export_maximized_measured_cards() {
    let common_dir = std::process::Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .expect("locate repository");
    assert!(common_dir.status.success());
    let common_dir = String::from_utf8(common_dir.stdout).expect("Git path is UTF-8");
    let report_dir = std::path::Path::new(common_dir.trim())
        .parent()
        .expect("repository directory")
        .join(".reports/design-system-master/maximized-measured");
    std::fs::create_dir_all(&report_dir).expect("create report directory");
    for (name, pixels) in render_measured_maximized_variants() {
        pixels
            .save(report_dir.join(format!("{name}.png")))
            .expect("save review image");
    }
}

#[test]
fn island_detail_painter_renders_both_layouts_in_both_modes() {
    let images = render_variants();
    for (_, pixels) in &images {
        assert!(pixels.pixels().any(|pixel| pixel[3] != 0));
    }
    assert_ne!(images[0].1, images[1].1);
    assert_ne!(images[2].1, images[3].1);
}

#[test]
fn weather_refresh_hover_is_painted_at_its_mirrored_hit_target() {
    use crate::dock::dynamic_island::island_weather_detail_layout_for_direction;
    use opentaskbar_ui::direction::Direction;

    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("headless preview engine");
    let spec = detail_fixture();
    let weather = IslandWeatherDetail {
        available: true,
        kind: crate::widgets::WeatherKind::Clear,
        temp_text: "21°".into(),
        city_text: "City".into(),
        condition_text: "Clear".into(),
        today_range_text: "18° / 24°".into(),
        feels_like_pill: "21°".into(),
        humidity_pill: "45%".into(),
        wind_pill: "8 km/h".into(),
        forecast_title: "Forecast".into(),
        forecast: vec![IslandWeatherForecastRow {
            day: "Mon".into(),
            kind: crate::widgets::WeatherKind::Clear,
            low_text: "18°".into(),
            high_text: "24°".into(),
            bar_start: 0.2,
            bar_end: 0.8,
        }],
    };
    for direction in [Direction::Ltr, Direction::Rtl] {
        let layout =
            island_weather_detail_layout_for_direction(440.0, 34.0, 320.0, 16.0, 1, direction);
        let button = layout.buttons[0];
        for dpi in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            let render = |hovered_button| {
                let render = IslandDetailRender {
                    spec: &spec,
                    layout: &layout,
                    dpi,
                    is_dark: true,
                    system_colors: None,
                    hovered_button,
                    pressed_button: None,
                    open_full_label: "",
                    media: None,
                    prayer: None,
                    clock: None,
                    weather: Some(&weather),
                    stats: None,
                    quotes: None,
                    live: None,
                    pack7: None,
                };
                engine
                    .with_island_detail_paint(&render, |width, height, paint| {
                        engine.preview_pixels(width, height, paint)
                    })
                    .expect("render weather")
            };
            let resting = render(None);
            let hovered = render(Some(0));
            let panel = layout.panel;
            let left = ((button.0 - panel.0) * dpi).floor() as u32;
            let top = ((button.1 - panel.1) * dpi).floor() as u32;
            let right = ((button.2 - panel.0) * dpi).ceil() as u32;
            let bottom = ((button.3 - panel.1) * dpi).ceil() as u32;
            let mut changed = 0;
            for (x, y, pixel) in hovered.enumerate_pixels() {
                if pixel != resting.get_pixel(x, y) {
                    assert!(x + 2 >= left && x < right + 2 && y + 2 >= top && y < bottom + 2);
                    changed += 1;
                }
            }
            assert!(changed > 0, "refresh hover must be visible");
        }
    }
}

#[test]
fn clock_keyboard_focus_changes_only_the_focused_cell() {
    use crate::dock::dynamic_island::{
        ClockDetailInputs, DetailInputs, build_detail_model, clock_calendar_day_rect,
    };
    use crate::widgets::{self, WidgetRuntime};

    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("headless preview engine");
    let settings = DockSettings::default();
    let mut runtime = WidgetRuntime::default();
    for (is_dark, height) in [(false, 320.0), (false, 500.0), (true, 320.0), (true, 500.0)] {
        let inputs = DetailInputs {
            settings: &settings,
            is_dark,
            width_dips: 440.0,
            height_dips: height,
            maximized_progress: 0.0,
            header_height_dips: 34.0,
            bottom_inset: 16.0,
            scroll_offset: 0.0,
            notch_stats: false,
            allow_open_full: false,
            copied_clip: None,
            media_scrub_ratio: None,
            hovered_media_bar: false,
            clock: ClockDetailInputs::default(),
        };
        let mut model = build_detail_model(&mut runtime, "clock", &inputs);
        let clock = model.clock.as_ref().expect("clock detail");
        let grid = widgets::telemetry::CalendarGridInfo::new(
            clock.year,
            clock.month,
            clock.first_day_of_week,
        );
        let cell = clock_calendar_day_rect(
            model.layout.clock.as_ref().expect("clock layout").cal_grid,
            grid,
            12,
            opentaskbar_ui::direction::direction().is_rtl(),
        )
        .expect("day cell");
        let panel = model.layout.panel;
        for dpi in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            let render_pixels = |model: &crate::dock::dynamic_island::DetailModel| {
                let spec = model.shown_spec();
                let render = model.render(&spec, "", dpi, is_dark, None, None, None);
                engine
                    .with_island_detail_paint(&render, |width, height, paint| {
                        engine.preview_pixels(width, height, paint)
                    })
                    .expect("render clock")
            };
            model.clock.as_mut().expect("clock detail").focused_day = None;
            let resting = render_pixels(&model);
            model.clock.as_mut().expect("clock detail").focused_day = Some(12);
            let focused = render_pixels(&model);
            let left = ((cell.0 - panel.0) * dpi).floor().max(0.0) as u32;
            let top = ((cell.1 - panel.1) * dpi).floor().max(0.0) as u32;
            let right = ((cell.2 - panel.0) * dpi).ceil() as u32;
            let bottom = ((cell.3 - panel.1) * dpi).ceil() as u32;
            let mut changed = 0;
            for (x, y, pixel) in focused.enumerate_pixels() {
                if pixel != resting.get_pixel(x, y) {
                    assert!(
                        x + 2 >= left && x < right + 2 && y + 2 >= top && y < bottom + 2,
                        "focus changed a pixel outside the day cell at {x},{y}"
                    );
                    changed += 1;
                }
            }
            assert!(changed > 0, "keyboard focus must be visible");
        }
    }
}

#[test]
fn clock_calendar_system_colours_distinguish_today_and_selection() {
    use crate::dock::dynamic_island::{
        ClockDetailInputs, DetailInputs, build_detail_model, clock_calendar_day_rect,
    };
    use crate::widgets::{WidgetRuntime, telemetry::CalendarGridInfo};

    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("preview engine");
    let settings = DockSettings::default();
    let inputs = DetailInputs {
        settings: &settings,
        is_dark: true,
        width_dips: 440.0,
        height_dips: 500.0,
        maximized_progress: 0.0,
        header_height_dips: 34.0,
        bottom_inset: 16.0,
        scroll_offset: 0.0,
        notch_stats: false,
        allow_open_full: false,
        copied_clip: None,
        media_scrub_ratio: None,
        hovered_media_bar: false,
        clock: ClockDetailInputs::default(),
    };
    let mut model = build_detail_model(&mut WidgetRuntime::default(), "clock", &inputs);
    let clock = model.clock.as_mut().expect("clock detail");
    clock.today_day = 13;
    clock.selected_day = Some((clock.year, clock.month, 12));
    clock.focused_day = None;
    clock.hovered_day = None;
    let grid = CalendarGridInfo::new(clock.year, clock.month, clock.first_day_of_week);
    let day_rect = |day| {
        clock_calendar_day_rect(
            model.layout.clock.as_ref().expect("clock layout").cal_grid,
            grid,
            day,
            opentaskbar_ui::direction::direction().is_rtl(),
        )
        .expect("day cell")
    };
    let selected = day_rect(12);
    let today = day_rect(13);
    let panel = model.layout.panel;
    let text = (255_u8, 230_u8, 0_u8);
    let background = (12_u8, 34_u8, 56_u8);
    for is_dark in [false, true] {
        for dpi in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            let spec = model.shown_spec();
            let render = model.render(
                &spec,
                "",
                dpi,
                is_dark,
                Some((text, background)),
                None,
                None,
            );
            let pixels = engine
                .with_island_detail_paint(&render, |width, height, paint| {
                    engine.preview_pixels(width, height, paint)
                })
                .expect("render clock");
            let has_opaque = |rect: (f32, f32, f32, f32), colour: (u8, u8, u8)| {
                pixels.enumerate_pixels().any(|(x, y, pixel)| {
                    let px = x as f32 / dpi + panel.0;
                    let py = y as f32 / dpi + panel.1;
                    px >= rect.0
                        && px < rect.2
                        && py >= rect.1
                        && py < rect.3
                        && pixel.0 == [colour.2, colour.1, colour.0, 255]
                })
            };
            assert!(has_opaque(selected, text), "selected fill at dpi={dpi}");
            assert!(
                has_opaque(selected, background),
                "selected text at dpi={dpi}"
            );
            assert!(has_opaque(today, text), "today outline at dpi={dpi}");
            assert!(
                !has_opaque(today, background),
                "today must retain the surface background"
            );
        }
    }
}

#[test]
fn prayer_detail_uses_system_ink_for_the_time() {
    use crate::dock::dynamic_island::{ClockDetailInputs, DetailInputs, build_detail_model};
    use crate::widgets::WidgetRuntime;

    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("preview engine");
    let settings = DockSettings::default();
    let inputs = DetailInputs {
        settings: &settings,
        is_dark: true,
        width_dips: 440.0,
        height_dips: 500.0,
        maximized_progress: 0.0,
        header_height_dips: 34.0,
        bottom_inset: 16.0,
        scroll_offset: 0.0,
        notch_stats: false,
        allow_open_full: false,
        copied_clip: None,
        media_scrub_ratio: None,
        hovered_media_bar: false,
        clock: ClockDetailInputs::default(),
    };
    let model = build_detail_model(&mut WidgetRuntime::default(), "prayer", &inputs);
    let mut spec = model.shown_spec();
    spec.empty = None;
    spec.headline = "12:34".into();
    let text = (255_u8, 230_u8, 0_u8);
    let background = (12_u8, 34_u8, 56_u8);
    let time = model
        .layout
        .clock
        .as_ref()
        .expect("prayer layout")
        .time_rect;
    let panel = model.layout.panel;
    for dpi in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
        let render = model.render(&spec, "", dpi, true, Some((text, background)), None, None);
        let pixels = engine
            .with_island_detail_paint(&render, |width, height, paint| {
                engine.preview_pixels(width, height, paint)
            })
            .expect("render prayer");
        assert!(
            pixels.enumerate_pixels().any(|(x, y, pixel)| {
                let px = x as f32 / dpi + panel.0;
                let py = y as f32 / dpi + panel.1;
                px >= time.0
                    && px < time.2
                    && py >= time.1
                    && py < time.3
                    && pixel.0 == [text.2, text.1, text.0, 255]
            }),
            "prayer time must use system ink at dpi={dpi}"
        );
    }
}

#[test]
fn media_detail_uses_inverse_system_colours_for_transport() {
    use crate::dock::dynamic_island::{ClockDetailInputs, DetailInputs, build_detail_model};
    use crate::widgets::WidgetRuntime;

    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("preview engine");
    let settings = DockSettings::default();
    let inputs = DetailInputs {
        settings: &settings,
        is_dark: true,
        width_dips: 440.0,
        height_dips: 246.0,
        maximized_progress: 0.0,
        header_height_dips: 34.0,
        bottom_inset: 16.0,
        scroll_offset: 0.0,
        notch_stats: false,
        allow_open_full: false,
        copied_clip: None,
        media_scrub_ratio: None,
        hovered_media_bar: false,
        clock: ClockDetailInputs::default(),
    };
    let model = build_detail_model(&mut WidgetRuntime::default(), "media", &inputs);
    let mut spec = model.shown_spec();
    spec.empty = None;
    let media = crate::dock::dcomp::IslandMediaDetail {
        has_media: true,
        playing: false,
        position_text: "1:00".into(),
        duration_text: "3:00".into(),
        progress: Some(1.0 / 3.0),
        can_seek: true,
        hovered: false,
        cover_pixels: None,
        cover_path: None,
        artwork_revision: 0,
    };
    let text = (255_u8, 230_u8, 0_u8);
    let background = (12_u8, 34_u8, 56_u8);
    let button = model.layout.buttons[1];
    let panel = model.layout.panel;
    for dpi in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
        let render = |hovered, pressed| {
            let mut render = model.render(
                &spec,
                "",
                dpi,
                true,
                Some((text, background)),
                hovered,
                pressed,
            );
            render.media = Some(&media);
            engine
                .with_island_detail_paint(&render, |width, height, paint| {
                    engine.preview_pixels(width, height, paint)
                })
                .expect("render media")
        };
        let resting = render(None, None);
        let hovered = render(Some(1), None);
        let pressed = render(None, Some(1));
        let has_colour = |colour: (u8, u8, u8)| {
            resting.enumerate_pixels().any(|(x, y, pixel)| {
                let px = x as f32 / dpi + panel.0;
                let py = y as f32 / dpi + panel.1;
                px >= button.0
                    && px < button.2
                    && py >= button.1
                    && py < button.3
                    && pixel.0 == [colour.2, colour.1, colour.0, 255]
            })
        };
        assert!(has_colour(text), "play fill at dpi={dpi}");
        // The small glyph is antialiased over the opaque fill.
        assert!(
            resting.enumerate_pixels().any(|(x, y, pixel)| {
                let px = x as f32 / dpi + panel.0;
                let py = y as f32 / dpi + panel.1;
                px >= button.0
                    && px < button.2
                    && py >= button.1
                    && py < button.3
                    && pixel[3] > 240
                    && pixel[2] < 110
                    && pixel[1] < 120
                    && pixel[0] < 100
            }),
            "play glyph at dpi={dpi}"
        );
        assert_ne!(resting, hovered);
        assert_ne!(hovered, pressed);
    }
}

#[test]
fn primary_island_action_uses_readable_text_on_a_light_accent() {
    use design::tokens::{Rgba, TokenMap, TokenValue};

    let _guard = design::theme::theme_test_guard();
    let mut tokens = TokenMap::new();
    tokens.insert(
        "WidgetAccent".into(),
        TokenValue::Solid(Rgba::from_rgb(255, 255, 255)),
    );
    tokens.insert(
        "AccentText".into(),
        TokenValue::Solid(Rgba::from_rgb(0, 0, 0)),
    );
    design::theme::apply_pack_tokens_to_palette(&tokens);
    let engine = DcompEngine::for_previews().expect("headless preview engine");
    let mut spec = detail_fixture();
    spec.actions[0].primary = true;
    let layout = island_detail_layout(440.0, 34.0, 246.0, spec.rows.len(), spec.actions.len());
    let render = IslandDetailRender {
        spec: &spec,
        layout: &layout,
        dpi: 1.0,
        is_dark: true,
        system_colors: None,
        hovered_button: None,
        pressed_button: None,
        open_full_label: "",
        media: None,
        prayer: None,
        clock: None,
        weather: None,
        stats: None,
        quotes: None,
        live: None,
        pack7: None,
    };
    let pixels = engine.with_island_detail_paint(&render, |width, height, paint| {
        engine.preview_pixels(width, height, paint)
    });
    design::theme::apply_pack_tokens_to_palette(TokenMap::new());
    let pixels = pixels.expect("render primary action");
    let button = layout.buttons[0];
    let left = (button.0 - layout.panel.0 + 3.0) as u32;
    let top = (button.1 - layout.panel.1 + 3.0) as u32;
    let right = (button.2 - layout.panel.0 - 3.0) as u32;
    let bottom = (button.3 - layout.panel.1 - 3.0) as u32;
    assert!((top..bottom).any(|y| (left..right).any(|x| {
        let pixel = pixels.get_pixel(x, y).0;
        pixel[0] < 60 && pixel[1] < 60 && pixel[2] < 60 && pixel[3] > 200
    })));
}

#[test]
#[ignore = "Exports design review images into the main repository's ignored reports directory"]
fn export_island_detail_candidates() {
    use crate::dock::dynamic_island::{ClockDetailInputs, DetailInputs, build_detail_model};
    use crate::widgets::WidgetRuntime;

    let common_dir = std::process::Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .expect("locate repository");
    assert!(common_dir.status.success());
    let common_dir = String::from_utf8(common_dir.stdout).expect("Git path is UTF-8");
    let report_dir = std::path::Path::new(common_dir.trim())
        .parent()
        .expect("repository directory")
        .join(".reports/design-system-master");
    std::fs::create_dir_all(&report_dir).expect("create report directory");
    for (name, pixels) in render_variants() {
        pixels
            .save(report_dir.join(format!("island-{name}.png")))
            .expect("save design review image");
    }
    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("headless preview engine");
    let settings = DockSettings::default();
    let mut runtime = WidgetRuntime::default();
    for (name, is_dark) in [("dark", true), ("light", false)] {
        let inputs = DetailInputs {
            settings: &settings,
            is_dark,
            width_dips: 440.0,
            height_dips: 500.0,
            maximized_progress: 1.0,
            header_height_dips: 34.0,
            bottom_inset: 16.0,
            scroll_offset: 0.0,
            notch_stats: false,
            allow_open_full: false,
            copied_clip: None,
            media_scrub_ratio: None,
            hovered_media_bar: false,
            clock: ClockDetailInputs::default(),
        };
        let model = build_detail_model(&mut runtime, "clock", &inputs);
        let spec = model.shown_spec();
        let render = model.render(&spec, "", 1.0, is_dark, None, None, None);
        let mut pixels = engine
            .with_island_detail_paint(&render, |width, height, paint| {
                engine.preview_pixels(width, height, paint)
            })
            .expect("render maximized clock");
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let fill = island_fill_rgb(&settings, is_dark);
        let mut composite = image::RgbaImage::from_pixel(
            pixels.width(),
            pixels.height(),
            image::Rgba([fill.0, fill.1, fill.2, 255]),
        );
        image::imageops::overlay(&mut composite, &pixels, 0, 0);
        composite
            .save(report_dir.join(format!("island-maximized-clock-{name}.png")))
            .expect("save maximized clock review image");
    }
}

fn render_locale_quick_settings_and_clock(
    engine: &DcompEngine,
    locale: &str,
) -> (image::RgbaImage, image::RgbaImage) {
    use crate::dock::dynamic_island::{ClockDetailInputs, DetailInputs, build_detail_model};
    use crate::widgets::WidgetRuntime;
    use opentaskbar_core::i18n as loc;

    let prev = opentaskbar_core::i18n::language().to_owned();
    opentaskbar_core::i18n::init(Some(locale));
    let settings = DockSettings::default();
    let mut runtime = WidgetRuntime::default();
    let qs_spec = runtime.island_chip_spec("quicksettings", &settings, true);
    let qs = engine
        .paint_widget_chip_surface(
            &qs_spec,
            180.0,
            38.0,
            1.0,
            true,
            WidgetInteraction::Idle,
            None,
            1.0,
            ChipChrome::Bare,
            &ChipPaintData::Live,
            |engine, width, height, paint| {
                engine.preview_pixels(width, height, &mut |dc| paint(dc))
            },
        )
        .expect("render quicksettings chip");
    let inputs = DetailInputs {
        settings: &settings,
        is_dark: true,
        width_dips: 440.0,
        height_dips: 360.0,
        maximized_progress: 0.0,
        header_height_dips: 34.0,
        bottom_inset: 16.0,
        scroll_offset: 0.0,
        notch_stats: false,
        allow_open_full: false,
        copied_clip: None,
        media_scrub_ratio: None,
        hovered_media_bar: false,
        clock: ClockDetailInputs::default(),
    };
    let mut model = build_detail_model(&mut runtime, "clock", &inputs);
    // At midnight there is no fill to measure. Near day-end the two fill
    // centers converge even when the bar is correctly mirrored.
    let clock = model.clock.as_mut().expect("clock detail");
    clock.time_text = "12:00".to_owned();
    clock.day_progress = 0.5;
    clock.day_progress_text = format!(
        "{} · {}",
        crate::widgets::day_progress_percent_text(clock.day_progress),
        loc::t(loc::Key::DayProgressRemaining.args(&["12"])),
    );
    let spec = model.shown_spec();
    let render = model.render(&spec, "", 1.0, true, None, None, None);
    let clock = engine
        .with_island_detail_paint(&render, |width, height, paint| {
            engine.preview_pixels(width, height, paint)
        })
        .expect("render clock detail");
    opentaskbar_core::i18n::init(Some(&prev));
    (qs, clock)
}

#[test]
fn rtl_and_cjk_island_render_matrix_produces_distinct_non_empty_surfaces() {
    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("headless preview engine");
    let (en_qs, en_clock) = render_locale_quick_settings_and_clock(&engine, "en-US");
    let (ar_qs, ar_clock) = render_locale_quick_settings_and_clock(&engine, "ar");
    let (tr_qs, tr_clock) = render_locale_quick_settings_and_clock(&engine, "tr-TR");
    let (ja_qs, ja_clock) = render_locale_quick_settings_and_clock(&engine, "ja-JP");
    for (name, img) in [
        ("en-qs", &en_qs),
        ("ar-qs", &ar_qs),
        ("tr-qs", &tr_qs),
        ("ja-qs", &ja_qs),
        ("en-clock", &en_clock),
        ("ar-clock", &ar_clock),
        ("tr-clock", &tr_clock),
        ("ja-clock", &ja_clock),
    ] {
        let opaque = img.pixels().filter(|p| p.0[3] > 32).count();
        assert!(
            opaque > 100,
            "{name} rendered unexpectedly empty ({opaque} px)"
        );
    }
    assert_ne!(
        ar_clock.as_raw(),
        en_clock.as_raw(),
        "Arabic RTL clock detail must differ visually from English LTR"
    );
    assert_ne!(
        ja_clock.as_raw(),
        en_clock.as_raw(),
        "Japanese CJK clock detail must differ visually from English LTR"
    );
    assert_ne!(
        tr_clock.as_raw(),
        en_clock.as_raw(),
        "Turkish clock detail must differ visually from English"
    );
    // In the clock summary column (left half), the teal day-progress bar must
    // fill from the left in en-US (LTR) and from the right in ar (RTL).
    let bar_center_x = |img: &image::RgbaImage| -> Option<f32> {
        let h = img.height();
        let w = img.width() / 2;
        let mut sum = 0u64;
        let mut count = 0u64;
        for y in (h.saturating_sub(24))..h {
            for x in 0..w {
                let [b, g, r, a] = img.get_pixel(x, y).0;
                if a > 120 && g > 140 && b > 140 && r < 100 {
                    sum += u64::from(x);
                    count += 1;
                }
            }
        }
        (count > 0).then_some(sum as f32 / count as f32)
    };
    let en_bar_x = bar_center_x(&en_clock).expect("LTR progress bar pixels");
    let ar_bar_x = bar_center_x(&ar_clock).expect("RTL progress bar pixels");
    assert!(
        ar_bar_x > en_bar_x + 40.0,
        "RTL progress bar must anchor on the right side (ar={ar_bar_x:.1}, en={en_bar_x:.1})"
    );
}

#[test]
#[ignore = "writes RTL/CJK review PNGs into .reports/rtl-matrix-2026-12-26"]
fn export_rtl_matrix_images() {
    let _guard = design::theme::theme_test_guard();
    let report_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".reports/rtl-matrix-2026-12-26");
    std::fs::create_dir_all(&report_dir).expect("create rtl matrix directory");
    let engine = DcompEngine::for_previews().expect("headless preview engine");
    for locale in ["en-US", "ar", "tr-TR", "ja-JP"] {
        let (mut qs, mut clock) = render_locale_quick_settings_and_clock(&engine, locale);
        for pixel in qs.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        for pixel in clock.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        qs.save(report_dir.join(format!("quicksettings-{locale}.png")))
            .expect("save quicksettings png");
        clock
            .save(report_dir.join(format!("clock-{locale}.png")))
            .expect("save clock png");
    }
}

#[test]
fn dcomp_surface_render_loop_keeps_handles_and_gdi_objects_bounded() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetGuiResources(hprocess: windows_sys::Win32::Foundation::HANDLE, uiflags: u32) -> u32;
    }
    const GR_GDIOBJECTS: u32 = 0;
    const GR_USEROBJECTS: u32 = 1;

    let _guard = design::theme::theme_test_guard();
    let engine = DcompEngine::for_previews().expect("headless preview engine");
    let spec = WidgetChipSpec::Audio {
        volume: 55,
        muted: false,
    };
    let sample = || {
        // SAFETY: querying handle and GUI resource counts for our own live process.
        unsafe {
            let process = GetCurrentProcess();
            let mut handles = 0u32;
            let _ = GetProcessHandleCount(process, &raw mut handles);
            let gdi = GetGuiResources(process, GR_GDIOBJECTS);
            let user = GetGuiResources(process, GR_USEROBJECTS);
            (handles, gdi, user)
        }
    };
    let render_once = || {
        engine
            .paint_widget_chip_surface(
                &spec,
                100.0,
                38.0,
                1.0,
                true,
                WidgetInteraction::Idle,
                None,
                1.0,
                ChipChrome::Bare,
                &ChipPaintData::Live,
                |engine, width, height, paint| {
                    engine.preview_pixels(width, height, &mut |dc| paint(dc))
                },
            )
            .expect("render audio chip")
    };
    // Warm up one-time font/format/cache allocations before measuring trend.
    for _ in 0..4 {
        drop(render_once());
    }
    let before = sample();
    for _ in 0..40 {
        drop(render_once());
    }
    let after = sample();
    let handle_growth = after.0.saturating_sub(before.0);
    let gdi_growth = after.1.saturating_sub(before.1);
    let user_growth = after.2.saturating_sub(before.2);
    assert!(
        handle_growth <= 32 && gdi_growth <= 16 && user_growth <= 16,
        "resource leak detected over 40 renders: before={before:?} after={after:?}"
    );
}
