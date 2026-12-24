//! The dock next to a visible native taskbar, checked on the window and AppBar
//! rectangles the running dock uses.

use opentaskbar_shell::appbar::{ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, bottom_delta_rect};
use opentaskbar_shell::native_tray::{NativeBar, NativeBarPending, native_bar_from_rects};

use super::metrics::next_native_bar;
use super::*;

type Bounds = (i32, i32, i32, i32);

fn monitor(bounds: Bounds, dpi_scale: f32) -> MonitorInfo {
    MonitorInfo {
        handle: 7,
        device_name: r"\\.\DISPLAY1".to_owned(),
        stable_id: None,
        left: bounds.0,
        top: bounds.1,
        right: bounds.2,
        bottom: bounds.3,
        dpi_scale,
        is_primary: true,
    }
}

const fn rect(bounds: Bounds) -> RECT {
    RECT {
        left: bounds.0,
        top: bounds.1,
        right: bounds.2,
        bottom: bounds.3,
    }
}

fn bar_window(m: &MonitorInfo, edge: u32, px: i32) -> RECT {
    match edge {
        ABE_LEFT => rect((m.left, m.top, m.left + px, m.bottom)),
        ABE_TOP => rect((m.left, m.top, m.right, m.top + px)),
        ABE_RIGHT => rect((m.right - px, m.top, m.right, m.bottom)),
        _ => rect((m.left, m.bottom - px, m.right, m.bottom)),
    }
}

fn overlaps(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

struct Placed {
    window: RECT,
    /// Bottom of the visible bar; the window ends at its inset.
    visible_bottom: i32,
    effective: EffectiveMetrics,
}

fn place(settings: &DockSettings, slots: usize, m: &MonitorInfo, bar: RECT) -> Placed {
    let measured = native_bar_from_rects(bar, rect((m.left, m.top, m.right, m.bottom)));
    assert!(measured.is_some(), "the test bar must be measurable");
    let effective = EffectiveMetrics::beside_native_bar(settings, m, measured);
    let area = effective.dock_area(settings, m);
    assert_eq!(
        effective.dock_area_size(settings, m),
        (area.width(), area.height())
    );
    let (x, y, w, h) = compute_window_rect_with(settings, slots, m, &effective);
    let inset = (effective.bottom_inset_dips() * m.dpi_scale).round() as i32;
    Placed {
        window: rect((x, y, x + w, y + h)),
        visible_bottom: y + h - inset,
        effective,
    }
}

/// The reported desktop: 1920x1080 with a 48 px bar at the bottom.
#[test]
fn the_reported_desktop_shows_the_dock_above_the_native_bar() {
    let m = monitor((0, 0, 1920, 1080), 1.0);
    let bar = rect((0, 1032, 1920, 1080));
    let settings = DockSettings::default();
    let placed = place(&settings, 5, &m, bar);
    println!(
        "window={:?} visible_bottom={}",
        (
            placed.window.left,
            placed.window.top,
            placed.window.right,
            placed.window.bottom
        ),
        placed.visible_bottom
    );
    assert!(!overlaps(placed.window, bar));
    assert_eq!(bar.top - placed.visible_bottom, 8);
}

#[test]
fn a_bottom_bar_is_cleared_by_eight_dips_at_every_scale() {
    for (width, height) in [(1920, 1080), (2560, 1440), (3840, 2160)] {
        for scale in [1.0_f32, 1.25, 1.5] {
            let m = monitor((0, 0, width, height), scale);
            let bar = bar_window(&m, ABE_BOTTOM, (48.0 * scale).round() as i32);
            let placed = place(&DockSettings::default(), 9, &m, bar);
            assert!(!overlaps(placed.window, bar), "{width}x{height} @{scale}");
            assert_eq!(
                bar.top - placed.visible_bottom,
                (8.0 * scale).round() as i32,
                "{width}x{height} @{scale}"
            );
        }
    }
}

#[test]
fn no_dock_edge_meets_a_bar_on_any_side_or_display() {
    for bounds in [
        (0, 0, 1920, 1080),
        (-2560, -360, 0, 1080),
        (1920, -1440, 4480, 0),
    ] {
        for scale in [1.0_f32, 1.25, 1.5] {
            let m = monitor(bounds, scale);
            for bar_edge in [ABE_LEFT, ABE_TOP, ABE_RIGHT, ABE_BOTTOM] {
                let bar = bar_window(&m, bar_edge, (48.0 * scale).round() as i32);
                for edge in [DockEdge::Bottom, DockEdge::Left, DockEdge::Right] {
                    for style in [
                        opentaskbar_core::settings::DockShellStyle::default(),
                        opentaskbar_core::settings::DockShellStyle::FullWidthBar,
                    ] {
                        let settings = DockSettings {
                            edge,
                            dock_shell_style: style,
                            ..Default::default()
                        };
                        let case = format!("{bounds:?} @{scale} bar={bar_edge} dock={edge:?}");
                        // Enough icons to use the whole length.
                        let window = place(&settings, 80, &m, bar).window;
                        assert!(!overlaps(window, bar), "{case}");
                        assert!(
                            window.left >= m.left
                                && window.top >= m.top
                                && window.right <= m.right
                                && window.bottom <= m.bottom,
                            "{case} leaves its display"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn an_auto_hidden_bar_never_slides_over_the_dock() {
    let m = monitor((0, 0, 1920, 1080), 1.0);
    let settings = DockSettings::default();
    let shown = rect((0, 1032, 1920, 1080));
    let hidden = rect((0, 1078, 1920, 1126));
    let while_hidden = place(&settings, 5, &m, hidden);
    assert!(!overlaps(while_hidden.window, shown));
    assert_eq!(
        while_hidden.window.top,
        place(&settings, 5, &m, shown).window.top
    );
}

#[test]
fn a_larger_gap_chosen_by_the_user_is_kept_and_not_added_twice() {
    let m = monitor((0, 0, 1920, 1080), 1.0);
    let bar = rect((0, 1032, 1920, 1080));
    let settings = DockSettings {
        dock_bottom_gap_pixels: 20,
        ..Default::default()
    };
    let placed = place(&settings, 5, &m, bar);
    assert_eq!(bar.top - placed.visible_bottom, 20);
}

/// The reservation reaches from the native bar to the top of the visible dock,
/// also after the shell cut its own bar out of the requested rectangle.
#[test]
fn the_reservation_ends_at_the_visible_dock() {
    for scale in [1.0_f32, 1.25, 1.5] {
        let m = monitor((-1920, 0, 0, 1080), scale);
        let bar = bar_window(&m, ABE_BOTTOM, (48.0 * scale).round() as i32);
        let settings = DockSettings::default();
        let placed = place(&settings, 5, &m, bar);
        let strip = placed.effective.reserved_strip_px(&settings, scale);
        let requested = placed.effective.appbar_rect(
            &settings,
            &m,
            placed.window.right - placed.window.left,
            strip,
        );
        assert_eq!(requested.top, placed.window.bottom - strip, "@{scale}");
        let granted = bottom_delta_rect(
            RECT {
                bottom: bar.top,
                ..requested
            },
            requested,
        )
        .expect("the dock needs its own strip");
        assert_eq!((granted.top, granted.bottom), (requested.top, bar.top));
    }
    // A side dock beside a bar on its own edge reserves next to that bar.
    let m = monitor((0, 0, 1920, 1080), 1.0);
    let settings = DockSettings {
        edge: DockEdge::Left,
        ..Default::default()
    };
    let bar = bar_window(&m, ABE_LEFT, 62);
    let placed = place(&settings, 5, &m, bar);
    let requested = placed.effective.appbar_rect(&settings, &m, 90, 0);
    assert_eq!((requested.left, requested.right), (62, 152));
}

/// The dock's own reservation changes the work area, never the measured bar, so
/// a repeated measurement settles at once. A restarting shell keeps the place.
#[test]
fn repeated_measurements_and_a_shell_restart_do_not_move_the_dock() {
    let bar = Some(NativeBar {
        edge: ABE_BOTTOM,
        thickness_px: 48,
    });
    assert_eq!(next_native_bar(None, false, Ok(bar)), bar);
    assert_eq!(next_native_bar(bar, false, Ok(bar)), bar);
    assert_eq!(next_native_bar(bar, false, Err(NativeBarPending)), bar);
    assert_eq!(next_native_bar(bar, false, Ok(None)), None);
    // A session that hides the native bar keeps the regular placement.
    assert_eq!(next_native_bar(bar, true, Ok(bar)), None);
}

#[test]
fn without_a_native_bar_nothing_moves() {
    let m = monitor((0, 0, 1920, 1080), 1.25);
    let settings = DockSettings::default();
    let regular = EffectiveMetrics::for_monitor(&settings, 1920.0 / 1.25, 1.25);
    let beside = EffectiveMetrics::beside_native_bar(&settings, &m, None);
    let rect = compute_window_rect_with(&settings, 6, &m, &beside);
    assert_eq!(rect, compute_window_rect_with(&settings, 6, &m, &regular));
    assert_eq!(rect.1 + rect.3, m.bottom);
}
