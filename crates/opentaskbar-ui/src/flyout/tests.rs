#![allow(clippy::unchecked_time_subtraction, clippy::undocumented_unsafe_blocks)]
#![allow(clippy::unreadable_literal)]
use super::telemetry::calendar_leading_blanks;
use super::{
    DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, Duration, FLYOUT_CLASS_NAME,
    FLYOUT_CLASS_STYLE, FlyoutBlock, FlyoutButton, FlyoutEdge, FlyoutOptions, FlyoutSpec, Instant,
    LiveEvent, LiveOutcome, MENU_CLASS_CACHE_TTL, MENU_CLASS_PROBE, MenuClassProbe, MetricTab,
    POINT, RECT, REOPEN_SUPPRESSION_WINDOW, TrafficColumn, WM_APP_MENU_CANDIDATE, WmCloseAction,
    anim_interval_for_fps, app_row_targets, blend_rgb, block_height_px_for_width,
    calendar_weekday_order, draw_gdi_text, flyout_available_height, flyout_origin, format_clock,
    is_native_menu_class, layout_flyout, live_tick_allowed, live_tick_tag, pack_point,
    point_in_interactive_plot, post_menu_candidate, preserve_calendar_navigation, pt_in_rect,
    record_closed, render_spec_to_bgra, resolve_live_outcome, should_suppress_reopen,
    stays_open_for_external_menu, suppression_window_hit, text_area_height_px, unpack_point,
    weekday_short_label, wm_close_action,
};
use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC};
use windows_sys::Win32::UI::WindowsAndMessaging::{WM_CLOSE, WM_KEYDOWN, WM_PAINT};

#[test]
fn keyboard_actions_respect_target_type_and_live_slider_values() {
    use super::{
        HitTarget, KeyboardTargetAction, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE,
        keyboard_target_action, matching_target_index, next_keyboard_target,
    };

    let rect = RECT::default();
    let button = HitTarget::click(1, rect);
    let input = HitTarget::text(2, rect);
    let volume = HitTarget::slider(3, rect, false);
    let seek = HitTarget::slider(4, rect, true);
    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 240.0,
        blocks: vec![
            FlyoutBlock::AudioSliderSection {
                label: String::new(),
                device_name: String::new(),
                value_text: String::new(),
                ratio: 0.5,
                muted: false,
                mute_id: 5,
                slider_id: 3,
                icon: None,
                compact: false,
            },
            FlyoutBlock::SeekSlider {
                id: 4,
                label: String::new(),
                position_secs: 0,
                duration_secs: 1,
                ratio: 0.99,
            },
        ],
    };
    assert_eq!(
        keyboard_target_action(button, VK_RETURN, &spec, true),
        Some(KeyboardTargetAction::Activate(1))
    );
    assert_eq!(
        keyboard_target_action(input, VK_RETURN, &spec, true),
        Some(KeyboardTargetAction::Edit(2))
    );
    assert_eq!(keyboard_target_action(input, VK_SPACE, &spec, true), None);
    assert_eq!(keyboard_target_action(volume, VK_RETURN, &spec, true), None);
    assert_eq!(
        keyboard_target_action(volume, VK_LEFT, &spec, true),
        Some(KeyboardTargetAction::Adjust {
            id: 3,
            ratio: 0.45,
            seek: false
        })
    );
    assert_eq!(keyboard_target_action(volume, VK_RIGHT, &spec, false), None);
    assert_eq!(
        keyboard_target_action(seek, VK_RIGHT, &spec, true),
        Some(KeyboardTargetAction::Adjust {
            id: 4,
            ratio: 1.0,
            seek: true
        })
    );
    assert_eq!(
        matching_target_index(&[seek, button, volume], volume),
        Some(2)
    );
    assert_eq!(matching_target_index(&[seek, button], volume), None);
    assert_eq!(
        matching_target_index(&[HitTarget::text(3, rect)], volume),
        None
    );
    let targets = [button, volume, input];
    assert_eq!(
        next_keyboard_target(&targets, Some(0), false, false),
        Some(2)
    );
    assert_eq!(
        next_keyboard_target(&targets, Some(2), true, false),
        Some(0)
    );
    assert_eq!(
        next_keyboard_target(&targets, Some(0), false, true),
        Some(1)
    );
    assert_eq!(next_keyboard_target(&[volume], None, false, false), None);
    assert_eq!(next_keyboard_target(&[], None, false, true), None);
}

#[test]
fn audio_slider_section_emits_draggable_slider_targets() {
    // Regression: the per-application volume sliders must remain hit-testable in
    // both the compact and full Audio flyout layouts. Removing these targets makes
    // the sliders unpaintable/unadjustable while the data model still supplies ratios.
    let block = |compact: bool, slider_id: u32| FlyoutBlock::AudioSliderSection {
        label: "Volume".to_owned(),
        device_name: "Speakers".to_owned(),
        value_text: "50%".to_owned(),
        ratio: 0.5,
        muted: false,
        mute_id: slider_id - 1,
        slider_id,
        icon: None,
        compact,
    };
    for (compact, slider_id) in [(true, 101u32), (false, 103u32)] {
        let spec = FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed(""),
            subtitle: None,
            width_dips: 320.0,
            blocks: vec![block(compact, slider_id)],
        };
        let (_, _, targets) = layout_flyout(&spec, 320, 1.0);
        assert!(
            targets.iter().any(|t| {
                t.id == slider_id && t.is_slider && !t.is_seek && t.rect.right > t.rect.left
            }),
            "compact={compact}: missing non-seek slider hit target {slider_id}"
        );
        assert!(
            targets
                .iter()
                .any(|t| t.id == slider_id - 1 && !t.is_slider),
            "compact={compact}: missing mute hit target"
        );
    }
}

#[test]
fn draw_gdi_text_ignores_empty_strings_without_crashing() {
    unsafe {
        let hdc = CreateCompatibleDC(std::ptr::null_mut());
        assert!(!hdc.is_null());
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 120,
            bottom: 24,
        };
        draw_gdi_text(
            hdc,
            "",
            &mut rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        draw_gdi_text(
            hdc,
            "Today",
            &mut rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        DeleteDC(hdc);
    }
}

#[test]
fn background_app_targets_do_not_overlap_at_supported_scales() {
    for dpi in [1.0, 1.25, 1.5, 2.0] {
        let right = (300.0 * dpi) as i32;
        let [app, pin, stop, close] = app_row_targets(12, right, 40, dpi);

        assert!(pt_in_rect(&app, pin.left - 1, 40));
        assert!(!pt_in_rect(&app, pin.left, 40));
        assert!(pt_in_rect(&pin, pin.left, 40));
        assert!(!pt_in_rect(&pin, stop.left, 40));
        assert!(pt_in_rect(&stop, stop.left, 40));
        assert!(!pt_in_rect(&stop, close.left, 40));
        assert!(pt_in_rect(&close, close.left, 40));
        assert!(!pt_in_rect(&close, right, 40));
        assert!(!pt_in_rect(&close, close.left, close.bottom));
    }
}

/// C2 field names/types are part of the ↔ contract; keep them constructible.
#[test]
fn c2_blocks_have_the_agreed_field_signatures() {
    let blocks = vec![
        FlyoutBlock::SeekSlider {
            id: 11,
            label: "Position".to_owned(),
            position_secs: 42,
            duration_secs: 180,
            ratio: 42.0 / 180.0,
        },
        FlyoutBlock::TextInput {
            id: 12,
            label: std::borrow::Cow::Borrowed("Minutes"),
            value: "5".to_owned(),
            numeric: true,
            password: false,
            min: 1.0,
            max: 1440.0,
        },
        FlyoutBlock::TextArea {
            id: 14,
            label: "Note body".to_owned(),
            value: "First line\nSecond line".to_owned(),
            max_chars: 10_000,
        },
        FlyoutBlock::Paragraph(std::borrow::Cow::Borrowed("A wrapped note preview.")),
        FlyoutBlock::Chart {
            label: "Network".to_owned(),
            series: vec![("Down".to_owned(), vec![0.2, 0.7, 0.4])],
            accent: (0x2d, 0xd4, 0xbf),
        },
        FlyoutBlock::Image {
            glyph: 0xE9C4,
            path: None,
            pixels: None,
            size_dips: 48.0,
            centered: false,
        },
        FlyoutBlock::IconBar {
            buttons: vec![(13, "Reset".to_owned(), 0xE72C, false)],
            columns: 4,
        },
    ];
    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed("C2"),
        subtitle: None,
        width_dips: 320.0,
        blocks,
    };
    let (top, height, targets) = layout_flyout(&spec, 320, 1.0);
    assert!(top > 0 && height > 0);
    // SeekSlider is draggable, TextInput focusable, IconBar has one button.
    assert!(
        targets
            .iter()
            .any(|t| t.id == 11 && t.is_slider && t.is_seek)
    );
    assert!(targets.iter().any(|t| t.id == 12 && t.is_text));
    assert!(targets.iter().any(|t| t.id == 14 && t.is_text));
    assert!(
        targets
            .iter()
            .any(|t| t.id == 13 && !t.is_slider && !t.is_text)
    );

    // LiveEvent owns text, so the enum cannot be Copy.
    let event = LiveEvent::TextCommit {
        id: 12,
        text: "30".to_owned(),
    };
    match event {
        LiveEvent::TextCommit { id, text } => {
            assert_eq!(id, 12);
            assert_eq!(text, "30");
        }
        _ => panic!("wrong event"),
    }
    assert_eq!(format_clock(125), "2:05");
}

#[test]
fn multiline_blocks_reserve_wrapped_content_and_editor_targets() {
    let short = FlyoutBlock::Paragraph(std::borrow::Cow::Borrowed("Short"));
    let long = FlyoutBlock::Paragraph(std::borrow::Cow::Owned(
        "A longer note preview that wraps across several lines.".repeat(8),
    ));
    assert!(
        block_height_px_for_width(&long, 1.0, 250) > block_height_px_for_width(&short, 1.0, 250)
    );
    assert!(text_area_height_px("line one\nline two", 1.0, 250) >= 102);
}

#[test]
fn tray_first_release_is_immediate_and_double_click_continues_it() {
    let mut clicks = super::TrayClickState::default();
    clicks.press(Some(100), false);
    assert!(matches!(
        clicks.release(Some(100)),
        Some(super::LiveEvent::Click(100))
    ));
    clicks.press(Some(100), true);
    assert!(matches!(
        clicks.release(Some(100)),
        Some(super::LiveEvent::DoubleClick(100))
    ));
}

#[test]
fn tray_double_click_requires_the_same_row() {
    let mut clicks = super::TrayClickState::default();
    clicks.press(Some(100), false);
    clicks.release(Some(100));
    clicks.press(Some(104), true);
    assert!(matches!(
        clicks.release(Some(104)),
        Some(super::LiveEvent::Click(104))
    ));
    // A dismissal clears the previous gesture.
    clicks = super::TrayClickState::default();
    clicks.press(Some(104), true);
    assert!(matches!(
        clicks.release(Some(104)),
        Some(super::LiveEvent::Click(104))
    ));
    // A normal new press does not become a double-click.
    clicks.press(Some(104), false);
    assert!(matches!(
        clicks.release(Some(104)),
        Some(super::LiveEvent::Click(104))
    ));
}

#[test]
fn flyout_class_has_no_rectangular_drop_shadow() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CS_DBLCLKS, CS_DROPSHADOW};
    assert_eq!(FLYOUT_CLASS_STYLE & CS_DROPSHADOW, 0);
    assert_eq!(FLYOUT_CLASS_STYLE & CS_DBLCLKS, CS_DBLCLKS);
    assert_eq!(FLYOUT_CLASS_NAME, "OpenTaskBarFlyout");
    let code = concat!(
        include_str!("input.rs"),
        include_str!("accessible.rs"),
        include_str!("calendar.rs"),
        include_str!("gallery.rs"),
        include_str!("layout.rs"),
        include_str!("model.rs"),
        include_str!("power_mode.rs"),
        include_str!("render.rs"),
        include_str!("render/charts.rs"),
        include_str!("render/helpers.rs"),
        include_str!("render/methods.rs"),
        include_str!("render/paint.rs"),
        include_str!("render/screen_time.rs"),
        include_str!("screen_time_anim.rs"),
        include_str!("render/wireless_battery.rs"),
        include_str!("wireless_battery_anim.rs"),
        include_str!("render/gallery.rs"),
        include_str!("render/team_b.rs"),
        include_str!("spec.rs"),
        include_str!("../flyout.rs"),
    );
    let register = code
        .find("let wc = WNDCLASSEXW {")
        .expect("flyout class registration");
    let window: String = code[register..].chars().take(400).collect();
    assert!(window.contains("style: FLYOUT_CLASS_STYLE"));
}

#[test]
fn flyout_options_defaults_match_the_shared_dock_flyout() {
    let options = FlyoutOptions::default();
    assert!(!options.stays_open);
    assert!(!options.retain_for_external_context_menu);
    assert_eq!(options.edge, FlyoutEdge::Bottom);
    assert_eq!(options.shadow_rings, 4);
    // Presets for the tray / folder-stack call sites.
    assert!(super::FlyoutOptions::tray().retain_for_external_context_menu);
    assert!(!super::FlyoutOptions::tray().stays_open);
    assert!(!super::FlyoutOptions::stack().stays_open);
    assert_eq!(
        super::FlyoutOptions::default()
            .with_edge(FlyoutEdge::Left)
            .edge,
        FlyoutEdge::Left
    );
    // Only an explicit edge anchor overrides a journaled position.
    assert!(!options.uses_anchor_position());
    assert!(!super::FlyoutOptions::tray().uses_anchor_position());
    let top = super::FlyoutOptions::tray().with_edge(FlyoutEdge::Top);
    assert_eq!(top.edge, FlyoutEdge::Top);
    assert!(top.uses_anchor_position());
    assert!(top.retain_for_external_context_menu);
    assert_eq!(blend_rgb(0x000000, 0xffffff, 0.5), 0x808080);
}

#[test]
fn flyout_placement_stays_inside_the_work_area() {
    // 1920x1080 monitor whose taskbar reserves the bottom 48 px.
    let work = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1032,
    };
    let margin = 10;

    // Top edge (Dynamic Island): opens directly below the anchor.
    let h = flyout_available_height(FlyoutEdge::Top, true, &work, 60, margin, 160);
    assert_eq!(h, 1032 - margin - 60);
    assert_eq!(
        flyout_origin(FlyoutEdge::Top, &work, 960, 60, 300, 400, margin),
        (810, 60)
    );

    // Bottom edge, anchored: only the room above the anchor is usable.
    let h = flyout_available_height(FlyoutEdge::Bottom, true, &work, 700, margin, 160);
    assert_eq!(h, 700 - margin);
    let (_, y) = flyout_origin(FlyoutEdge::Bottom, &work, 960, 700, 300, h, margin);
    assert_eq!(y + h, 700);

    // Unanchored: the whole work area, and the bottom edge never passes rcWork.
    let h = flyout_available_height(FlyoutEdge::Bottom, false, &work, 1080, margin, 160);
    assert_eq!(h, 1032 - 2 * margin);
    let (x, y) = flyout_origin(FlyoutEdge::Bottom, &work, 1910, 1080, 300, h, margin);
    assert!(y + h <= work.bottom - margin, "{y}+{h}");
    assert!(x + 300 <= work.right - margin);

    // A wrong-side anchor keeps a usable minimum instead of a 1 px popup.
    assert_eq!(
        flyout_available_height(FlyoutEdge::Top, true, &work, 1030, margin, 160),
        160
    );

    // Negative virtual-desktop origin (monitor left of the primary).
    let left_work = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1032,
    };
    let (x, _) = flyout_origin(FlyoutEdge::Bottom, &left_work, -5, 1000, 300, 200, margin);
    assert_eq!(x, -300 - margin);
}

#[test]
fn default_anim_interval_is_16ms() {
    // Auto mode: 16 ms ticks (~60 Hz) rather than 8 ms (125 Hz).
    assert_eq!(anim_interval_for_fps(0), 16);
    assert_eq!(anim_interval_for_fps(60), 16);
    assert_eq!(anim_interval_for_fps(120), 8);
    assert_eq!(anim_interval_for_fps(15), 66);
    assert_eq!(anim_interval_for_fps(1), 66); // clamped to 15 FPS
}

#[test]
fn deferred_menu_candidate_carries_exact_screen_point() {
    for (x, y) in [(0, 0), (1920, 1080), (-12, 34), (i32::MIN, i32::MAX)] {
        let (wparam, lparam) = pack_point(x, y);
        assert_eq!(unpack_point(wparam, lparam), (x, y));
    }

    let mut calls = Vec::new();
    post_menu_candidate(0x1234, POINT { x: -12, y: 34 }, |hwnd, msg, x, y| {
        calls.push((hwnd, msg, unpack_point(x, y)));
    });
    assert_eq!(
        calls,
        vec![(0x1234 as super::HWND, WM_APP_MENU_CANDIDATE, (-12, 34))]
    );
    assert_ne!(WM_APP_MENU_CANDIDATE, 0x8001); // distinct from retired MENU_DONE
    assert_ne!(WM_APP_MENU_CANDIDATE, 0x8002); // distinct from dock WM_APP_ICONS

    calls.clear();
    post_menu_candidate(0, POINT { x: 5, y: 6 }, |hwnd, msg, x, y| {
        calls.push((hwnd, msg, unpack_point(x, y)));
    });
    assert_eq!(calls, [] as [(*mut std::ffi::c_void, u32, (i32, i32)); 0]);
}

#[test]
fn native_menu_class_check_keeps_hash_32768_discrimination() {
    let menu: Vec<u16> = "#32768".encode_utf16().collect();
    let menu_variant: Vec<u16> = "#32768-NativeMenu".encode_utf16().collect();
    let tray: Vec<u16> = "Shell_TrayWnd".encode_utf16().collect();
    let flyout: Vec<u16> = "OpenTaskBarFlyout".encode_utf16().collect();
    assert!(is_native_menu_class(&menu));
    assert!(is_native_menu_class(&menu_variant));
    assert!(!is_native_menu_class(&tray));
    assert!(!is_native_menu_class(&flyout));
    assert!(!is_native_menu_class(&[]));
}

#[test]
fn menu_class_probe_expires_after_one_animation_frame() {
    let point = POINT { x: 42, y: 84 };
    let now = std::time::Instant::now();
    let fresh = MenuClassProbe {
        point,
        is_menu: true,
        at: Some(now),
    };
    assert!(fresh.is_fresh(point, now + MENU_CLASS_CACHE_TTL / 2));
    assert!(!fresh.is_fresh(point, now + MENU_CLASS_CACHE_TTL * 2));
    assert!(!fresh.is_fresh(POINT { x: 43, y: 84 }, now + MENU_CLASS_CACHE_TTL / 2));
    assert!(!MenuClassProbe::empty().is_fresh(point, now));
    MENU_CLASS_PROBE.with(|cell| *cell.borrow_mut() = fresh);
    assert!(MENU_CLASS_PROBE.with(|cell| {
        cell.borrow()
            .is_fresh(point, now + MENU_CLASS_CACHE_TTL / 2)
    }));
}

#[test]
fn hover_safe_zone_covers_flyout_anchor_and_corridor() {
    let flyout = RECT {
        left: 400,
        top: 600,
        right: 700,
        bottom: 920,
    };
    let anchor = RECT {
        left: 500,
        top: 940,
        right: 600,
        bottom: 990,
    };
    // Inside flyout, inside anchor, and in the vertical corridor between them.
    assert!(super::point_in_hover_safe_zone(
        POINT { x: 550, y: 750 },
        flyout,
        anchor,
        8
    ));
    assert!(super::point_in_hover_safe_zone(
        POINT { x: 550, y: 960 },
        flyout,
        anchor,
        8
    ));
    assert!(super::point_in_hover_safe_zone(
        POINT { x: 550, y: 930 },
        flyout,
        anchor,
        8
    ));
    // Clearly outside triggers hover-leave dismissal.
    assert!(!super::point_in_hover_safe_zone(
        POINT { x: 100, y: 500 },
        flyout,
        anchor,
        8
    ));
}

#[test]
fn wm_close_commits_and_begins_close_but_is_not_double_applied() {
    assert_eq!(wm_close_action(WM_CLOSE, false), WmCloseAction::BeginClose);
    assert_eq!(wm_close_action(WM_CLOSE, true), WmCloseAction::Ignore);
    assert_eq!(wm_close_action(WM_PAINT, false), WmCloseAction::Ignore);
    assert_eq!(wm_close_action(WM_KEYDOWN, false), WmCloseAction::Ignore);
}

#[test]
fn suppression_window_is_350ms_and_one_shot_per_target() {
    let now = Instant::now();
    assert!(suppression_window_hit(
        Some(now - REOPEN_SUPPRESSION_WINDOW / 2),
        now
    ));
    assert!(!suppression_window_hit(
        Some(now - REOPEN_SUPPRESSION_WINDOW - Duration::from_millis(1)),
        now
    ));
    assert!(!suppression_window_hit(None, now));

    let a = "sweep-flyout-suppress-a";
    let b = "sweep-flyout-suppress-b";
    assert!(!should_suppress_reopen(a));
    record_closed(a);
    assert!(
        should_suppress_reopen(a),
        "first close suppresses same target"
    );
    assert!(!should_suppress_reopen(a), "entry is consumed exactly once");
    assert!(!should_suppress_reopen(b), "other target is unaffected");
    record_closed(b);
    assert!(should_suppress_reopen(b));
    assert!(!should_suppress_reopen(a));
}

#[test]
fn external_menu_holds_flyout_open_until_it_closes() {
    assert!(stays_open_for_external_menu(true, false));
    assert!(stays_open_for_external_menu(true, true));
    assert!(stays_open_for_external_menu(false, true));
    assert!(!stays_open_for_external_menu(false, false));
}

#[test]
fn stack_flyout_allows_outside_dismiss_and_suppresses_immediate_reopen() {
    let stack_opts = FlyoutOptions::stack();
    assert!(!stack_opts.stays_open);
    assert!(!stays_open_for_external_menu(false, stack_opts.stays_open));

    let tag = "stack-toggle-close-test";
    assert!(!should_suppress_reopen(tag));
    record_closed(tag);
    assert!(
        should_suppress_reopen(tag),
        "closing a stack flyout must immediately suppress reopen for the same tag"
    );
    assert!(!should_suppress_reopen(tag));
}

#[test]
fn redesigned_flyout_blocks_layout_without_truncation() {
    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed("Redesign"),
        subtitle: Some("Sub".to_owned()),
        width_dips: 332.0,
        blocks: vec![
            FlyoutBlock::HeroHeader {
                glyph: 0xE706,
                glyph_color: (0xfb, 0xbf, 0x24),
                title: std::borrow::Cow::Borrowed("Istanbul"),
                subtitle: Some("Clear".to_owned()),
                right_value: Some("21°C".to_owned()),
            },
            FlyoutBlock::IconToggleGrid(vec![
                (1, 0xE701, "Wi-Fi".to_owned(), "On".to_owned(), true),
                (2, 0xE702, "Bluetooth".to_owned(), "Off".to_owned(), false),
            ]),
            FlyoutBlock::GlyphStatRow {
                glyph: 0xE753,
                glyph_color: (0xa2, 0xc0, 0xff),
                icon: None,
                label: "Tomorrow".to_owned(),
                detail: Some("Cloudy".to_owned()),
                value: "18° / 11°".to_owned(),
            },
            FlyoutBlock::GlyphActionRow {
                id: 50,
                glyph: 0xE8B7,
                glyph_color: (0xfb, 0xbf, 0x24),
                title: "Downloads".to_owned(),
                subtitle: Some("C:\\Users\\Downloads".to_owned()),
                badge: None,
            },
            FlyoutBlock::IconBar {
                buttons: (100..108)
                    .map(|id| (id, format!("Btn {id}"), 0xE713, false))
                    .collect(),
                columns: 4,
            },
        ],
    };
    let (top, height, targets) = layout_flyout(&spec, 332, 1.0);
    assert!(top > 0 && height > 200);
    // All 8 IconBar buttons must have hit targets across 2 rows of 4 (zero truncation).
    for id in 100..108 {
        assert!(
            targets.iter().any(|t| t.id == id),
            "missing IconBar target {id}"
        );
    }
    assert!(targets.iter().any(|t| t.id == 1));
    assert!(targets.iter().any(|t| t.id == 2));
    assert!(targets.iter().any(|t| t.id == 50));
    assert_eq!(super::is_single_pua_glyph("\u{E7F5}"), Some('\u{E7F5}'));
    assert_eq!(super::is_single_pua_glyph("TR"), None);
}

#[test]
fn live_timer_is_separate_from_animation_and_dismiss() {
    assert_ne!(super::TIMER_LIVE, super::TIMER_ANIM);
    assert_ne!(super::TIMER_LIVE, super::TIMER_DISMISS);
    assert_eq!(super::LIVE_TICK_MS, 1000);
    // A live flyout ticks; a plain flyout and a closing flyout never do.
    assert!(live_tick_allowed(false, true));
    assert!(!live_tick_allowed(true, true));
    assert!(!live_tick_allowed(false, false));
    for tag in [
        "clock",
        "stats",
        "focus",
        "battery",
        "stopwatch",
        "countdown",
        "netspeed",
        "media",
    ] {
        assert!(live_tick_tag(tag), "{tag} must tick");
    }
    // Audio/quick-settings callbacks close on unknown events: ticking
    // them would dismiss the flyout after one second.
    for tag in ["audio", "quicksettings", "bluetoothbattery", "tray"] {
        assert!(!live_tick_tag(tag), "{tag} must not tick");
    }

    // Behavioural check of the exact path the timer drives: an Update
    // outcome produces a new spec, Close produces none.
    let base = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed("clock"),
        subtitle: None,
        width_dips: 300.0,
        blocks: Vec::new(),
    };
    let rebuilt = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed("clock"),
        subtitle: None,
        width_dips: 300.0,
        blocks: vec![FlyoutBlock::Hero {
            value: "12:00".to_owned(),
            caption: None,
            centered: false,
            large: false,
            right_meta: None,
        }],
    };
    let outcome = resolve_live_outcome(&base, LiveOutcome::Update(rebuilt), true);
    assert!(
        outcome.is_some_and(|spec| matches!(spec.blocks.first(), Some(FlyoutBlock::Hero { .. })))
    );
    assert!(resolve_live_outcome(&base, LiveOutcome::Close, true).is_none());
    assert!(resolve_live_outcome(&base, LiveOutcome::CloseImmediately, false).is_none());
    assert!(
        resolve_live_outcome(&base, LiveOutcome::KeepOpen, false).is_some_and(|spec| spec == base)
    );
}

#[test]
fn live_update_event_rebuilds_the_widget_spec() {
    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed("clock"),
        subtitle: None,
        width_dips: 300.0,
        blocks: vec![FlyoutBlock::Hero {
            value: "12:34:56".to_owned(),
            caption: None,
            centered: false,
            large: false,
            right_meta: None,
        }],
    };
    let next = spec.clone();
    let respond = |event: LiveEvent| match event {
        LiveEvent::Update => LiveOutcome::Update(next.clone()),
        _ => LiveOutcome::Close,
    };
    match respond(LiveEvent::Update) {
        LiveOutcome::Update(rebuilt) => assert_eq!(rebuilt.title, "clock"),
        LiveOutcome::KeepOpen
        | LiveOutcome::Close
        | LiveOutcome::CloseImmediately
        | LiveOutcome::Unchanged => {
            panic!("live tick must request a spec update")
        }
    }
}

fn calendar(year: i32, month: u32, selected: Option<(i32, u32, u32)>) -> FlyoutBlock {
    FlyoutBlock::CalendarGrid {
        year,
        month,
        weeks: super::CalendarWeeks::for_month(year, month, super::telemetry::first_day_of_week()),
        today: (2026, 11, 27),
        selected,
        view: super::CalendarView::Days,
        prev_year_id: 1,
        prev_month_id: 2,
        title_id: 3,
        next_month_id: 4,
        next_year_id: 5,
        day_id_base: 100,
        marked_cells: 0,
        note_cells: 0,
        ics_cells: 0,
        labels: Vec::new(),
    }
}

#[test]
fn both_calendar_lines_hit_the_same_date_at_fractional_and_high_dpi() {
    for (year, month) in [(2025, 7), (2026, 3), (2027, 2)] {
        let spec = FlyoutSpec {
            atmosphere: None,
            title: "".into(),
            subtitle: None,
            width_dips: 360.0,
            blocks: vec![
                FlyoutBlock::ClockHero {
                    time_text: String::new(),
                    date_text: String::new(),
                    today_id: 6,
                    today_label: String::new(),
                },
                calendar(year, month, None),
            ],
        };
        let grid = super::telemetry::CalendarGridInfo::new(
            year,
            month,
            super::telemetry::first_day_of_week(),
        );
        for dpi in [1.0_f32, 1.25, 1.5, 2.0] {
            let s = |n: f32| (n * dpi).round() as i32;
            let width = s(spec.width_dips);
            let (top, height, targets) = layout_flyout(&spec, width, dpi);
            let pad = s(super::flyout_pad_dips(&spec));
            let column = (width - 2 * pad) / 7;
            let grid_y = top + s(62.0) + s(16.0) + s(34.0) + s(16.0) + s(32.0);
            let days = super::calendar::DayGrid::for_clock(&spec, top, width, dpi).unwrap();
            assert_eq!(days.bounds.top, grid_y);
            assert!(days.contains(pad, grid_y)); // Gaps are still part of the scroll region.
            assert!(!days.contains(pad, grid_y - 1));
            assert!(!days.contains(pad, days.bounds.bottom));
            assert_eq!(
                targets
                    .iter()
                    .filter(|t| (100..142).contains(&t.id))
                    .count(),
                42
            );
            for cell in 0..42 {
                let target = days.target(cell, 0).unwrap();
                let hit = super::resolve_hit_target(
                    &targets,
                    None,
                    top,
                    height,
                    0,
                    0,
                    (target.rect.left, target.rect.top),
                );
                assert_eq!(hit.map(|h| h.id), Some(100 + cell));
            }
            for offset in [1, days.row_h / 2, days.row_h - 1] {
                for cell in 0..super::CalendarWeeks::CELLS {
                    if let Some(target) = days.target(cell, offset) {
                        for y in [target.rect.top, target.rect.bottom - 1] {
                            let hit = days.hit(target.rect.left, y, offset);
                            assert_eq!(hit.map(|h| h.id), Some(100 + cell));
                        }
                    }
                }
                let x = pad + column / 2;
                assert_eq!(
                    days.hit(x, days.bounds.bottom - offset, offset).unwrap().id,
                    142
                );
                assert!(days.hit(x, days.bounds.bottom, offset).is_none());
            }
            for day in 1..=grid.days_in_month {
                let cell = grid.leading_blanks + day - 1;
                let x = pad + (cell % 7) as i32 * column + column / 2;
                let y = grid_y + (cell / 7) as i32 * s(40.0);
                for centre in [10.5, 26.5] {
                    let hit = super::resolve_hit_target(
                        &targets,
                        None,
                        top,
                        height,
                        0,
                        0,
                        (x, y + s(centre)),
                    );
                    assert_eq!(
                        hit.map(|h| h.id),
                        Some(100 + cell),
                        "{year}-{month}-{day} at {dpi}"
                    );
                }
            }
        }
    }
}

#[test]
fn calendar_weeks_are_contiguous_for_all_week_starts_and_stop_at_both_limits() {
    use super::CalendarWeeks;
    for first in 0..7 {
        let start = CalendarWeeks::for_month(1970, 1, first);
        let end = CalendarWeeks::for_month(2100, 12, first);
        assert_eq!(start.shifted(i32::MIN), start);
        assert_eq!(end.shifted(i32::MAX), end);
        let mut cursor = start;
        let mut seen = 0;
        loop {
            assert_eq!(cursor.first_weekday(), first);
            for cell in 0..7 {
                if let Some((y, m, d)) = cursor.date(cell) {
                    assert_eq!(
                        opentaskbar_core::days_from_civil(y.into(), m.into(), d.into()),
                        seen
                    );
                    seen += 1;
                }
            }
            if cursor == end {
                break;
            }
            let next = cursor.shifted(1);
            assert_ne!(next, cursor);
            assert_eq!(next.shifted(-1), cursor);
            assert_eq!(cursor.date(42), next.date(35));
            cursor = next;
        }
        for cell in 7..42 {
            if let Some((y, m, d)) = end.date(cell) {
                assert_eq!(
                    opentaskbar_core::days_from_civil(y.into(), m.into(), d.into()),
                    seen
                );
                seen += 1;
            }
        }
        assert_eq!(seen, 47_847);
        assert_eq!(end.date(42), None);
        for y in [1970, 2024, 2026, 2027, 2100] {
            for m in 1..=12 {
                assert_eq!(CalendarWeeks::for_month(y, m, first).month(), (y, m));
            }
        }
    }
}

#[test]
fn calendar_wheel_handles_small_deltas_reversals_bursts_and_disabled_motion() {
    use super::calendar::{CalendarScroll, DayGrid};
    let start = super::CalendarWeeks::for_month(2026, 12, 1);
    let mut grid = DayGrid::new(start, 100, 0, 0, 420, 1.25);
    assert_eq!(start.shifted(1).nearest(24, grid.row_h).month(), (2026, 12));
    assert_eq!(start.shifted(1).nearest(25, grid.row_h).month(), (2027, 1));
    let mut scroll = CalendarScroll::default();
    for _ in 0..3 {
        scroll.wheel(grid.weeks, -30);
        assert!(!scroll.moving());
    }
    scroll.wheel(grid.weeks, -30);
    assert!(scroll.moving());
    grid.weeks = scroll.step(grid, Some(0.016));
    assert!(scroll.offset() > 0 && scroll.offset() < grid.row_h);
    scroll.wheel(grid.weeks, -360);
    grid.weeks = scroll.step(grid, Some(0.032));
    scroll.wheel(grid.weeks, 240);
    for _ in 0..80 {
        if !scroll.moving() {
            break;
        }
        grid.weeks = scroll.step(grid, Some(0.016));
        assert!((0..grid.row_h).contains(&scroll.offset()));
    }
    assert!(!scroll.moving());
    assert_eq!(scroll.offset(), 0);
    assert_eq!(grid.weeks, start.shifted(2));
    assert_eq!(grid.weeks.month(), (2027, 1));
    assert_eq!(grid.weeks.date(17), Some((2026, 12, 31)));
    assert_eq!(grid.weeks.date(18), Some((2027, 1, 1)));
    scroll.wheel(grid.weeks, 240);
    assert_eq!(scroll.step(grid, None), start);
    assert!(!scroll.moving());
    grid.weeks = start.shifted(i32::MIN);
    scroll.wheel(grid.weeks, 120);
    assert!(!scroll.moving());
    scroll.wheel(grid.weeks, -120);
    assert_eq!(scroll.step(grid, None), grid.weeks.shifted(1));
}

#[test]
fn calendar_moving_rows_track_the_same_day_in_both_directions() {
    use super::calendar::{CalendarScroll, DayGrid};
    let start = super::CalendarWeeks::for_month(2026, 12, 1);
    for dpi in [1.0_f32, 1.25, 1.5, 2.0] {
        for direction in [-1, 1] {
            let mut grid = DayGrid::new(start, 100, 20, 150, (320.0 * dpi) as i32, dpi);
            let mut scroll = CalendarScroll::default();
            scroll.wheel(start, -120 * direction);
            let mut last = 0;
            for _ in 0..60 {
                grid.weeks = scroll.step(grid, Some(0.016));
                let offset = scroll.offset();
                assert!((0..grid.row_h).contains(&offset));
                // The same day starts at the beginning of the third week.
                let cell = if grid.weeks == start {
                    14
                } else {
                    14 - direction * 7
                };
                let hit = grid.target(cell as u32, offset).unwrap();
                let moved = grid.bounds.top + 2 * grid.row_h - hit.rect.top;
                assert!(moved * direction >= last * direction);
                assert!((moved - last).abs() <= grid.row_h / 2);
                assert_eq!(grid.weeks.date(hit.id - 100), start.date(14));
                last = moved;
                if !scroll.moving() {
                    break;
                }
            }
            assert_eq!(last, grid.row_h * direction);
            assert_eq!(grid.weeks, start.shifted(direction));
            assert_eq!(scroll.offset(), 0);
        }
    }
}

#[test]
fn calendar_touch_pan_tracks_the_finger_then_snaps_and_clamps() {
    use super::calendar::{CalendarScroll, DayGrid};
    let start = super::CalendarWeeks::for_month(2026, 12, 1);
    let mut grid = DayGrid::new(start, 100, 20, 150, 420, 1.25);
    let mut scroll = CalendarScroll::default();
    scroll.touch_y = Some(160.0);
    grid.weeks = scroll.pan(grid, -64.0);
    assert_eq!(grid.weeks, start.shifted(1));
    assert_eq!(scroll.offset(), 30);
    assert!(!scroll.moving());
    scroll.touch_y = None;
    assert!(scroll.moving());
    grid.weeks = scroll.step(grid, None);
    assert_eq!(grid.weeks, start.shifted(2));
    grid.weeks = scroll.pan(grid, 76.0);
    assert_eq!(scroll.offset(), 5);
    assert_eq!(scroll.step(grid, None), start);
    for direction in [-1, 1] {
        grid.weeks = start.shifted(direction * 10_000);
        assert_eq!(scroll.pan(grid, -45.0 * direction as f32), grid.weeks);
        assert_eq!(scroll.offset(), 0);
    }
}

#[test]
fn live_tick_keeps_the_navigated_calendar_month() {
    let mut current = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 316.0,
        blocks: vec![calendar(2025, 3, Some((2025, 3, 14)))],
    };
    let scrolled = super::CalendarWeeks::for_month(2025, 3, 1).shifted(1);
    if let FlyoutBlock::CalendarGrid {
        weeks,
        note_cells,
        marked_cells,
        ..
    } = &mut current.blocks[0]
    {
        *weeks = scrolled;
        *note_cells = 1 << 42;
        *marked_cells = 1 << 2;
    }
    let mut next = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 316.0,
        blocks: vec![calendar(2026, 11, None)],
    };
    preserve_calendar_navigation(&current, &mut next);
    let FlyoutBlock::CalendarGrid {
        year,
        month,
        weeks,
        note_cells,
        marked_cells,
        selected,
        ..
    } = &next.blocks[0]
    else {
        panic!("calendar block missing");
    };
    assert_eq!((*year, *month, *selected), (2025, 3, Some((2025, 3, 14))));
    assert_eq!(*weeks, scrolled);
    assert_eq!((*note_cells, *marked_cells), (1 << 42, 1 << 2));
}

#[test]
fn calendar_headers_and_leading_blanks_follow_the_culture() {
    assert_eq!(calendar_weekday_order(0), [0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(calendar_weekday_order(1), [1, 2, 3, 4, 5, 6, 0]);
    assert_eq!(calendar_weekday_order(6), [6, 0, 1, 2, 3, 4, 5]);
    // 2024-01-01 was a Monday (.NET index 1).
    assert_eq!(calendar_leading_blanks(1, 1), 0);
    assert_eq!(calendar_leading_blanks(0, 1), 1);
    assert_eq!(calendar_leading_blanks(6, 1), 2);
    assert_ne!(weekday_short_label(1), "");
    assert!(weekday_short_label(1).chars().count() <= 3);

    // The culture setting actually reaches the header order and labels.
    let first = super::telemetry::first_day_of_week();
    assert!(first < 7);
    let order = calendar_weekday_order(first);
    assert_eq!(order[0], first);
    assert_eq!(order[6], (first + 6) % 7);
    let expected = super::telemetry::weekday_short_name(first);
    assert_eq!(weekday_short_label(first), expected);
}

#[test]
fn turkish_weekday_short_labels_are_distinct() {
    let labels: Vec<String> = (0..7)
        .map(|day| super::weekday_short_label_for_lang(day, "tr-TR"))
        .collect();
    assert_eq!(labels, ["Paz", "Pzt", "Sal", "Çar", "Per", "Cum", "Cmt"]);
    let unique: std::collections::HashSet<&str> = labels.iter().map(String::as_str).collect();
    assert_eq!(unique.len(), 7);
}

#[test]
fn viewport_culling_skips_offscreen_rows_and_keeps_visible_rows() {
    // Clip viewport spans [100, 300).
    let (clip_top, clip_bottom) = (100, 300);
    // Completely above viewport (including exact touch at bottom == clip_top).
    assert!(!super::block_intersects_viewport(
        0,
        60,
        clip_top,
        clip_bottom
    ));
    assert!(!super::block_intersects_viewport(
        60,
        100,
        clip_top,
        clip_bottom
    ));
    // Completely below viewport (including exact touch at top == clip_bottom).
    assert!(!super::block_intersects_viewport(
        300,
        340,
        clip_top,
        clip_bottom
    ));
    assert!(!super::block_intersects_viewport(
        350,
        400,
        clip_top,
        clip_bottom
    ));
    // Partially overlapping top, fully inside, and partially overlapping bottom.
    assert!(super::block_intersects_viewport(
        80,
        110,
        clip_top,
        clip_bottom
    ));
    assert!(super::block_intersects_viewport(
        120,
        160,
        clip_top,
        clip_bottom
    ));
    assert!(super::block_intersects_viewport(
        280,
        320,
        clip_top,
        clip_bottom
    ));
    // Spanning the entire viewport.
    assert!(super::block_intersects_viewport(
        50,
        350,
        clip_top,
        clip_bottom
    ));

    // Verify `block_height_px` stays in exact lockstep with `layout_flyout` across a
    // 40-row scrollable folder stack and that culling skips offscreen rows cleanly.
    let blocks: Vec<FlyoutBlock> = (0..40u32)
        .map(|i| FlyoutBlock::ActionRow {
            id: 100 + i,
            title: format!("Item {i}"),
            subtitle: (i < 5).then(|| "Folder".to_owned()),
            badge: None,
            icon: None,
            destructive: false,
        })
        .collect();
    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed("Downloads"),
        subtitle: Some(r"C:\Users\Me\Downloads".to_owned()),
        width_dips: 320.0,
        blocks,
    };
    let (content_top, content_h, _) = layout_flyout(&spec, 320, 1.0);
    let summed_h: i32 = spec
        .blocks
        .iter()
        .map(|b| super::block_height_px(b, 1.0))
        .sum();
    assert_eq!(summed_h, content_h);

    let viewport_h = 300;
    let scroll_y = 400;
    let mut y = content_top - scroll_y;
    let mut visible = 0usize;
    for block in &spec.blocks {
        let h = super::block_height_px(block, 1.0);
        if super::block_intersects_viewport(y, y + h, content_top, content_top + viewport_h) {
            visible += 1;
        }
        y += h;
    }
    assert!(
        visible > 0 && visible < 12,
        "expected ~8-10 visible rows, got {visible}"
    );
}

#[test]
fn toggle_grid_layout_drops_to_single_column_on_narrow_flyouts() {
    for content_w in [120, 148, 160, 167] {
        let (cols, tw) = super::toggle_grid_layout(content_w, 8, 80);
        assert_eq!(cols, 1, "content_w={content_w}");
        assert_eq!(tw, content_w);
    }
    for content_w in [168, 208, 348] {
        let (cols, tw) = super::toggle_grid_layout(content_w, 8, 80);
        assert_eq!(cols, 2, "content_w={content_w}");
        assert!(tw * 2 + 8 <= content_w);
    }
}

#[test]
fn action_row_badge_width_fits_localized_labels_and_clamps() {
    let content_wf = 288.0;
    let dpi = 1.0;
    let short = super::action_row_badge_width("2", content_wf, dpi);
    assert!(
        (short - 52.0).abs() < 0.01,
        "short badges clamp to minimum 52 DIP, got {short}"
    );

    let tr = super::action_row_badge_width("2 uygulama", content_wf, dpi);
    assert!(
        tr >= 68.0 && tr <= content_wf * 0.44,
        "Turkish badge must fit without ellipsis within 44% cap, got {tr}"
    );

    let fr = super::action_row_badge_width("2 applications", content_wf, dpi);
    assert!(
        fr > tr && fr <= content_wf * 0.44,
        "French badge must grow beyond Turkish width and stay within 44% cap, got {fr}"
    );

    let huge = super::action_row_badge_width(
        "999 localized background applications running",
        content_wf,
        dpi,
    );
    assert!(
        (huge - content_wf * 0.44).abs() < 0.01,
        "oversized badge must clamp to 44% of content width, got {huge}"
    );
}

// --- BUG-04: shared thumb geometry, animated hover, pointer-owned ratio ---

#[test]
fn thumb_geometry_matches_fill_and_clamps_at_both_ends() {
    use super::{hover_radius_px, slider_ratio_at, thumb_geometry, thumb_radius_px};
    let dpi = 1.5_f32;
    let width = 300.0_f32;
    let radius = thumb_radius_px(1.0, dpi);
    let left = thumb_geometry(0.0, width, radius);
    assert!(
        (left.center - radius).abs() < 1e-6,
        "left end inset by radius"
    );
    let right = thumb_geometry(1.0, width, radius);
    assert!((right.center - (width - radius)).abs() < 1e-6);
    let mid = thumb_geometry(0.5, width, radius);
    assert!(
        (mid.center - width * 0.5).abs() < 1e-6,
        "midpoint is the fill edge"
    );
    // Out-of-range ratios clamp to the ends instead of leaving the track.
    assert_eq!(thumb_geometry(2.0, width, radius).center, right.center);
    assert_eq!(thumb_geometry(-1.0, width, radius).center, left.center);
    // Degenerate tracks collapse to the midpoint with a bounded radius.
    let tiny = thumb_geometry(0.3, 4.0, radius);
    assert!((tiny.center - 2.0).abs() < 1e-6);
    assert!(tiny.radius <= 2.0);
    // Hit-testing is the inverse of the paint geometry (same inset).
    assert_eq!(slider_ratio_at(left.center, width, radius), 0.0);
    assert_eq!(slider_ratio_at(right.center, width, radius), 1.0);
    assert!((slider_ratio_at(mid.center, width, radius) - 0.5).abs() < 1e-6);
    assert_eq!(hover_radius_px(dpi), root_radius(dpi));
}

fn root_radius(dpi: f32) -> f32 {
    super::thumb_radius_px(0.0, dpi)
}

#[test]
fn hover_progress_interpolates_monotonically_and_stays_bounded() {
    use super::hover_progress;
    // Growing from rest: monotonic, bounded, and exactly 1 after HOVER_MS.
    let mut previous = 0.0_f32;
    for step in 0..=12 {
        let t = hover_progress(true, 0.0, step as f32 * 10.0, 120);
        assert!(t >= previous - 1e-6 && (0.0..=1.0).contains(&t));
        previous = t;
    }
    assert_eq!(previous, 1.0);
    // Shrinking continues from a mid value and settles at 0.
    assert!((hover_progress(false, 0.5, 60.0, 120) - 0.0).abs() < 1e-6);
    assert!((hover_progress(false, 0.5, 30.0, 120) - 0.25).abs() < 1e-6);
    // Reduced motion collapses instantly.
    assert_eq!(hover_progress(true, 0.0, 0.0, 0), 1.0);
    assert_eq!(hover_progress(false, 0.9, 1.0, 0), 0.0);
    // Non-finite easing input settles on the target instead of producing NaN.
    assert_eq!(hover_progress(true, f32::NAN, f32::NAN, 120), 1.0);
    assert_eq!(hover_progress(false, f32::NAN, f32::NAN, 120), 0.0);
}

#[test]
fn seek_drag_uses_start_and_end_events_for_the_media_timeline() {
    // The widget owns the position between SeekStart and SeekEnd; the drag ratio feeds the
    // same clamped seek target the provider receives on release.
    let start = LiveEvent::SeekStart { id: 50, ratio: 0.2 };
    let release = LiveEvent::SeekEnd {
        id: 50,
        ratio: Some(1.4),
    };
    match (start, release) {
        (LiveEvent::SeekStart { id: a, ratio }, LiveEvent::SeekEnd { id: b, ratio: end }) => {
            assert_eq!((a, b), (50, 50));
            let end = end.expect("a button-up always carries the release ratio");
            assert!(ratio.is_finite() && end.is_finite());
            let target = opentaskbar_widgets::media_ext::seek_position_secs(end, 200.0);
            assert!((target - 200.0).abs() < 1e-6, "release clamps to the end");
        }
        _ => panic!("unexpected events"),
    }
}

#[test]
fn wheel_stepping_clamps_and_ignores_no_op_moves() {
    use super::wheel_next_ratio;

    let up = wheel_next_ratio(0.37, 0.01, 120).expect("one detent up");
    assert!((up - 0.38).abs() < 1e-4);
    let down = wheel_next_ratio(0.37, 0.01, -240).expect("two detents down");
    assert!((down - 0.35).abs() < 1e-4);
    // Clamped at the ends, and no event when the value cannot move.
    assert_eq!(wheel_next_ratio(0.995, 0.01, 120), Some(1.0));
    assert_eq!(wheel_next_ratio(1.0, 0.01, 120), None);
    assert_eq!(wheel_next_ratio(0.0, 0.01, -120), None);
    assert_eq!(wheel_next_ratio(f32::NAN, 0.01, 120), None);
    assert_eq!(
        FlyoutOptions::default()
            .with_wheel_slider(10, 0.01)
            .wheel_slider,
        Some((10, 0.01))
    );
    assert_eq!(FlyoutOptions::default().wheel_slider, None);
    assert_eq!(
        FlyoutOptions::default()
            .with_wheel_any_slider(0.05)
            .wheel_any_slider_step,
        Some(0.05)
    );
    assert_eq!(FlyoutOptions::default().wheel_any_slider_step, None);
}

#[test]
fn brightness_slider_layout_keyboard_and_wheel_dispatch() {
    use super::{
        KeyboardTargetAction, block_height_px_for_width, brightness_slider_height_px,
        keyboard_target_action, layout_flyout, wheel_slider_dispatch,
    };

    let dpi = 1.25_f32;
    let supported_block = FlyoutBlock::BrightnessSlider {
        slider_id: 100,
        name: "Built-in Display".to_owned(),
        badge: Some("Primary".to_owned()),
        value_text: "60%".to_owned(),
        ratio: 0.6,
        is_internal: true,
        supported: true,
        unavailable_hint: None,
    };
    let unsupported_block = FlyoutBlock::BrightnessSlider {
        slider_id: 101,
        name: "External HDMI".to_owned(),
        badge: None,
        value_text: "—".to_owned(),
        ratio: 0.0,
        is_internal: false,
        supported: false,
        unavailable_hint: Some("DDC/CI unavailable".to_owned()),
    };

    // Height parity between block_height_px_for_width and brightness_slider_height_px
    assert_eq!(
        block_height_px_for_width(&supported_block, dpi, 320),
        brightness_slider_height_px(true, dpi)
    );
    assert_eq!(
        block_height_px_for_width(&unsupported_block, dpi, 320),
        brightness_slider_height_px(false, dpi)
    );
    assert!(brightness_slider_height_px(true, dpi) > brightness_slider_height_px(false, dpi));

    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed("Display brightness"),
        subtitle: None,
        width_dips: 320.0,
        blocks: vec![supported_block, unsupported_block],
    };
    let (_, _, targets) = layout_flyout(&spec, (320.0 * dpi).round() as i32, dpi);
    // Only the supported card registers a slider HitTarget; unsupported is non-interactive
    assert_eq!(targets.len(), 1);
    assert!(targets[0].is_slider);
    assert_eq!(targets[0].id, 100);

    // Keyboard Right arrow steps supported BrightnessSlider ratio by +0.05
    match keyboard_target_action(targets[0], super::VK_RIGHT, &spec, true) {
        Some(KeyboardTargetAction::Adjust {
            id: 100,
            ratio,
            seek: false,
        }) => assert!((ratio - 0.65).abs() < 1e-6, "expected ~0.65, got {ratio}"),
        other => panic!("unexpected keyboard action: {other:?}"),
    }

    // wheel_any_slider_step dispatches any hovered slider id
    assert_eq!(
        wheel_slider_dispatch(Some(targets[0]), None, Some(0.05)),
        Some((100, 0.05))
    );
    assert_eq!(wheel_slider_dispatch(None, None, Some(0.05)), None);
}

#[test]
fn slider_release_sends_only_a_sample_the_slider_does_not_show_yet() {
    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 320.0,
        blocks: vec![FlyoutBlock::BrightnessSlider {
            slider_id: 100,
            name: "Display".to_owned(),
            badge: None,
            value_text: "60%".to_owned(),
            ratio: 0.6,
            is_internal: false,
            supported: true,
            unavailable_hint: None,
        }],
    };
    assert!(matches!(
        super::release_sample(&spec, 100, 0.72),
        Some(super::LiveEvent::Slider { id: 100, ratio }) if (ratio - 0.72).abs() < 1e-6
    ));
    assert!(super::release_sample(&spec, 100, 0.601).is_none());
    assert!(super::release_sample(&spec, 7, 0.9).is_none());
}

#[test]
fn flyout_width_keeps_requested_440_and_small_widths_within_work_area() {
    use super::resolve_flyout_width_px;
    // A 440 DIP request is honored when the work area is wide enough, at any DPI.
    assert_eq!(resolve_flyout_width_px(440.0, 4000, 1.0), 440);
    assert_eq!(resolve_flyout_width_px(440.0, 4000, 1.5), 660);
    // Small flyouts are never enlarged.
    assert_eq!(resolve_flyout_width_px(280.0, 4000, 1.0), 280);
    // The monitor work area is the only reason to shrink below the request.
    assert_eq!(resolve_flyout_width_px(440.0, 400, 1.0), 400);
    // Invalid input degrades to the minimum instead of a zero or NaN width.
    assert_eq!(resolve_flyout_width_px(f32::NAN, 4000, 1.0), 240);
}

#[test]
fn app_row_targets_reserve_only_present_actions_and_stay_disjoint() {
    use super::app_row_targets_for;
    let full = app_row_targets_for(10, 410, 0, 1.0, true, true);
    let pin_only = app_row_targets_for(10, 410, 0, 1.0, false, false);
    // Without stop/close the main target grows by 70 DIP and the pin sits at the edge.
    assert_eq!(pin_only[1].right, 410);
    assert_eq!(pin_only[0].right - full[0].right, 70);
    assert_eq!(pin_only[2].right - pin_only[2].left, 0);
    for rects in [full, pin_only] {
        assert!(rects[0].right <= rects[1].left);
    }
}

#[test]
fn shared_bar_widths_never_overflow_content_width() {
    use super::{button_bar_item_width, icon_bar_item_width};
    for content_w in [60, 120, 300] {
        let bw = button_bar_item_width(content_w, 5, 6);
        assert!(bw * 5 + 6 * 4 <= content_w);
        let iw = icon_bar_item_width(content_w, 4, 6);
        assert!(iw >= 1);
        assert!(iw * 4 + 6 * 3 <= content_w);
    }
    assert_eq!(button_bar_item_width(306, 3, 6), 98);
}

#[test]
fn single_series_chart_reclaims_the_legend_band() {
    use super::chart_height_px;
    assert!(chart_height_px(1, 1.0) < chart_height_px(2, 1.0));
}

#[test]
fn check_rows_get_a_tick_target_and_a_draggable_row_target() {
    let row = |n: u32| FlyoutBlock::CheckRow {
        id: 200 + n,
        check_id: 300 + n,
        delete_id: 400 + n,
        group: 1,
        text: format!("item {n}"),
        done: n == 0,
        active: false,
    };
    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 300.0,
        blocks: vec![row(0), row(1), row(2)],
    };
    let (_, _, targets) = layout_flyout(&spec, 300, 1.0);
    let ids: Vec<(u32, Option<u32>)> = targets.iter().map(|t| (t.id, t.drag_group)).collect();
    assert_eq!(
        ids,
        [
            (300, None),
            (400, None),
            (200, Some(1)),
            (301, None),
            (401, None),
            (201, Some(1)),
            (302, None),
            (402, None),
            (202, Some(1)),
        ]
    );
    // Row, delete button and tick box sit side by side, left to right.
    assert_eq!(targets[2].rect.right, targets[1].rect.left);
    assert_eq!(targets[1].rect.right, targets[0].rect.left);
    assert_eq!(super::layout::group_rows(&targets, 1).len(), 3);
    assert_eq!(super::layout::group_rows(&targets, 2).len(), 0);
}

#[test]
fn a_dragged_row_lands_past_the_rows_whose_middle_it_crosses() {
    use super::{reorder_drop_index, reorder_line_y};
    // Three 40 px rows, 4 px apart.
    let rows = [(0, 40), (44, 84), (88, 128)];
    // Dragging the first row down.
    assert_eq!(reorder_drop_index(&rows, 0, 10), 0);
    assert_eq!(reorder_drop_index(&rows, 0, 70), 1);
    assert_eq!(reorder_drop_index(&rows, 0, 500), 2);
    // Dragging the last row up.
    assert_eq!(reorder_drop_index(&rows, 2, 100), 2);
    assert_eq!(reorder_drop_index(&rows, 2, 50), 1);
    assert_eq!(reorder_drop_index(&rows, 2, -20), 0);
    // The line sits in the gap the row would drop into.
    assert_eq!(reorder_line_y(&rows, 0, 0, 4), None);
    assert_eq!(reorder_line_y(&rows, 0, 2, 4), Some(130));
    assert_eq!(reorder_line_y(&rows, 2, 0, 4), Some(-2));
    assert_eq!(reorder_line_y(&rows, 2, 1, 4), Some(42));
    assert_eq!(reorder_line_y(&rows, 0, 3, 4), None);
}

#[test]
fn a_long_check_row_grows_so_its_whole_text_shows() {
    use super::layout::check_row_height_px;
    let short = check_row_height_px("milk", 1.0, 268);
    let long = check_row_height_px(
        &"OpenTaskbar'ı geliştir ve sorunlarını çöz, sonra PR aç ".repeat(2),
        1.0,
        268,
    );
    assert_eq!(short, 38);
    assert!(long > short);
}

#[test]
fn image_strip_horizontal_scroll_and_hit_testing_uses_entire_tile() {
    use super::{
        ImageStripItem, image_strip_bounds, image_strip_tile_rects, layout_flyout,
        next_strip_scroll_x, resolve_hit_target,
    };

    let items: Vec<ImageStripItem> = (0..6u32)
        .map(|i| ImageStripItem {
            id: 4_000 + i,
            delete_id: 5_000 + i,
            label: format!("img-{i}"),
            thumbnail: None,
        })
        .collect();
    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed("Clipboard"),
        subtitle: Some("6 items".to_owned()),
        width_dips: 360.0,
        blocks: vec![FlyoutBlock::ImageStrip(items)],
    };
    let dpi = 1.0_f32;
    let width_px = 360;
    let (content_top, content_h, targets) = layout_flyout(&spec, width_px, dpi);
    let bounds = image_strip_bounds(&spec, width_px, dpi);
    assert!(bounds.is_some());
    if let Some((vp, total_w)) = bounds {
        let max_sx = (total_w - (vp.right - vp.left)).max(0);
        assert!(max_sx > 0);
        // Wheel down (negative delta) scrolls right; wheel up clamps at 0.
        let scrolled = next_strip_scroll_x(0, max_sx, -120, 48, false);
        assert_eq!(scrolled, 48);
        assert_eq!(next_strip_scroll_x(0, max_sx, 120, 48, false), 0);
        assert_eq!(next_strip_scroll_x(max_sx, max_sx, -120, 48, false), max_sx);
        // Horizontal wheel positive delta scrolls right.
        assert_eq!(next_strip_scroll_x(0, max_sx, 120, 48, true), 48);

        let (tile0, del0) = image_strip_tile_rects(0, vp.left, vp.top, dpi);
        let hit_del = resolve_hit_target(
            &targets,
            Some(vp),
            content_top,
            content_h,
            0,
            0,
            (del0.left + 2, del0.top + 2),
        );
        assert_eq!(hit_del.map(|t| t.id), Some(4_000));

        let hit_tile = resolve_hit_target(
            &targets,
            Some(vp),
            content_top,
            content_h,
            0,
            0,
            (tile0.left + 4, tile0.bottom - 4),
        );
        assert_eq!(hit_tile.map(|t| t.id), Some(4_000));

        // After scrolling horizontally by one tile pitch, clicking at the strip's left edge hits tile 1.
        let (tile1, _) = image_strip_tile_rects(1, vp.left, vp.top, dpi);
        let pitch = tile1.left - tile0.left;
        let hit_after_scroll = resolve_hit_target(
            &targets,
            Some(vp),
            content_top,
            content_h,
            0,
            pitch,
            (vp.left + 4, tile0.bottom - 4),
        );
        assert_eq!(hit_after_scroll.map(|t| t.id), Some(4_001));
    }
}

#[test]
fn process_table_caps_its_row_window_and_scrolls_internally() {
    use super::{
        PROCESS_TABLE_HEADER_HEIGHT_DIPS, PROCESS_TABLE_MAX_VISIBLE_ROWS,
        PROCESS_TABLE_ROW_HEIGHT_DIPS, ProcessTableRow, ProcessTableSort, next_process_scroll_y,
        process_table_bounds,
    };

    let rows: Vec<ProcessTableRow> = (0..20)
        .map(|i| ProcessTableRow {
            icon: None,
            label: format!("process-{i}"),
            cpu: None,
            gpu: None,
            memory: String::new(),
            share: None,
            fallback_glyph: None,
            col1_color: None,
            col2_color: None,
        })
        .collect();
    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 420.0,
        blocks: vec![FlyoutBlock::ProcessTable {
            name_header_id: 1,
            cpu_header_id: 2,
            gpu_header_id: 3,
            memory_header_id: 4,
            name_header: "Process".to_owned(),
            cpu_header: "CPU".to_owned(),
            gpu_header: None,
            memory_header: "Memory".to_owned(),
            sorted: ProcessTableSort::Memory,
            ascending: false,
            accent: None,
            rows,
        }],
    };
    let dpi = 1.0_f32;
    let width_px = 420;
    let (_, content_h, _) = layout_flyout(&spec, width_px, dpi);
    let visible = PROCESS_TABLE_MAX_VISIBLE_ROWS as i32;
    let row_h = PROCESS_TABLE_ROW_HEIGHT_DIPS as i32;
    // The flyout stays at seven rows even though the table holds twenty.
    assert_eq!(
        content_h,
        (PROCESS_TABLE_HEADER_HEIGHT_DIPS as i32) + row_h * visible - 9
    );

    let bounds = process_table_bounds(&spec, width_px, dpi).expect("table bounds");
    assert_eq!(bounds.visible_h_px, row_h * visible);
    assert_eq!(bounds.content_h_px, row_h * 20);
    let max_s = bounds.max_scroll_px();
    assert_eq!(max_s, row_h * 13);
    // Wheel down (negative delta) scrolls the rows, wheel up clamps at the top.
    assert_eq!(next_process_scroll_y(0, max_s, -120, row_h), row_h);
    assert_eq!(next_process_scroll_y(0, max_s, 120, row_h), 0);
    assert_eq!(next_process_scroll_y(max_s, max_s, -120, row_h), max_s);
    // A table that fits entirely never scrolls.
    assert_eq!(next_process_scroll_y(0, 0, -120, row_h), 0);
}

#[test]
fn button_bar_uses_31_dip_height_and_proportional_single_button_width() {
    use super::layout::{BUTTON_BAR_HEIGHT_DIPS, button_bar_button_width};
    use super::{FLYOUT_PAD_DIPS, FlyoutButton};
    assert!((BUTTON_BAR_HEIGHT_DIPS - 31.0).abs() < 0.01);

    let single_spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 440.0,
        blocks: vec![FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
            1,
            "Refresh".to_owned(),
            true,
        )])],
    };
    let (_, _, single_targets) = layout_flyout(&single_spec, 440, 1.0);
    assert_eq!(single_targets.len(), 1);
    let r = single_targets[0].rect;
    let content_w = 440 - 2 * FLYOUT_PAD_DIPS as i32;
    assert_eq!(r.bottom - r.top, 31);
    assert_eq!(r.right - r.left, 124);
    assert!(r.right - r.left < content_w);

    let long_btn = vec![FlyoutButton::new(
        2,
        "Open repository settings".to_owned(),
        true,
    )];
    let long_w = button_bar_button_width(&long_btn, content_w, 6, 1.0);
    assert!(long_w > 124 && long_w < content_w, "long_w={long_w}");

    let pair_spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 440.0,
        blocks: vec![FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(10, "Open".to_owned(), false),
            FlyoutButton::new(11, "Refresh".to_owned(), true),
        ])],
    };
    let (_, _, pair_targets) = layout_flyout(&pair_spec, 440, 1.0);
    assert_eq!(pair_targets.len(), 2);
    assert_eq!(pair_targets[0].rect.bottom - pair_targets[0].rect.top, 31);
    assert_eq!(pair_targets[1].rect.bottom - pair_targets[1].rect.top, 31);
    assert_eq!(pair_targets[0].rect.right + 6, pair_targets[1].rect.left);
    assert!(pair_targets[1].rect.right <= FLYOUT_PAD_DIPS as i32 + content_w);
}

#[test]
fn quote_row_targets_separate_body_and_pin_hit_rects() {
    use super::layout::{QUOTE_ROW_HEIGHT_DIPS, quote_row_targets};

    for dpi in [1.0_f32, 1.5_f32] {
        let left = (16.0 * dpi).round() as i32;
        let right = (328.0 * dpi).round() as i32;
        let top = (20.0 * dpi).round() as i32;
        let [body, pin] = quote_row_targets(left, right, top, dpi);
        let expected_h = (QUOTE_ROW_HEIGHT_DIPS * dpi).round() as i32;
        assert_eq!(body.bottom - body.top, expected_h);
        assert_eq!(pin.bottom - pin.top, expected_h);
        assert_eq!(body.left, left);
        assert_eq!(pin.right, right);
        assert_eq!(body.right, pin.left);
        assert!(body.right > body.left);
        assert!(pin.right > pin.left);
    }

    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 344.0,
        blocks: vec![FlyoutBlock::QuoteRow {
            id: 100,
            pin_id: 200,
            monogram: "BT".to_owned(),
            color_rgb: 0x00C2_590A,
            name: "Bitcoin".to_owned(),
            ticker: "BTC/USD".to_owned(),
            price: "$92,480".to_owned(),
            change: "+2.31%".to_owned(),
            change_positive: Some(true),
            pinned: true,
            selected: true,
        }],
    };
    let (_, content_h, targets) = layout_flyout(&spec, 344, 1.0);
    assert_eq!(content_h, 44);
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].id, 100);
    assert_eq!(targets[1].id, 200);
    assert_eq!(targets[0].rect.right, targets[1].rect.left);
    assert!(targets[0].rect.left < targets[0].rect.right);
    assert!(targets[1].rect.left < targets[1].rect.right);
}

#[test]
fn open_motion_frame_follows_each_dock_edge_and_snaps_under_reduced_motion() {
    use super::{OPEN_ANIM_MS, flyout_open_motion_frame};

    // t = 0 starts offset toward the source edge with 0 opacity.
    assert_eq!(
        flyout_open_motion_frame(FlyoutEdge::Bottom, 0.0, 10, true),
        (0.0, 0, 10)
    );
    assert_eq!(
        flyout_open_motion_frame(FlyoutEdge::Top, 0.0, 10, true),
        (0.0, 0, -10)
    );
    assert_eq!(
        flyout_open_motion_frame(FlyoutEdge::Left, 0.0, 10, true),
        (0.0, -10, 0)
    );
    assert_eq!(
        flyout_open_motion_frame(FlyoutEdge::Right, 0.0, 10, true),
        (0.0, 10, 0)
    );

    // Mid-flight progresses smoothly toward (1.0, 0, 0).
    let (mid_alpha, mid_dx, mid_dy) =
        flyout_open_motion_frame(FlyoutEdge::Bottom, OPEN_ANIM_MS * 0.5, 10, true);
    assert!(mid_alpha > 0.5 && mid_alpha < 1.0);
    assert_eq!(mid_dx, 0);
    assert!(mid_dy > 0 && mid_dy < 10);

    // Settled frame and reduced-motion frame snap cleanly to (1.0, 0, 0).
    assert_eq!(
        flyout_open_motion_frame(FlyoutEdge::Bottom, OPEN_ANIM_MS, 10, true),
        (1.0, 0, 0)
    );
    assert_eq!(
        flyout_open_motion_frame(FlyoutEdge::Left, 0.0, 10, false),
        (1.0, 0, 0)
    );
}

#[test]
fn height_transition_eases_and_preserves_anchor_edge() {
    use super::{HEIGHT_ANIM_MS, HeightTransition, flyout_origin_for_height};

    let t0 = Instant::now();
    let anim = HeightTransition::new(200, 320, t0);
    let (h_start, done_start) = anim.sample_at(t0);
    assert_eq!(h_start, 200);
    assert!(!done_start);

    let (h_mid, done_mid) =
        anim.sample_at(t0 + Duration::from_millis((HEIGHT_ANIM_MS * 0.5) as u64));
    assert!(h_mid > 260 && h_mid < 320);
    assert!(!done_mid);

    let (h_end, done_end) = anim.sample_at(t0 + Duration::from_millis(HEIGHT_ANIM_MS as u64 + 5));
    assert_eq!(h_end, 320);
    assert!(done_end);

    let screen = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    // Bottom-anchored dock keeps bottom edge pinned as height grows upward.
    let (_, y_small) = flyout_origin_for_height(
        FlyoutEdge::Bottom,
        true,
        &screen,
        960,
        980,
        340,
        200,
        0,
        0,
        200,
        10,
    );
    let (_, y_tall) = flyout_origin_for_height(
        FlyoutEdge::Bottom,
        true,
        &screen,
        960,
        980,
        340,
        320,
        0,
        0,
        200,
        10,
    );
    assert_eq!(y_small + 200, y_tall + 320);

    // Top-anchored dock keeps top edge pinned as height grows downward.
    let (_, top_small) = flyout_origin_for_height(
        FlyoutEdge::Top,
        true,
        &screen,
        960,
        60,
        340,
        200,
        0,
        0,
        200,
        10,
    );
    let (_, top_tall) = flyout_origin_for_height(
        FlyoutEdge::Top,
        true,
        &screen,
        960,
        60,
        340,
        320,
        0,
        0,
        200,
        10,
    );
    assert_eq!(top_small, top_tall);
}

#[test]
fn additive_flyout_blocks_report_consistent_heights_and_hit_targets() {
    use super::{BarChartPoint, FlyoutStateKind, HourlyForecastItem};

    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 340.0,
        blocks: vec![
            FlyoutBlock::StateBanner {
                kind: FlyoutStateKind::Error,
                title: std::borrow::Cow::Borrowed("Connection failed"),
                detail: Some("Could not reach endpoint".to_owned()),
                action_id: Some(41),
                action_label: Some("Retry".to_owned()),
            },
            FlyoutBlock::HourlyStrip(vec![
                HourlyForecastItem {
                    label: "15:00".to_owned(),
                    glyph: 0xE753,
                    glyph_color: (200, 220, 255),
                    temp: "8°".to_owned(),
                    precip_pct: Some(30),
                },
                HourlyForecastItem {
                    label: "16:00".to_owned(),
                    glyph: 0xE706,
                    glyph_color: (255, 210, 120),
                    temp: "9°".to_owned(),
                    precip_pct: None,
                },
            ]),
            FlyoutBlock::DailyRangeRow {
                day: "Wed".to_owned(),
                glyph: 0xE753,
                glyph_color: (200, 220, 255),
                low: "1°".to_owned(),
                high: "9°".to_owned(),
                range_start: 0.1,
                range_end: 0.85,
            },
            FlyoutBlock::BarChart {
                label: "Visitors".to_owned(),
                bars: vec![
                    BarChartPoint {
                        label: "Mon".to_owned(),
                        value: 120.0,
                        display_value: "120".to_owned(),
                    },
                    BarChartPoint {
                        label: "Tue".to_owned(),
                        value: 240.0,
                        display_value: "240".to_owned(),
                    },
                ],
                accent: (116, 226, 196),
                unit_suffix: String::new(),
            },
            FlyoutBlock::ShareBarRow {
                label: "Direct".to_owned(),
                value: "48%".to_owned(),
                share: 0.48,
                accent: (116, 226, 196),
            },
            FlyoutBlock::Callout {
                accent: (166, 203, 255),
                title: "7d615e75".to_owned(),
                body: "Unify dock flyout surfaces".to_owned(),
            },
            FlyoutBlock::DisclosureRow {
                id: 55,
                title: "Inbox".to_owned(),
                meta: Some("3".to_owned()),
                subtitle: "account@example.com".to_owned(),
                body: Some("Connected and synced".to_owned()),
                expanded: false,
                avatar_initials: Some("AC".to_owned()),
                avatar_rgb: Some((60, 120, 210)),
            },
        ],
    };

    let (_, collapsed_h, targets) = layout_flyout(&spec, 340, 1.0);
    assert!(collapsed_h > 300);
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].id, 41);
    assert_eq!(targets[1].id, 55);

    let mut expanded_spec = spec;
    if let Some(FlyoutBlock::DisclosureRow { expanded, .. }) = expanded_spec.blocks.last_mut() {
        *expanded = true;
    }
    let (_, expanded_h, _) = layout_flyout(&expanded_spec, 340, 1.0);
    assert!(expanded_h > collapsed_h);
}

#[test]
fn clear_weather_atmosphere_never_arms_live_tick() {
    use super::live_tick_ms_for_spec;
    use crate::atmosphere::{SkyTime, SurfaceAtmosphere};
    use opentaskbar_widgets::telemetry::WeatherKind;

    let clear = FlyoutSpec {
        atmosphere: Some(SurfaceAtmosphere::Weather(
            WeatherKind::Clear,
            SkyTime::from_minutes(720),
        )),
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 320.0,
        blocks: Vec::new(),
    };
    assert_eq!(live_tick_ms_for_spec(&clear), None);
}

#[test]
fn team_a_flyout_blocks_layout_hit_targets_and_headless_render() {
    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks: vec![
            FlyoutBlock::PanelHeader {
                glyph: 0xE9D9,
                glyph_color: (0x74, 0xe2, 0xc4),
                title: std::borrow::Cow::Borrowed("System meters"),
                subtitle: None,
                action_id: Some(1),
                action_glyph: Some(0xE769),
                action_active: false,
            },
            FlyoutBlock::MetricTabs(vec![
                MetricTab {
                    id: 10,
                    label: "CPU".to_owned(),
                    value: "22%".to_owned(),
                    accent: (0xa6, 0xcb, 0xff),
                    selected: true,
                },
                MetricTab {
                    id: 11,
                    label: "GPU".to_owned(),
                    value: "5%".to_owned(),
                    accent: (0x74, 0xe2, 0xc4),
                    selected: false,
                },
                MetricTab {
                    id: 12,
                    label: "RAM".to_owned(),
                    value: "52%".to_owned(),
                    accent: (0xff, 0xd1, 0x8a),
                    selected: false,
                },
            ]),
            FlyoutBlock::InteractiveAreaPlot {
                samples: vec![0.15, 0.28, 0.44, 0.22, 0.14],
                sample_step_secs: 2,
                accent: (0xa6, 0xcb, 0xff),
                axis_left: "60s ago".to_owned(),
                axis_mid: "30s".to_owned(),
                axis_right: "Now".to_owned(),
                latest_label: "Latest".to_owned(),
                ago_fmt: "{0}s ago".to_owned(),
                avg_label: "Avg".to_owned(),
                avg_value: "25%".to_owned(),
                peak_label: "Peak".to_owned(),
                peak_value: "44%".to_owned(),
                detail: "8 cores".to_owned(),
                paused: false,
            },
            FlyoutBlock::TrafficSplit {
                left: TrafficColumn {
                    label: "Download".to_owned(),
                    speed: "347 B/s".to_owned(),
                    total: "545 KB received".to_owned(),
                    samples: vec![8.0, 42.0, 59.0, 12.0, 5.0],
                    accent: (0xa6, 0xcb, 0xff),
                },
                right: TrafficColumn {
                    label: "Upload".to_owned(),
                    speed: "146 B/s".to_owned(),
                    total: "5.9 MB sent".to_owned(),
                    samples: vec![7.0, 42.0, 59.0, 5.0, 5.0],
                    accent: (0x74, 0xe2, 0xc4),
                },
            },
            FlyoutBlock::DriveCapacity {
                id: Some(20),
                letter: "C:".to_owned(),
                media_type: Some("NVMe SSD".to_owned()),
                free_text: "331 GB free".to_owned(),
                used_ratio: 0.63,
                reclaimable_ratio: 0.01,
                used_tone: (0x74, 0xe2, 0xc4),
                reclaimable_tone: (0xff, 0xd1, 0x8a),
                used_total_text: "599 GB / 930 GB".to_owned(),
                reclaimable_text: Some("6.87 GB cleanable".to_owned()),
            },
            FlyoutBlock::DriveSelectorRow {
                label: "File types".to_owned(),
                selector_id: 21,
                drive_label: "C:".to_owned(),
                multiple: true,
            },
            FlyoutBlock::CleanupCheckbox {
                id: 22,
                label: "Temporary files".to_owned(),
                size_text: "3.25 GB".to_owned(),
                checked: true,
                accent: (0x74, 0xe2, 0xc4),
            },
            FlyoutBlock::SectionHeading(std::borrow::Cow::Borrowed("Free up 3.25 GB on drive C:?")),
            FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(30, "Disabled".to_owned(), true)
                    .with_disabled(true)
                    .with_full_width(true),
            ]),
        ],
    };

    let (content_top, content_h, targets) = layout_flyout(&spec, 380, 1.0);
    assert_eq!(content_top, 21);
    assert!(content_h > 500);
    // Disabled button id=30 must not register a hit target.
    let ids: Vec<u32> = targets.iter().map(|t| t.id).collect();
    assert_eq!(ids, vec![1, 10, 11, 12, 20, 21, 22]);

    // The plot follows the 50 DIP action header and 82 DIP metric row.
    assert!(point_in_interactive_plot(
        &spec,
        380,
        1.0,
        0,
        (120.0, 180.0)
    ));
    assert!(!point_in_interactive_plot(
        &spec,
        380,
        1.0,
        0,
        (120.0, 40.0)
    ));
    assert!(!point_in_interactive_plot(&spec, 380, 1.0, 0, (4.0, 180.0)));

    // Headless Direct2D offscreen render succeeds and produces exact BGRA buffer.
    let rendered = render_spec_to_bgra(&spec, true, 1.0, Some((160.0, 180.0)), None);
    assert!(rendered.is_some());
    if let Some((w, h, bgra)) = rendered {
        assert_eq!(w, 380);
        assert!(h > 500);
        assert_eq!(bgra.len(), (w as usize) * (h as usize) * 4);
    }
}

#[test]
fn quick_settings_grid_split_tiles_emit_distinct_toggle_and_more_targets() {
    use super::{ClipboardItemKind, QuickTile, render_flyout_spec_bgra};

    let spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 360.0,
        blocks: vec![
            FlyoutBlock::PanelHeader {
                glyph: 0xE713,
                glyph_color: (0xa6, 0xcb, 0xff),
                title: std::borrow::Cow::Borrowed("Quick settings"),
                subtitle: None,
                action_id: None,
                action_glyph: None,
                action_active: false,
            },
            FlyoutBlock::QuickSettingsGrid(vec![
                QuickTile {
                    id: 100,
                    more_id: Some(150),
                    glyph: 0xE701,
                    label: std::borrow::Cow::Borrowed("Wi-Fi"),
                    active: true,
                },
                QuickTile {
                    id: 101,
                    more_id: Some(151),
                    glyph: 0xE702,
                    label: std::borrow::Cow::Borrowed("Bluetooth"),
                    active: false,
                },
                QuickTile {
                    id: 102,
                    more_id: None,
                    glyph: 0xE708,
                    label: std::borrow::Cow::Borrowed("Night light"),
                    active: false,
                },
            ]),
            FlyoutBlock::InlineSlider {
                id: 10,
                glyph: 0xE706,
                label: "Brightness".to_owned(),
                value_text: "100%".to_owned(),
                ratio: 1.0,
                enabled: true,
            },
            FlyoutBlock::DropZone {
                id: 50,
                label: "Drop files or choose".to_owned(),
            },
            FlyoutBlock::ClipboardItemRow {
                id: 200,
                pin_id: 201,
                delete_id: 202,
                open_id: Some(203),
                kind: ClipboardItemKind::Link {
                    domain: "example.org".to_owned(),
                },
                text: "https://example.org/docs".to_owned(),
                meta: None,
                pinned: false,
                copied_feedback: false,
            },
        ],
    };

    let (_, _, targets) = layout_flyout(&spec, 360, 1.0);
    let wifi_main = targets.iter().find(|t| t.id == 100).expect("wifi toggle");
    let wifi_more = targets.iter().find(|t| t.id == 150).expect("wifi more");
    assert_eq!(wifi_main.rect.right, wifi_more.rect.left);
    assert!(wifi_more.rect.right > wifi_more.rect.left);
    assert!(
        targets
            .iter()
            .any(|t| t.id == 10 && t.is_slider && !t.is_seek)
    );
    assert!(targets.iter().any(|t| t.id == 50 && !t.is_slider));
    assert!(targets.iter().any(|t| t.id == 200));
    assert!(
        !targets.iter().any(|t| matches!(t.id, 201..=203)),
        "the entire row copies text"
    );
    let rendered = render_flyout_spec_bgra(&spec, true, 1.0);
    assert!(rendered.is_some());
    if let Some((w, h, pixels)) = rendered {
        assert_eq!(w, 360);
        assert!(h > 100);
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        assert!(pixels.iter().any(|&b| b != 0));
    }
}

#[test]
fn clipboard_list_caps_only_the_text_rows_at_each_scale() {
    let mut spec = FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks: vec![FlyoutBlock::Note("Text".into())],
    };
    for id in 0..8 {
        spec.blocks.push(FlyoutBlock::ClipboardItemRow {
            id,
            pin_id: id + 10,
            delete_id: id + 20,
            open_id: None,
            kind: super::ClipboardItemKind::Text,
            text: id.to_string(),
            meta: None,
            pinned: false,
            copied_feedback: false,
        });
    }
    for dpi in [1.0_f32, 1.25, 1.5, 2.0] {
        let width = (spec.width_dips * dpi).round() as i32;
        let (top, content, targets) = layout_flyout(&spec, width, dpi);
        let fixed = targets[0].rect.top;
        assert_eq!(
            top + content - fixed,
            super::clipboard_text_height(&spec, dpi)
        );
        assert_eq!(
            super::panel_height_px(&spec, top + content + top, dpi),
            fixed + (266.0 * dpi).round() as i32 + top
        );
    }
}

mod tray_grid {
    use super::super::accessible::accessible_name;
    use super::super::input::{resolve_hit_target, tray_grid_cells};
    use super::super::layout::{
        TRAY_GRID_MAX_COLS, header_action_rect, tray_grid_key_target, tray_grid_metrics_px,
    };
    use super::super::model::{TrayClickState, TrayIconCell};
    use super::super::{VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_TAB, VK_UP};
    use super::*;

    fn cells(count: u32) -> Vec<TrayIconCell> {
        (0..count)
            .map(|index| TrayIconCell {
                id: 100 + index * 4,
                identity: Some(format!("app-{index}")),
                name: format!("App {index}"),
                icon: None,
            })
            .collect()
    }

    fn grid(count: u32) -> FlyoutSpec {
        FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed(""),
            subtitle: None,
            width_dips: 336.0,
            blocks: vec![
                FlyoutBlock::TrayIconGrid(cells(count)),
                FlyoutBlock::Separator,
                FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(3, "Manage apps", false),
                    FlyoutButton::new(2, "System tray", false),
                ]),
            ],
        }
    }

    #[test]
    fn six_columns_fit_the_default_width_at_every_scale() {
        for dpi in [1.0_f32, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0] {
            let width = (336.0 * dpi).round() as i32;
            let pad = (16.0 * dpi).round() as i32;
            let metrics = tray_grid_metrics_px(24, width - 2 * pad, dpi);
            assert_eq!(metrics.cols, 6, "dpi {dpi}");
        }
    }

    #[test]
    fn columns_drop_with_the_available_width() {
        for (content, cols) in [(304, 6), (252, 5), (200, 4), (148, 3), (96, 2), (44, 1)] {
            assert_eq!(tray_grid_metrics_px(24, content, 1.0).cols, cols);
        }
        assert_eq!(tray_grid_metrics_px(99, 4000, 1.0).cols, TRAY_GRID_MAX_COLS);
        assert_eq!(tray_grid_metrics_px(3, 1, 1.0).cols, 1);
    }

    #[test]
    fn cells_stay_inside_the_content_and_never_overlap() {
        for dpi in [1.0_f32, 1.25, 1.5, 2.0, 3.0] {
            for content_dips in [90.0_f32, 180.0, 240.0, 304.0] {
                let content = (content_dips * dpi).round() as i32;
                for count in [1_usize, 5, 6, 7, 24, 25, 61] {
                    let metrics = tray_grid_metrics_px(count, content, dpi);
                    let rects: Vec<_> = (0..count).map(|i| metrics.cell_rect(i, 16, 10)).collect();
                    for (index, rect) in rects.iter().enumerate() {
                        assert!(rect.left >= 16 && rect.right <= 16 + content);
                        assert!(rect.top >= 10 && rect.bottom <= 10 + metrics.height);
                        for other in &rects[index + 1..] {
                            assert!(
                                rect.right <= other.left
                                    || other.right <= rect.left
                                    || rect.bottom <= other.top
                                    || other.bottom <= rect.top
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn an_icon_keeps_its_cell_while_later_icons_come_and_go() {
        let five = tray_grid_metrics_px(5, 304, 1.0);
        let many = tray_grid_metrics_px(24, 304, 1.0);
        for index in 0..5 {
            let (a, b) = (five.cell_rect(index, 16, 16), many.cell_rect(index, 16, 16));
            assert_eq!(
                (a.left, a.top, a.right, a.bottom),
                (b.left, b.top, b.right, b.bottom)
            );
        }
    }

    #[test]
    fn height_grows_by_whole_rows() {
        assert_eq!(tray_grid_metrics_px(0, 304, 1.0).height, 0);
        assert_eq!(tray_grid_metrics_px(1, 304, 1.0).height, 44 + 6);
        assert_eq!(tray_grid_metrics_px(6, 304, 1.0).height, 44 + 6);
        assert_eq!(tray_grid_metrics_px(7, 304, 1.0).height, 2 * 44 + 8 + 6);
        assert_eq!(
            tray_grid_metrics_px(24, 304, 1.0).height,
            4 * 44 + 3 * 8 + 6
        );
    }

    #[test]
    fn layout_emits_one_target_per_icon_then_the_two_actions() {
        for dpi in [1.0_f32, 1.5, 2.0] {
            for count in [1_u32, 5, 24] {
                let spec = grid(count);
                let width = (336.0 * dpi).round() as i32;
                let (top, height, targets) = layout_flyout(&spec, width, dpi);
                let ids: Vec<_> = targets.iter().map(|target| target.id).collect();
                let mut expected: Vec<_> = (0..count).map(|index| 100 + index * 4).collect();
                expected.extend([3, 2]);
                assert_eq!(ids, expected);
                let summed: i32 = spec
                    .blocks
                    .iter()
                    .map(|block| {
                        block_height_px_for_width(
                            block,
                            dpi,
                            width - 2 * (16.0 * dpi).round() as i32,
                        )
                    })
                    .sum();
                // A trailing button bar gives back its bottom gap.
                assert_eq!(height, summed - (6.0 * dpi).round() as i32);
                assert!(
                    targets
                        .iter()
                        .all(|target| target.rect.bottom <= top + height)
                );
            }
        }
    }

    #[test]
    fn hit_testing_resolves_icons_gaps_and_scroll() {
        let spec = grid(24);
        let (top, height, targets) = layout_flyout(&spec, 336, 1.0);
        let hit = |point, scroll| {
            resolve_hit_target(&targets, None, top, height, scroll, 0, point).map(|t| t.id)
        };
        for target in &targets[..24] {
            let center = (
                (target.rect.left + target.rect.right) / 2,
                (target.rect.top + target.rect.bottom) / 2,
            );
            assert_eq!(hit(center, 0), Some(target.id));
        }
        let first = targets[0].rect;
        assert_eq!(hit((first.right + 3, first.top + 10), 0), None);
        assert_eq!(hit((first.left + 10, first.bottom + 3), 0), None);
        assert_eq!(
            hit((first.left + 10, first.top + 10), 52),
            Some(100 + 6 * 4)
        );
    }

    #[test]
    fn header_action_is_clickable_above_the_scrolled_content() {
        let spec = FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed("Background Apps"),
            subtitle: Some("2 running".to_owned()),
            width_dips: 336.0,
            blocks: vec![
                FlyoutBlock::HeaderAction {
                    id: 4,
                    glyph: 0xF0E2,
                    label: "Show icon grid".to_owned(),
                },
                FlyoutBlock::Note(std::borrow::Cow::Borrowed("row")),
            ],
        };
        let (top, height, targets) = layout_flyout(&spec, 336, 1.0);
        let rect = header_action_rect(336, 16, 1.0);
        assert_eq!(targets.len(), 1);
        assert!(targets[0].in_header());
        assert!(rect.bottom <= top + 8);
        for scroll in [0, 500] {
            let hit = resolve_hit_target(
                &targets,
                None,
                top,
                height,
                scroll,
                0,
                (rect.left + 4, rect.top + 4),
            );
            assert_eq!(hit.map(|target| target.id), Some(4));
        }
    }

    #[test]
    fn header_action_adds_no_height_to_the_list() {
        let block = FlyoutBlock::HeaderAction {
            id: 4,
            glyph: 0xF0E2,
            label: String::new(),
        };
        assert_eq!(block_height_px_for_width(&block, 1.0, 304), 0);
    }

    #[test]
    fn arrows_move_by_column_and_row() {
        let key = |key, current| tray_grid_key_target(key, Some(current), 24, 6, 26, false);
        assert_eq!(key(VK_RIGHT, 0), Some(1));
        assert_eq!(key(VK_RIGHT, 5), Some(6));
        assert_eq!(key(VK_LEFT, 6), Some(5));
        assert_eq!(key(VK_LEFT, 0), Some(0));
        assert_eq!(key(VK_DOWN, 1), Some(7));
        assert_eq!(key(VK_UP, 7), Some(1));
        assert_eq!(key(VK_UP, 1), Some(1));
        assert_eq!(key(VK_HOME, 17), Some(0));
        assert_eq!(key(VK_END, 3), Some(23));
    }

    #[test]
    fn arrows_cross_between_the_icons_and_the_actions() {
        let key = |key, current| tray_grid_key_target(key, Some(current), 24, 6, 26, false);
        assert_eq!(key(VK_DOWN, 20), Some(24));
        assert_eq!(key(VK_RIGHT, 23), Some(24));
        assert_eq!(key(VK_RIGHT, 24), Some(25));
        assert_eq!(key(VK_RIGHT, 25), Some(25));
        assert_eq!(key(VK_DOWN, 24), Some(24));
        assert_eq!(key(VK_UP, 25), Some(23));
    }

    #[test]
    fn down_reaches_a_shorter_last_row() {
        let key = |current| tray_grid_key_target(VK_DOWN, Some(current), 8, 6, 10, false);
        assert_eq!(key(0), Some(6));
        assert_eq!(key(1), Some(7));
        assert_eq!(key(5), Some(7));
        assert_eq!(key(7), Some(8));
    }

    #[test]
    fn keyboard_entry_and_non_navigation_keys() {
        assert_eq!(tray_grid_key_target(VK_DOWN, None, 5, 6, 7, false), Some(0));
        assert_eq!(
            tray_grid_key_target(VK_RIGHT, None, 5, 6, 7, false),
            Some(0)
        );
        assert_eq!(tray_grid_key_target(VK_UP, None, 5, 6, 7, false), Some(4));
        assert_eq!(
            tray_grid_key_target(VK_DOWN, Some(99), 5, 6, 7, false),
            Some(0)
        );
        assert_eq!(tray_grid_key_target(VK_DOWN, None, 0, 6, 2, false), Some(0));
        assert_eq!(tray_grid_key_target(VK_TAB, Some(0), 5, 6, 7, false), None);
        assert_eq!(tray_grid_key_target(VK_DOWN, None, 0, 6, 0, false), None);
    }

    #[test]
    fn only_a_leading_grid_block_is_grid_mode() {
        assert_eq!(tray_grid_cells(&grid(5)), Some(5));
        let mut list = grid(5);
        list.blocks.remove(0);
        assert_eq!(tray_grid_cells(&list), None);
    }

    #[test]
    fn every_icon_and_action_has_an_accessible_name() {
        let spec = grid(24);
        let (_, _, targets) = layout_flyout(&spec, 336, 1.0);
        for target in &targets {
            assert!(accessible_name(&spec, target.id).is_some_and(|name| name.len() > 3));
        }
    }

    #[test]
    fn header_action_is_named_and_list_rows_are_left_alone() {
        let list = FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed(""),
            subtitle: None,
            width_dips: 336.0,
            blocks: vec![
                FlyoutBlock::HeaderAction {
                    id: 4,
                    glyph: 0xF0E2,
                    label: "Show icon grid".to_owned(),
                },
                FlyoutBlock::AppRow {
                    id: 100,
                    identity: None,
                    title: "Sync".to_owned(),
                    icon: None,
                    pin_id: 101,
                    pinned: false,
                    stop_id: None,
                    close_id: None,
                },
            ],
        };
        assert_eq!(accessible_name(&list, 4), Some("Show icon grid"));
        assert_eq!(accessible_name(&list, 100), None);
    }

    // ---- State that must survive a refresh by identity, not by position ----

    use super::super::input::flyout_wnd_proc;
    use super::super::layout::{button_pair_fits, tray_tooltip_top};
    use super::super::model::{TooltipFit, TrayGridUi};
    use super::super::render::{FlyoutState, offscreen_state};
    use std::{cell::RefCell, rc::Rc};

    type Clicks = Rc<RefCell<Vec<u32>>>;

    /// A grid of the icons `apps`, with positional ids like the real flyout.
    fn grid_of(apps: &[&str]) -> FlyoutSpec {
        let mut spec = grid(0);
        spec.blocks[0] = FlyoutBlock::TrayIconGrid(
            (0_u32..)
                .zip(apps)
                .map(|(index, app)| TrayIconCell {
                    id: 100 + index * 4,
                    identity: Some((*app).to_owned()),
                    name: (*app).to_owned(),
                    icon: None,
                })
                .collect(),
        );
        spec
    }

    fn list_of(apps: &[&str]) -> FlyoutSpec {
        let mut blocks = vec![FlyoutBlock::HeaderAction {
            id: 4,
            glyph: 0xF0E2,
            label: "Show icon grid".to_owned(),
        }];
        blocks.extend((0_u32..).zip(apps).map(|(index, app)| FlyoutBlock::AppRow {
            id: 100 + index * 4,
            identity: Some((*app).to_owned()),
            title: (*app).to_owned(),
            icon: None,
            pin_id: 101 + index * 4,
            pinned: false,
            stop_id: Some(102 + index * 4),
            close_id: None,
        }));
        FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed("Background Apps"),
            subtitle: None,
            width_dips: 336.0,
            blocks,
        }
    }

    fn tray_state(spec: &FlyoutSpec) -> (Box<FlyoutState<'static>>, Clicks) {
        let mut state = Box::new(offscreen_state(spec, false, 1.0, None, None));
        "tray".clone_into(&mut state.tag);
        let clicks = Clicks::default();
        let sink = Rc::clone(&clicks);
        state.on_live = Some(Box::leak(Box::new(move |event| {
            if let LiveEvent::Click(id) | LiveEvent::DoubleClick(id) = event {
                sink.borrow_mut().push(id);
            }
            LiveOutcome::KeepOpen
        })));
        (state, clicks)
    }

    fn center(state: &FlyoutState<'_>, id: u32) -> (i32, i32) {
        let target = state.targets.iter().find(|t| t.id == id).unwrap();
        (
            (target.rect.left + target.rect.right) / 2,
            (target.rect.top + target.rect.bottom) / 2,
        )
    }

    fn focused_id(state: &FlyoutState<'_>) -> Option<u32> {
        state.keyboard_index.map(|index| state.targets[index].id)
    }

    fn focus(state: &mut FlyoutState<'_>, id: u32) {
        state.keyboard_index = None;
        while focused_id(state) != Some(id) {
            state.focus_next_target(false);
        }
    }

    #[test]
    fn keyboard_focus_follows_its_icon_when_an_earlier_icon_is_removed() {
        let (mut state, _) = tray_state(&grid_of(&["mail", "chat", "sync"]));
        focus(&mut state, 104);
        state.apply_live_spec(grid_of(&["chat", "sync"]));
        assert_eq!(focused_id(&state), Some(100));
        state.apply_live_spec(grid_of(&["music", "chat", "sync"]));
        assert_eq!(focused_id(&state), Some(104));
    }

    #[test]
    fn keyboard_focus_is_dropped_with_its_icon_instead_of_moving_to_another() {
        let (mut state, _) = tray_state(&grid_of(&["mail", "chat", "sync"]));
        focus(&mut state, 104);
        state.apply_live_spec(grid_of(&["mail", "sync"]));
        assert_eq!(focused_id(&state), None);
    }

    #[test]
    fn keyboard_focus_on_an_action_survives_icon_changes() {
        let (mut state, _) = tray_state(&grid_of(&["mail", "chat"]));
        focus(&mut state, 3);
        state.apply_live_spec(grid_of(&["chat"]));
        assert_eq!(focused_id(&state), Some(3));
    }

    #[test]
    fn keyboard_focus_on_a_row_action_follows_the_row() {
        let (mut state, _) = tray_state(&list_of(&["mail", "chat"]));
        focus(&mut state, 106);
        state.apply_live_spec(list_of(&["chat"]));
        assert_eq!(focused_id(&state), Some(102));
    }

    #[test]
    fn a_keyboard_view_switch_focuses_the_first_target_of_the_other_view() {
        let (mut state, _) = tray_state(&grid_of(&["mail", "chat"]));
        focus(&mut state, 104);
        state.apply_live_spec(list_of(&["mail", "chat"]));
        assert_eq!(state.keyboard_index, Some(0));
        assert_eq!(focused_id(&state), Some(4));
        state.apply_live_spec(grid_of(&["mail", "chat"]));
        assert_eq!(state.keyboard_index, Some(0));
        assert_eq!(focused_id(&state), Some(100));
    }

    #[test]
    fn a_pointer_view_switch_shows_no_keyboard_focus() {
        let (mut state, _) = tray_state(&grid_of(&["mail", "chat"]));
        focus(&mut state, 104);
        let (x, y) = center(&state, 3);
        state.handle_lbutton_down(x, y);
        state.apply_live_spec(list_of(&["mail", "chat"]));
        assert_eq!(state.keyboard_index, None);
    }

    // ---- Press and release ----

    fn press(state: &mut FlyoutState<'_>, (x, y): (i32, i32)) {
        state.handle_lbutton_down(x, y);
    }

    fn release(state: &mut FlyoutState<'_>, (x, y): (i32, i32)) {
        if !state.handle_tray_mouse_up(x, y) {
            state.handle_lbutton_up(x, y);
        }
    }

    #[test]
    fn a_click_on_an_unchanged_icon_activates_it() {
        let (mut state, clicks) = tray_state(&grid_of(&["mail", "chat"]));
        let at = center(&state, 104);
        press(&mut state, at);
        release(&mut state, at);
        assert_eq!(*clicks.borrow(), [104]);
    }

    #[test]
    fn release_over_the_replacement_of_a_removed_icon_activates_nothing() {
        let (mut state, clicks) = tray_state(&grid_of(&["mail", "chat", "sync"]));
        let at = center(&state, 104);
        press(&mut state, at);
        state.apply_live_spec(grid_of(&["mail", "sync"]));
        release(&mut state, at);
        assert_eq!(clicks.borrow().len(), 0);
    }

    #[test]
    fn release_over_an_icon_that_moved_into_place_activates_nothing() {
        let (mut state, clicks) = tray_state(&grid_of(&["mail", "chat", "sync"]));
        let at = center(&state, 104);
        press(&mut state, at);
        state.apply_live_spec(grid_of(&["chat", "sync"]));
        release(&mut state, at);
        assert_eq!(clicks.borrow().len(), 0);
    }

    #[test]
    fn a_press_follows_its_icon_to_the_new_position() {
        let (mut state, clicks) = tray_state(&grid_of(&["mail", "chat", "sync"]));
        let pressed_at = center(&state, 104);
        press(&mut state, pressed_at);
        state.apply_live_spec(grid_of(&["chat", "sync"]));
        let at = center(&state, 100);
        release(&mut state, at);
        assert_eq!(*clicks.borrow(), [100]);
    }

    #[test]
    fn a_press_on_a_gap_does_not_activate_the_icon_under_the_release() {
        let (mut state, clicks) = tray_state(&grid_of(&["mail", "chat"]));
        let at = center(&state, 104);
        let first = state.targets[0].rect;
        press(&mut state, (first.right + 3, at.1));
        release(&mut state, at);
        assert_eq!(clicks.borrow().len(), 0);
    }

    #[test]
    fn release_over_the_end_task_button_of_another_row_activates_nothing() {
        let (mut state, clicks) = tray_state(&list_of(&["mail", "chat"]));
        let at = center(&state, 102);
        press(&mut state, at);
        state.apply_live_spec(list_of(&["chat"]));
        release(&mut state, at);
        assert_eq!(clicks.borrow().len(), 0);
    }

    #[test]
    fn a_right_click_release_over_a_replacement_icon_opens_no_menu() {
        let (mut state, _) = tray_state(&grid_of(&["mail", "chat", "sync"]));
        let menus = Clicks::default();
        let sink = Rc::clone(&menus);
        state.on_secondary = Some(Box::leak(Box::new(move |id| {
            sink.borrow_mut().push(id);
            false
        })));
        let (x, y) = center(&state, 104);
        state.tray_click.arm(Some(104));
        state.apply_live_spec(grid_of(&["mail", "sync"]));
        state.handle_rbutton_up(x, y);
        assert_eq!(menus.borrow().len(), 0);
        state.tray_click.arm(Some(104));
        state.handle_rbutton_up(x, y);
        assert_eq!(*menus.borrow(), [104]);
    }

    // ---- Assistive technology ----

    fn invoke_element(parent: windows_sys::Win32::Foundation::HWND, id: u32) -> usize {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            BM_CLICK, GetDlgItem, MSG, PM_REMOVE, PeekMessageW, SendMessageW,
        };
        let posted = super::super::accessible::WM_APP_ACCESSIBLE_INVOKE;
        let child = unsafe { GetDlgItem(parent, id as i32) };
        assert!(!child.is_null());
        unsafe { SendMessageW(child, BM_CLICK, 0, 0) };
        let mut message = MSG::default();
        assert!(unsafe { PeekMessageW(&mut message, parent, posted, posted, PM_REMOVE) } != 0);
        message.wParam
    }

    fn with_element_window(
        spec: &FlyoutSpec,
        run: impl FnOnce(&mut FlyoutState<'static>, &Clicks),
    ) {
        use opentaskbar_platform::win32_helpers::set_window_long_ptr;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GWLP_USERDATA,
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let parent = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                400,
                400,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!parent.is_null());
        let (mut state, clicks) = tray_state(spec);
        state.hwnd = parent;
        let ptr: *mut FlyoutState<'static> = &raw mut *state;
        set_window_long_ptr(parent, GWLP_USERDATA, ptr as isize);
        {
            let state = unsafe { &mut *ptr };
            state
                .accessible
                .sync(parent, &state.spec, &state.targets, 0);
            run(state, &clicks);
        }
        unsafe {
            set_window_long_ptr(parent, GWLP_USERDATA, 0);
            DestroyWindow(parent);
        }
    }

    fn deliver(state: &FlyoutState<'_>, token: usize) {
        let message = super::super::accessible::WM_APP_ACCESSIBLE_INVOKE;
        unsafe { flyout_wnd_proc(state.hwnd, message, token, 0) };
    }

    #[test]
    fn an_accessible_invocation_activates_its_icon() {
        with_element_window(&grid_of(&["mail", "chat"]), |state, clicks| {
            let token = invoke_element(state.hwnd, 104);
            deliver(state, token);
            assert_eq!(*clicks.borrow(), [104]);
        });
    }

    #[test]
    fn a_queued_accessible_invocation_of_a_removed_icon_is_dropped() {
        with_element_window(&grid_of(&["mail", "chat", "sync"]), |state, clicks| {
            let token = invoke_element(state.hwnd, 104);
            state.apply_live_spec(grid_of(&["mail", "sync"]));
            deliver(state, token);
            assert_eq!(clicks.borrow().len(), 0);
        });
    }

    #[test]
    fn a_queued_accessible_invocation_follows_its_icon() {
        with_element_window(&grid_of(&["mail", "chat", "sync"]), |state, clicks| {
            let token = invoke_element(state.hwnd, 108);
            state.apply_live_spec(grid_of(&["chat", "sync"]));
            deliver(state, token);
            assert_eq!(*clicks.borrow(), [104]);
            // The element kept its identity and took over the new control id.
            assert_eq!(invoke_element(state.hwnd, 104), token);
        });
    }

    #[test]
    fn a_queued_accessible_invocation_does_not_cross_a_view_switch() {
        with_element_window(&grid_of(&["mail"]), |state, clicks| {
            let token = invoke_element(state.hwnd, 100);
            state.apply_live_spec(list_of(&["mail"]));
            deliver(state, token);
            assert_eq!(clicks.borrow().len(), 0);
        });
    }

    // ---- Tooltip ----

    #[test]
    fn the_tooltip_follows_the_last_used_input() {
        let mut ui = TrayGridUi::default();
        assert_eq!(ui.active_id(None, Some(100)), None);
        ui.keyboard_used();
        assert_eq!(ui.active_id(None, Some(100)), Some(100));
        assert!(ui.pointer_moved((10, 10)));
        assert_eq!(ui.active_id(Some(104), Some(100)), Some(104));
        // Into a gap: the old keyboard tooltip stays gone.
        assert!(!ui.pointer_moved((60, 10)));
        assert_eq!(ui.active_id(None, Some(100)), None);
    }

    #[test]
    fn a_stationary_pointer_does_not_take_over_from_the_keyboard() {
        let mut ui = TrayGridUi::default();
        ui.pointer_moved((10, 10));
        ui.keyboard_used();
        assert!(!ui.pointer_moved((10, 10)));
        assert!(ui.is_keyboard());
    }

    #[test]
    fn the_tooltip_stays_inside_the_panel_for_partly_scrolled_cells() {
        let top = |cell, viewport| tray_tooltip_top(cell, viewport, 300.0, 1.0);
        assert_eq!(top((120.0, 164.0), (16.0, 280.0)), Some(98.0));
        assert_eq!(top((16.0, 60.0), (16.0, 280.0)), Some(62.0));
        assert_eq!(top((-30.0, 14.0), (0.0, 280.0)), Some(16.0));
        assert_eq!(top((270.0, 314.0), (16.0, 280.0)), Some(248.0));
        assert_eq!(top((-60.0, -16.0), (16.0, 280.0)), None);
        assert_eq!(top((290.0, 334.0), (16.0, 280.0)), None);
        assert_eq!(
            tray_tooltip_top((0.0, 44.0), (0.0, 44.0), 48.0, 1.0),
            Some(24.0)
        );
    }

    #[test]
    fn a_fitted_tooltip_label_is_measured_once() {
        let mut fit = TooltipFit::default();
        let measures = std::cell::Cell::new(0);
        let measure = |text: &str| {
            measures.set(measures.get() + 1);
            text.chars().count() as f32 * 10.0
        };
        let long = "a".repeat(512);
        let label = fit.fit(&long, 100.0, measure).to_owned();
        assert_eq!(label, format!("{}\u{2026}", "a".repeat(9)));
        let first = measures.get();
        assert!(first <= 12, "{first} measurements");
        for _ in 0..100 {
            assert_eq!(fit.fit(&long, 100.0, measure), label);
        }
        assert_eq!(measures.get(), first);
        assert_eq!(fit.fit("short", 100.0, measure), "short");
        assert_eq!(fit.fit(&long, 50.0, measure), "aaaa\u{2026}");
    }

    #[test]
    fn a_tooltip_label_is_cut_on_character_boundaries() {
        let mut fit = TooltipFit::default();
        let measure = |text: &str| text.chars().count() as f32 * 10.0;
        assert_eq!(fit.fit("çğışöü çğışöü", 50.0, measure), "çğış\u{2026}");
        assert_eq!(fit.fit("日本語のアプリ", 5.0, measure), "\u{2026}");
    }

    // ---- Long labels ----

    #[test]
    fn long_action_labels_do_not_fit_side_by_side() {
        assert!(button_pair_fits(["Manage apps", "Windows tray"], 304.0));
        assert!(!button_pair_fits(
            ["管理應用程式", "Windows 通知區域"],
            304.0
        ));
        assert!(!button_pair_fits(
            ["Gérer les apps", "Zone de notification Windows"],
            304.0
        ));
        assert!(!button_pair_fits(
            ["Gerenciar apps", "Área de notificação do Windows"],
            304.0
        ));
    }

    #[test]
    fn up_and_down_move_between_stacked_actions() {
        let key = |key, current| tray_grid_key_target(key, Some(current), 6, 6, 8, true);
        assert_eq!(key(VK_DOWN, 0), Some(6));
        assert_eq!(key(VK_DOWN, 6), Some(7));
        assert_eq!(key(VK_DOWN, 7), Some(7));
        assert_eq!(key(VK_UP, 7), Some(6));
        assert_eq!(key(VK_UP, 6), Some(5));
    }

    #[test]
    fn grid_rows_are_remapped_by_identity_across_refreshes() {
        let previous = grid(3);
        let mut next = grid(3);
        let Some(FlyoutBlock::TrayIconGrid(cells)) = next.blocks.first_mut() else {
            panic!("grid spec");
        };
        cells.remove(0);
        for (index, cell) in cells.iter_mut().enumerate() {
            cell.id = 100 + index as u32 * 4;
        }
        let mut state = TrayClickState::default();
        state.press(Some(104), false);
        assert!(matches!(
            state.release(Some(104)),
            Some(LiveEvent::Click(104))
        ));
        state.remap_rows(&previous, &next);
        state.press(Some(100), true);
        assert!(matches!(
            state.release(Some(100)),
            Some(LiveEvent::DoubleClick(100))
        ));
    }
}
