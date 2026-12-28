#![allow(clippy::unchecked_time_subtraction)]
#![allow(clippy::manual_string_new, clippy::uninlined_format_args)]
use super::*;
use opentaskbar_core::settings::QuickSettingsGroup;
use serde_json::json;

fn monitor() -> MonitorInfo {
    MonitorInfo {
        handle: 1,
        device_name: r"\\.\DISPLAY1".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: true,
    }
}

#[test]
fn vertical_dock_flag_defaults_true_and_can_be_disabled() {
    let mut settings = DockSettings::default();
    assert!(vertical_dock_enabled(&settings));
    settings
        .extra
        .insert("enable_vertical_dock".into(), json!(false));
    assert!(!vertical_dock_enabled(&settings));
    assert_eq!(effective_edge(&settings), DockEdge::Bottom);
    settings
        .extra
        .insert("enable_vertical_dock".into(), json!(true));
    settings.edge = DockEdge::Left;
    assert_eq!(effective_edge(&settings), DockEdge::Left);
}

#[test]
fn side_edges_swap_along_and_cross_axes() {
    let rect = window_rect_for_edge(
        DockEdge::Left,
        &monitor(),
        DockPosition::Center,
        700.0,
        60.0,
        12,
        false,
    );
    assert_eq!(rect, (12, 190, 60, 700));
    let rect = window_rect_for_edge(
        DockEdge::Right,
        &monitor(),
        DockPosition::Center,
        700.0,
        60.0,
        12,
        false,
    );
    assert_eq!(rect, (1920 - 12 - 60, 190, 60, 700));
    assert_eq!(axis_extent(DockEdge::Left, rect), (190, 700));
    assert_eq!(cross_extent(DockEdge::Left, rect), (1848, 60));
}

#[test]
fn dock_axis_maps_main_and_cross_geometry_to_client_rectangles() {
    let horizontal = axis_for_edge(DockEdge::Bottom);
    assert_eq!(horizontal.main_coordinate(12.0, 34.0), 12.0);
    assert_eq!(
        horizontal.rect(10.0, 20.0, 30.0, 40.0),
        (10.0, 20.0, 30.0, 40.0)
    );
    assert_eq!(horizontal.main_span((10.0, 20.0, 30.0, 40.0)), (10.0, 30.0));
    assert_eq!(
        horizontal.cross_span((10.0, 20.0, 30.0, 40.0)),
        (20.0, 40.0)
    );

    for edge in [DockEdge::Left, DockEdge::Right] {
        let vertical = axis_for_edge(edge);
        assert_eq!(vertical.main_coordinate(12.0, 34.0), 34.0);
        assert_eq!(
            vertical.rect(10.0, 20.0, 30.0, 40.0),
            (20.0, 10.0, 40.0, 30.0)
        );
        assert_eq!(vertical.main_span((20.0, 10.0, 40.0, 30.0)), (10.0, 30.0));
        assert_eq!(vertical.cross_span((20.0, 10.0, 40.0, 30.0)), (20.0, 40.0));
    }
}

#[test]
fn vertical_widget_cells_keep_the_reference_38_by_60_dip_geometry() {
    let left = widget_chip_rects_for_axis(
        DockAxis::Vertical,
        (24.0, 0.0, 64.0),
        38.0,
        6.0,
        None,
        1.0,
        [60.0, 60.0].into_iter(),
    )
    .collect::<Vec<_>>();
    assert_eq!(left, [(13.0, 24.0, 51.0, 84.0), (13.0, 90.0, 51.0, 150.0)]);

    let right = widget_chip_rects_for_axis(
        DockAxis::Vertical,
        (24.0, 100.0, 64.0),
        38.0,
        6.0,
        None,
        1.0,
        [60.0].into_iter(),
    )
    .collect::<Vec<_>>();
    assert_eq!(right, [(113.0, 24.0, 151.0, 84.0)]);
}

#[test]
fn bottom_edge_stays_bottom_and_honours_position() {
    let rect = window_rect_for_edge(
        DockEdge::Bottom,
        &monitor(),
        DockPosition::Right,
        600.0,
        60.0,
        12,
        false,
    );
    assert_eq!(rect, (1920 - 600 - 12, 1020, 600, 60));
    let rect = window_rect_for_edge(
        DockEdge::Bottom,
        &monitor(),
        DockPosition::Left,
        600.0,
        60.0,
        12,
        false,
    );
    assert_eq!(rect.0, 12);
}

#[test]
fn display_dock_scale_composes_with_dpi_without_scaling_physical_origin() {
    use crate::dock::monitors::display_dock_dpi_scale;

    let mut display = monitor();
    display.left = -1920;
    display.right = 0;
    display.dpi_scale = 1.5;
    let mut settings = DockSettings::default();
    settings.set_display_dock_scale(&display.device_name, 0.5);

    let dock_scale = display_dock_dpi_scale(&display, &settings);
    assert!((dock_scale - 0.75).abs() < f32::EPSILON);

    let rect = window_rect_for_edge(
        DockEdge::Bottom,
        &MonitorInfo {
            dpi_scale: dock_scale,
            ..display.clone()
        },
        DockPosition::Center,
        600.0,
        60.0,
        12,
        false,
    );
    assert_eq!(rect, (-1185, 1035, 450, 45));
}

#[test]
fn display_dock_scale_preserves_each_dock_edge_geometry() {
    let mut display = monitor();
    display.dpi_scale = 1.25 * 1.5;

    let bottom = window_rect_for_edge(
        DockEdge::Bottom,
        &display,
        DockPosition::Center,
        600.0,
        60.0,
        12,
        false,
    );
    assert_eq!(bottom.1 + bottom.3, display.bottom);

    let left = window_rect_for_edge(
        DockEdge::Left,
        &display,
        DockPosition::Center,
        600.0,
        60.0,
        12,
        false,
    );
    assert_eq!(left.0, display.left + 12);

    let right = window_rect_for_edge(
        DockEdge::Right,
        &display,
        DockPosition::Center,
        600.0,
        60.0,
        12,
        false,
    );
    assert_eq!(right.0 + right.2, display.right - 12);
}

#[test]
fn full_width_side_dock_fills_monitor_height() {
    let rect = window_rect_for_edge(
        DockEdge::Left,
        &monitor(),
        DockPosition::Center,
        700.0,
        60.0,
        12,
        true,
    );
    assert_eq!(rect.1, 12);
    assert_eq!(rect.3, 1080 - 24);
}

#[test]
fn bounce_direction_points_inward_on_every_edge() {
    assert_eq!(bounce_direction(DockEdge::Bottom), -1.0);
    assert_eq!(bounce_direction(DockEdge::Left), 1.0);
    assert_eq!(bounce_direction(DockEdge::Right), -1.0);
    // Inward is always the opposite of the side auto-hide leaves through.
    for edge in [DockEdge::Bottom, DockEdge::Left, DockEdge::Right] {
        assert!(bounce_direction(edge) * hide_offset(edge, 60.0) < 0.0);
    }
}

#[test]
fn wheel_scroll_direction_matches_reference_on_every_edge() {
    let step = 40.0;
    assert!(wheel_to_axis_delta(120, false, DockEdge::Bottom, step) < 0.0);
    assert!(wheel_to_axis_delta(120, false, DockEdge::Left, step) < 0.0);
    assert!(wheel_to_axis_delta(120, false, DockEdge::Right, step) < 0.0);
    // reference applies `offset -= delta / 120 * cell * 2` for both wheel axes.
    assert!(wheel_to_axis_delta(120, true, DockEdge::Left, step) < 0.0);
}

#[test]
fn show_desktop_strip_and_edge_trigger_follow_edge() {
    let m = monitor();
    let bottom = show_desktop_strip_rect(DockEdge::Bottom, m.clone(), 10.0, 66.0, 1.0);
    assert_eq!(bottom, (1910, 1014, 10, 66));
    let left = show_desktop_strip_rect(DockEdge::Left, m.clone(), 10.0, 40.0, 1.0);
    assert_eq!(left, (0, 1070, 40, 10));
    assert!(is_at_edge_trigger(DockEdge::Left, &m, 3, 500, 1.0));
    assert!(is_at_edge_trigger(DockEdge::Bottom, &m, 900, 1078, 1.0));
    assert!(!is_at_edge_trigger(DockEdge::Right, &m, 900, 500, 1.0));
}

#[test]
fn edge_reveal_excludes_the_first_pixel_of_an_adjacent_monitor() {
    let primary = monitor();
    let left = MonitorInfo {
        left: -1920,
        right: 0,
        ..monitor()
    };
    let above = MonitorInfo {
        top: -1080,
        bottom: 0,
        ..monitor()
    };
    for dpi in [1.0, 1.5, 2.0] {
        assert!(is_at_edge_trigger(DockEdge::Right, &left, -1, 500, dpi));
        assert!(!is_at_edge_trigger(DockEdge::Right, &left, 0, 500, dpi));
        assert!(is_at_edge_trigger(DockEdge::Left, &primary, 0, 500, dpi));
        assert!(is_at_edge_trigger(DockEdge::Bottom, &above, 900, -1, dpi));
        assert!(!is_at_edge_trigger(DockEdge::Bottom, &above, 900, 0, dpi));
        assert!(!is_at_edge_trigger(DockEdge::Bottom, &left, 0, 1079, dpi));
        assert!(!is_at_edge_trigger(DockEdge::Left, &primary, 0, 1080, dpi));
    }
}

#[test]
fn side_dock_height_clamps_to_available_space() {
    let h = side_dock_height_dips(5, 38.0, 12.0, true, 900.0);
    assert!(h > 38.0 * 5.0);
    assert_eq!(side_dock_height_dips(30, 38.0, 12.0, false, 900.0), 900.0);
}

#[test]
fn injected_key_events_are_filtered() {
    assert!(!is_injected_key_event(0));
    assert!(is_injected_key_event(LLKHF_INJECTED));
    assert!(is_injected_key_event(LLKHF_INJECTED | 0x01));
    assert!(!is_injected_key_event(0x08));
}

#[test]
fn win_key_gate_rejects_injected_and_modified_taps() {
    // Gate, injected and modifier are all checked before the hook's flag reset.
    assert!(win_key_reveal_allowed(true, false, false));
    assert!(!win_key_reveal_allowed(true, true, false));
    assert!(!win_key_reveal_allowed(true, false, true));
    assert!(!win_key_reveal_allowed(false, false, false));
    // Alt comes from the hook flags; Ctrl/Shift from GetAsyncKeyState.
    assert!(!win_key_modifier_pressed(0, 0, 0));
    assert!(win_key_modifier_pressed(LLKHF_ALTDOWN, 0, 0));
    assert!(win_key_modifier_pressed(0, -32768, 0));
    assert!(win_key_modifier_pressed(0, 0, -1));
}

#[test]
fn reconcile_pointer_recovers_a_swallowed_mouse_leave() {
    use PointerReconcile::{Leave, None as Nothing, RearmTracking};

    // Pointer left while a modal loop owned the window procedure: the lost
    // WM_MOUSELEAVE must still end the hover and clear the tracking flag.
    assert_eq!(reconcile_pointer_action(true, true, true), Leave);
    // Hover state was already empty, but tracking stayed set: also leave.
    assert_eq!(reconcile_pointer_action(false, true, true), Leave);
    // Pointer still over the dock: the one-shot leave notification was
    // consumed by the modal loop, so re-arm it instead of dropping tracking.
    assert_eq!(reconcile_pointer_action(true, true, false), RearmTracking);
    assert_eq!(reconcile_pointer_action(false, true, false), RearmTracking);
    // Nothing tracked: no work.
    assert_eq!(reconcile_pointer_action(false, false, true), Nothing);
    assert_eq!(reconcile_pointer_action(false, false, false), Nothing);
}

#[test]
fn win_slot_latch_suppresses_only_the_held_digit() {
    let bit = win_slot_latch_bit;
    assert_eq!(bit(u32::from(b'D')), 0, "Win+D has its own latch");
    assert_eq!(bit(0x31), 1 << 1);
    let mut latch = 0u16;
    assert!(!win_slot_is_repeat(latch, 0x31));
    // A dispatched digit repeats until its key-up.
    latch |= bit(0x31);
    assert!(win_slot_is_repeat(latch, 0x31));
    // Another digit is still a fresh press (multi-digit chords).
    assert!(!win_slot_is_repeat(latch, 0x32));
    latch |= bit(0x32);
    assert!(win_slot_is_repeat(latch, 0x31));
    assert!(win_slot_is_repeat(latch, 0x32));
    // Key-up releases exactly one digit.
    latch &= !bit(0x31);
    assert!(!win_slot_is_repeat(latch, 0x31));
    assert!(win_slot_is_repeat(latch, 0x32));
}

#[test]
fn win_b_latches_until_release_independently_of_slot_digits() {
    let b = u32::from(b'B');
    let mut latch = win_slot_latch_bit(b);
    assert!(win_slot_is_repeat(latch, b));
    for digit in 0x30..=0x39 {
        assert!(!win_slot_is_repeat(latch, digit));
        latch |= win_slot_latch_bit(digit);
    }
    latch &= !win_slot_latch_bit(0x31);
    assert!(win_slot_is_repeat(latch, b));
    latch &= !win_slot_latch_bit(b);
    assert!(!win_slot_is_repeat(latch, b));
    assert!(win_slot_is_repeat(latch, 0x30));
    assert!(win_slot_is_repeat(latch, 0x39));
}

#[test]
fn show_desktop_win_d_interception_policy() {
    const D: u32 = 0x44;
    let event = |mode, vk: u32, phase, injected, win_held, modifier| ShowDesktopShortcutEvent {
        mode,
        vk,
        d_vk: D,
        phase,
        injected,
        win_held,
        modifier,
    };
    use ShowDesktopKeyPhase::{Down, Repeat, Up};
    use ShowDesktopMode::{ActiveWindowMonitor, MonitorUnderCursor, WindowsDefault};
    use ShowDesktopShortcutAction::{Dispatch, Pass, SwallowRepeat};
    use opentaskbar_core::settings::ShowDesktopMode;

    // Native mode never owns the key.
    assert_eq!(
        show_desktop_shortcut_decide(event(WindowsDefault, D, Down, false, true, false)),
        Pass
    );
    // Both Win sides are equivalent: only the held modifier matters.
    assert_eq!(
        show_desktop_shortcut_decide(event(MonitorUnderCursor, D, Down, false, true, false)),
        Dispatch
    );
    // Other keys, key-ups, injected events and chords with a modifier pass.
    assert_eq!(
        show_desktop_shortcut_decide(event(MonitorUnderCursor, 0x45, Down, false, true, false)),
        Pass
    );
    assert_eq!(
        show_desktop_shortcut_decide(event(MonitorUnderCursor, D, Up, false, true, false)),
        Pass
    );
    assert_eq!(
        show_desktop_shortcut_decide(event(MonitorUnderCursor, D, Down, true, true, false)),
        Pass
    );
    assert_eq!(
        show_desktop_shortcut_decide(event(MonitorUnderCursor, D, Down, false, true, true)),
        Pass
    );
    assert_eq!(
        show_desktop_shortcut_decide(event(MonitorUnderCursor, D, Down, false, false, false)),
        Pass
    );
    // Auto-repeat of an owned press is swallowed without dispatching again.
    assert_eq!(
        show_desktop_shortcut_decide(event(ActiveWindowMonitor, D, Repeat, false, true, false)),
        SwallowRepeat
    );
}

#[test]
fn show_desktop_win_d_targets_the_configured_monitor() {
    use ShowDesktopMode::{ActiveWindowMonitor, MonitorUnderCursor, Unknown, WindowsDefault};
    use opentaskbar_core::settings::ShowDesktopMode;

    assert_eq!(show_desktop_shortcut_target(WindowsDefault, 1, 2), None);
    assert_eq!(show_desktop_shortcut_target(Unknown, 1, 2), None);
    assert_eq!(
        show_desktop_shortcut_target(MonitorUnderCursor, 1, 2),
        Some(1)
    );
    assert_eq!(
        show_desktop_shortcut_target(ActiveWindowMonitor, 1, 2),
        Some(2)
    );
    // No eligible active window: the cursor monitor is the fallback.
    assert_eq!(
        show_desktop_shortcut_target(ActiveWindowMonitor, 1, 0),
        Some(1)
    );
    // Unresolvable positions stay 0: the receiving dock uses its own monitor.
    assert_eq!(
        show_desktop_shortcut_target(MonitorUnderCursor, 0, 0),
        Some(0)
    );
}

#[test]
fn show_desktop_sessions_are_restored_only_when_interception_stops() {
    use opentaskbar_core::settings::ShowDesktopMode::{
        ActiveWindowMonitor, MonitorUnderCursor, Unknown, WindowsDefault,
    };

    // Leaving interception strands our minimized windows behind native Win+D.
    assert!(show_desktop_mode_change_needs_restore(
        MonitorUnderCursor,
        WindowsDefault
    ));
    assert!(show_desktop_mode_change_needs_restore(
        ActiveWindowMonitor,
        WindowsDefault
    ));
    assert!(show_desktop_mode_change_needs_restore(
        MonitorUnderCursor,
        Unknown
    ));
    // Sessions stay reachable while interception continues.
    assert!(!show_desktop_mode_change_needs_restore(
        MonitorUnderCursor,
        ActiveWindowMonitor
    ));
    assert!(!show_desktop_mode_change_needs_restore(
        WindowsDefault,
        MonitorUnderCursor
    ));
    assert!(!show_desktop_mode_change_needs_restore(
        WindowsDefault,
        WindowsDefault
    ));
}

#[test]
fn win_tap_buffered_key_decision_table() {
    const LWIN: u32 = 0x5B;
    const RWIN: u32 = 0x5C;
    let event =
        |vk_code, is_win, is_key_down, injected, swallow_eligible, debounce_allowed| WinTapEvent {
            vk_code,
            is_win,
            is_key_down,
            injected,
            time: 40,
            context: WinTapContext {
                swallow_eligible,
                debounce_allowed,
                monitor: 7,
                system_down: false,
            },
        };

    // Alone tap: eligible down swallows and buffers, keyup toggles.
    let mut state = None;
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, true, false, true, false)),
        WinTapAction::SwallowDown
    );
    assert_eq!(
        state,
        Some(BufferedWinKey {
            vk_code: LWIN,
            monitor: 7,
            combo_seen: false,
            last_seen: 40,
        })
    );
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, false, false, false, true)),
        WinTapAction::SwallowUpToggle
    );
    assert_eq!(state, None);

    // Auto-repeat of the buffered side keeps swallowing.
    assert_eq!(
        win_tap_decide(&mut state, event(RWIN, true, true, false, true, false)),
        WinTapAction::SwallowDown
    );
    assert_eq!(
        win_tap_decide(&mut state, event(RWIN, true, true, false, false, false)),
        WinTapAction::SwallowDown
    );
    assert_eq!(state.map(|b| b.combo_seen), Some(false));

    // Chord: first other keydown replays the Win down once, later keys pass,
    // and the keyup then passes to pair with the replay.
    assert_eq!(
        win_tap_decide(&mut state, event(0x45, false, true, false, false, false)),
        WinTapAction::InjectWinDown
    );
    assert_eq!(state.map(|b| b.combo_seen), Some(true));
    assert_eq!(
        win_tap_decide(&mut state, event(0x46, false, true, false, false, false)),
        WinTapAction::Pass
    );
    // An other-key keyup neither clears nor marks the press.
    assert_eq!(
        win_tap_decide(&mut state, event(0x45, false, false, false, false, false)),
        WinTapAction::Pass
    );
    assert_eq!(
        win_tap_decide(&mut state, event(RWIN, true, false, false, false, true)),
        WinTapAction::PassUpAfterInject
    );
    assert_eq!(state, None);

    // The opposite Win side counts as a chord candidate, not a tap end.
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, true, false, true, false)),
        WinTapAction::SwallowDown
    );
    assert_eq!(
        win_tap_decide(&mut state, event(RWIN, true, true, false, false, false)),
        WinTapAction::InjectWinDown
    );
    assert_eq!(
        win_tap_decide(&mut state, event(RWIN, true, false, false, false, true)),
        WinTapAction::Pass
    );
    assert_eq!(state.map(|b| b.vk_code), Some(LWIN));
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, false, false, false, true)),
        WinTapAction::PassUpAfterInject
    );

    // Debounce-rejected alone tap replays the down and passes the keyup.
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, true, false, true, false)),
        WinTapAction::SwallowDown
    );
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, false, false, false, false)),
        WinTapAction::InjectWinDownAndPassUp
    );
    assert_eq!(state, None);

    // Without eligibility nothing is buffered: plain passthrough.
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, true, false, false, false)),
        WinTapAction::Pass
    );
    assert_eq!(state, None);
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, false, false, false, true)),
        WinTapAction::Pass
    );

    // Injected events never buffer, mark a chord, or end a press (this is
    // what keeps the replayed synthetic Win down from looping).
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, true, true, true, true)),
        WinTapAction::Pass
    );
    assert_eq!(state, None);
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, true, false, true, false)),
        WinTapAction::SwallowDown
    );
    assert_eq!(
        win_tap_decide(&mut state, event(0x45, false, true, true, false, false)),
        WinTapAction::Pass
    );
    assert_eq!(state.map(|b| b.combo_seen), Some(false));
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, true, true, false, false)),
        WinTapAction::Pass
    );
    assert_eq!(
        win_tap_decide(&mut state, event(LWIN, true, false, true, false, true)),
        WinTapAction::Pass
    );
    assert_eq!(state.map(|b| b.vk_code), Some(LWIN));
}

#[test]
fn a_win_keyup_is_never_swallowed_once_the_system_saw_the_keydown() {
    // A hook call past its time limit does not swallow: the system took the
    // down. Swallowing the up as well would leave Win held for every app.
    let event = |is_key_down, time, system_down| WinTapEvent {
        vk_code: 0x5B,
        is_win: true,
        is_key_down,
        injected: false,
        time,
        context: WinTapContext {
            swallow_eligible: is_key_down,
            debounce_allowed: true,
            monitor: 7,
            system_down,
        },
    };
    for (system_down, answer) in [
        (true, WinTapAction::Pass),
        (false, WinTapAction::SwallowUpToggle),
    ] {
        let mut state = None;
        assert_eq!(
            win_tap_decide(&mut state, event(true, 0, false)),
            WinTapAction::SwallowDown
        );
        assert_eq!(
            win_tap_decide(&mut state, event(false, 90, system_down)),
            answer
        );
        assert_eq!(state, None);
    }
}

#[test]
fn a_silent_buffered_win_press_counts_as_lost() {
    let press = |combo_seen, last_seen| BufferedWinKey {
        vk_code: 0x5B,
        monitor: 7,
        combo_seen,
        last_seen,
    };
    // Repeats prove that the key is held, also with slow accessibility rates.
    assert!(!win_press_lost(press(false, 1_000), false, 3_000));
    assert!(win_press_lost(press(false, 1_000), false, 4_001));
    // A held chord stops repeating: only the system state can end it, and the
    // replayed down needs a moment to arrive there.
    assert!(!win_press_lost(press(true, 1_000), true, 600_000));
    assert!(!win_press_lost(press(true, 1_000), false, 1_500));
    assert!(win_press_lost(press(true, 1_000), false, 2_001));
    // The tick wraps, and an event may carry an older time than the last one.
    assert!(!win_press_lost(press(false, u32::MAX - 100), false, 100));
    assert!(!win_press_lost(press(false, 1_000), false, 990));

    // Auto-repeat renews the press.
    let mut state = Some(press(false, 1_000));
    let repeat = WinTapEvent {
        vk_code: 0x5B,
        is_win: true,
        is_key_down: true,
        injected: false,
        time: 5_000,
        context: WinTapContext {
            swallow_eligible: false,
            debounce_allowed: false,
            monitor: 0,
            system_down: false,
        },
    };
    assert_eq!(
        win_tap_decide(&mut state, repeat),
        WinTapAction::SwallowDown
    );
    assert_eq!(state, Some(press(false, 5_000)));
}

#[test]
fn win_key_reveal_gate_decision_table() {
    // Fullscreen apps suppress the dock in every AutoHideMode, including the
    // default Disabled, so the Win-key reveal must stay available there too.
    assert!(win_key_reveal_enabled(true, AutoHideMode::Always));
    assert!(win_key_reveal_enabled(true, AutoHideMode::Smart));
    assert!(win_key_reveal_enabled(true, AutoHideMode::Disabled));
    assert!(!win_key_reveal_enabled(false, AutoHideMode::Always));
    assert!(!win_key_reveal_enabled(false, AutoHideMode::Smart));
    assert!(!win_key_reveal_enabled(false, AutoHideMode::Disabled));
}

#[test]
fn start_menu_hide_fallback_waits_for_a_failed_anchor_attempt() {
    assert!(start_menu_hide_fallback(
        true,
        false,
        false,
        AutoHideMode::Always
    ));
    assert!(!start_menu_hide_fallback(
        true,
        true,
        false,
        AutoHideMode::Always
    ));
    // An attempt still running (~800 ms) must not flicker the dock.
    assert!(!start_menu_hide_fallback(
        true,
        false,
        true,
        AutoHideMode::Always
    ));
    assert!(!start_menu_hide_fallback(
        true,
        false,
        false,
        AutoHideMode::Disabled
    ));
    assert!(!start_menu_hide_fallback(
        false,
        false,
        false,
        AutoHideMode::Smart
    ));
}

#[test]
fn start_menu_sequence_pending_anchored_close_reopen_never_flickers() {
    // UNCLOAKED arrives while the reposition worker is still in flight.
    let pending = start_menu_hide_fallback(true, false, true, AutoHideMode::Always);
    assert!(!pending, "dock must stay put during the ~800 ms attempt");
    // Worker succeeded: anchored, still no hide.
    assert!(!start_menu_hide_fallback(
        true,
        true,
        false,
        AutoHideMode::Always
    ));
    // Attempt completed without anchoring: genuine overlap risk, hide.
    assert!(start_menu_hide_fallback(
        true,
        false,
        false,
        AutoHideMode::Always
    ));
    // Cloak closes Start; the next reopen is pending again, not a hide.
    assert!(!start_menu_hide_fallback(
        false,
        false,
        false,
        AutoHideMode::Always
    ));
    assert!(!start_menu_hide_fallback(
        true,
        false,
        true,
        AutoHideMode::Smart
    ));
}

#[test]
fn start_button_anchor_scales_with_dpi() {
    let window = (100, 900, 800, 1000);
    let button = (20.0, 4.0, 50.0, 40.0);
    assert_eq!(
        anchor_from_window_rect(window, button, 1.0),
        (120, 904, 150, 940)
    );
    assert_eq!(
        anchor_from_window_rect(window, button, 2.0),
        (140, 908, 200, 980)
    );
    // Negative X monitors are preserved by the window origin.
    assert_eq!(
        anchor_from_window_rect((-1920, 900, -1200, 1000), button, 1.0),
        (-1900, 904, -1870, 940)
    );
}

#[test]
fn secondary_shelf_reservation_matches_reference() {
    assert!(needs_own_shelf(0, 1.0, 66.0));
    assert!(!needs_own_shelf(66, 1.0, 66.0));
    assert!(needs_own_shelf(66, 2.0, 66.0));
    assert_eq!(missing_shelf_pixels(66.0, 54, 1.0), 12);
    assert_eq!(missing_shelf_pixels(66.0, 132, 2.0), 0);
    assert_ne!(appbar_position_flags(DockEdge::Bottom) & 0x0040, 0x0040);
    assert_ne!(appbar_position_flags(DockEdge::Left) & 0x0040, 0);
}

#[test]
fn secondary_layout_prefers_light_strip() {
    let mut settings = DockSettings::default();
    assert_eq!(
        secondary_layout(&settings, true),
        SecondaryLayout::PrimaryDock
    );
    assert_eq!(
        secondary_layout(&settings, false),
        SecondaryLayout::LightStrip
    );
    settings.show_on_all_monitors = false;
    assert_eq!(secondary_layout(&settings, false), SecondaryLayout::Hidden);
}

#[test]
fn raised_cosine_falloff_is_c1_and_bounded() {
    assert_eq!(compute_falloff(0.0, 100.0), 1.0);
    assert_eq!(compute_falloff(100.0, 100.0), 0.0);
    assert_eq!(compute_falloff(150.0, 100.0), 0.0);
    assert!((compute_falloff(50.0, 100.0) - 0.5).abs() < 0.0001);
    assert_eq!(compute_falloff(10.0, 0.0), 0.0);
}

#[test]
fn no_overlap_max_scale_never_exceeds_configured() {
    let max = compute_no_overlap_max_scale(45.0, 38.0, 1.5);
    assert!((1.08..=1.5).contains(&max));
    assert_eq!(compute_no_overlap_max_scale(45.0, 38.0, 1.0), 1.0);
    assert_eq!(compute_no_overlap_max_scale(0.0, 38.0, 1.5), 1.0);
}

#[test]
fn constrained_hover_preserves_icon_spacing_between_centers() {
    let mut settings = DockSettings {
        size: DockSize::Medium,
        dock_icon_scale: 1.2,
        dock_icon_padding: -16,
        magnification_enabled: true,
        magnification_expands_dock: false,
        animations_enabled: true,
        ..DockSettings::default()
    };
    settings.icon_animations.magnify_size = Some(150);
    let peak =
        crate::dock::slots::profile_max_scale_with_animations(&settings, &settings.icon_animations);
    for (padding, reach) in [(-16, 100), (-9, 200), (0, 200)] {
        settings.dock_icon_padding = padding;
        settings.icon_animations.magnify_range = reach;
        let profile = size_profile(&settings);
        let stride = profile.cell + slot_gap(&settings);
        let budget = capture_expansion_budget(stride, profile.icon, peak, 0.0, 0.0, 0.0, peak);
        let target = |center| {
            fisheye_target_scale(
                &settings,
                Some(stride * 0.5),
                center,
                budget.effective_max_scale,
                budget.fraction,
            )
        };
        let gap = stride - profile.icon * (target(0.0) + target(stride)) * 0.5;
        assert!(gap >= MIN_ICON_SEPARATION_DIPS - 1e-4, "{padding}: {gap}");
        if padding == 0 {
            assert!(target(0.0) > 1.0);
        }
        let free = capture_expansion_budget(stride, profile.icon, peak, 500.0, 0.0, 0.0, peak);
        assert_eq!(free.effective_max_scale, peak);
    }
}

#[test]
fn no_overlap_max_scale_handles_small_peaks_and_non_finite_values() {
    // Regression test for #653: peaks in (1.0, 1.08) previously inverted
    // clamp(1.08, configured_max) and panicked on hover.
    for peak in [1.01_f32, 1.04, 1.07, 1.08] {
        let result = compute_no_overlap_max_scale(45.0, 38.0, peak);
        assert!(result.is_finite());
        assert!((1.0..=peak).contains(&result));
    }
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        assert_eq!(compute_no_overlap_max_scale(45.0, 38.0, invalid), 1.0);
    }
}

#[test]
fn no_overlap_max_scale_survives_a_peak_below_the_default_floor() {
    // #653: `(1.0 + delta).clamp(1.08, configured_max)` ters sınırlarla
    // panikliyordu: configured_max 1.0..1.08 aralığındayken min > max olur
    // (MagnifySize 101..107). Her değer sonlu ve [1.0, configured_max]
    // içinde kalmalı.
    for configured in [1.001, 1.01, 1.05, 1.079, 1.08] {
        let max = compute_no_overlap_max_scale(45.0, 38.0, configured);
        assert!(max.is_finite(), "{configured} -> {max}");
        assert!((1.0..=configured).contains(&max), "{configured} -> {max}");
        // Aynı tepe değeri hover bütçesi yolundan (capture_expansion_budget ->
        // compute_effective_max_scale -> compute_no_overlap_max_scale) da
        // paniklememeli.
        let budget = capture_expansion_budget(40.0, 34.0, configured, 500.0, 100.0, 0.0, 2.0);
        assert!(budget.effective_max_scale.is_finite());
        assert!(budget.effective_max_scale <= configured);
    }
}

#[test]
fn no_overlap_max_scale_follows_the_real_magnify_size_setting() {
    // #653 REV-MAG-001: drive the hover budget from the real `MagnifySize`
    // setting instead of a hand-picked `configured_max`, so a broken
    // setting -> peak mapping fails here too.
    let mut settings = DockSettings::default();
    for percent in 101..=107 {
        settings.icon_animations.magnify_size = Some(percent);
        let configured = crate::dock::slots::profile_max_scale_with_animations(
            &settings,
            &settings.icon_animations.sanitized(),
        );
        assert!(
            (configured - percent as f32 / 100.0).abs() < 1e-6,
            "{percent} -> {configured}"
        );
        assert!(configured < 1.08, "{percent} -> {configured}");
        // No panic is the primary check: the old inverted clamp panicked for
        // every peak in (1.0, 1.08). The budget must stay within the peak.
        let budget = capture_expansion_budget(40.0, 34.0, configured, 500.0, 100.0, 0.0, 2.0);
        assert!(
            budget.effective_max_scale.is_finite(),
            "{percent} -> {}",
            budget.effective_max_scale
        );
        assert!(
            budget.effective_max_scale <= configured,
            "{percent} -> {}",
            budget.effective_max_scale
        );
    }
}

#[test]
fn expansion_budget_is_continuous_under_overflow() {
    assert_eq!(free_expansion(100.0, 20.0, 0.0), 80.0);
    assert!((free_expansion(100.0, 20.0, 10.0) - 70.5).abs() < 0.001);
    assert_eq!(compute_expansion_fraction(40.0, 1.5, 0.0), 0.0);
    let budget = capture_expansion_budget(40.0, 34.0, 1.5, 500.0, 100.0, 0.0, 1.35);
    assert!(budget.effective_max_scale <= 1.35);
    assert!(compute_effective_max_scale(40.0, 34.0, 1.5, 0.0) <= 1.5);
}

#[test]
fn slot_extras_never_exceed_budget() {
    let extras = compute_slot_extras(&[1.5, 1.25, 1.0], &[40.0, 40.0, 40.0], 10.0);
    assert!(extras.iter().sum::<f32>() <= 10.0001);
    assert!(extras[0] > extras[1]);
    assert_eq!(
        extras,
        crate::dock::layout::compute_uniform_slot_extras(&[1.5, 1.25, 1.0], 40.0, 10.0)
    );
    assert_eq!(compute_slot_extras(&[1.5], &[40.0], 0.0), vec![0.0]);
    assert!(compute_safe_lift(1.5, 1.5, 40.0, 24.0) >= 0.0);
    assert!(compute_preview_clearance(40.0, 1.5) > 0.0);
}

#[test]
fn safe_lift_peaks_at_max_lift_and_respects_headroom() {
    assert_eq!(MAX_LIFT_DIPS, 4.0);
    assert_eq!(compute_safe_lift(1.5, 1.5, 40.0, 40.0), 4.0);
    assert!((compute_safe_lift(1.25, 1.5, 40.0, 40.0) - 2.0).abs() < 0.0001);
    assert_eq!(compute_safe_lift(1.0, 1.5, 40.0, 40.0), 0.0);
    // 40 DIP icon at 1.5x grows 20 DIP, leaving 2 DIP of a 23 DIP headroom.
    assert_eq!(compute_safe_lift(1.5, 1.5, 40.0, 23.0), 2.0);
    assert_eq!(compute_safe_lift(1.5, 1.5, 40.0, 10.0), 0.0);
    // Preview clearance reserves the same peak lift: 20 + 4 + 10 - 18.
    assert_eq!(compute_preview_clearance(40.0, 1.5), 16.0);
}

const SPRING_PRESETS: [(&str, ScalarSpringParams); 8] = [
    ("press_down", SPRING_PRESS_DOWN),
    ("press_release", SPRING_PRESS_RELEASE),
    ("slide", SPRING_SLIDE),
    ("hide_reveal", SPRING_HIDE_REVEAL),
    ("hide_tuck", SPRING_HIDE_TUCK),
    ("indicator_presence", SPRING_INDICATOR_PRESENCE),
    ("indicator_active", SPRING_INDICATOR_ACTIVE),
    ("trailing_hover", SPRING_TRAILING_HOVER),
];

fn assert_in_bounds(value: f32, vel: f32, params: ScalarSpringParams) {
    assert!(value.is_finite() && vel.is_finite(), "{value} {vel}");
    assert!(
        (params.min_bound..=params.max_bound).contains(&value),
        "{value} outside {params:?}"
    );
}

#[test]
fn every_spring_preset_settles_exactly_within_120_frames() {
    for (name, params) in SPRING_PRESETS {
        let mid = (params.min_bound + params.max_bound) * 0.5;
        for (start, target) in [
            (params.min_bound, params.max_bound),
            (params.max_bound, params.min_bound),
            (params.min_bound, mid),
            (params.max_bound, mid),
        ] {
            let (mut value, mut vel) = (start, 0.0);
            let mut moving = true;
            for frame in 0..120 {
                moving = step_scalar_spring(&mut value, &mut vel, target, 1.0 / 60.0, params);
                assert_in_bounds(value, vel, params);
                if !moving {
                    break;
                }
                assert!(frame < 119, "{name} {start}->{target} never settled");
            }
            assert!(!moving, "{name} {start}->{target}");
            assert_eq!(value, target, "{name}");
            assert_eq!(vel, 0.0, "{name}");
            // A settled spring stays settled.
            assert!(!step_scalar_spring(
                &mut value,
                &mut vel,
                target,
                1.0 / 60.0,
                params
            ));
            assert_eq!((value, vel), (target, 0.0), "{name}");
        }
    }
}

#[test]
fn scalar_spring_damping_regimes_and_frame_rate_independence() {
    // Critically damped presets approach from below without overshoot. The
    // auto-hide tuck keeps that regime; the reveal is the shared under-damped
    // `Fluid` tuning and crosses a mid-range target slightly.
    let (mut value, mut vel) = (0.0, 0.0);
    let mut peak = 0.0_f32;
    for _ in 0..120 {
        let moving = step_scalar_spring(&mut value, &mut vel, 0.5, 1.0 / 60.0, SPRING_HIDE_TUCK);
        assert!(value <= 0.5, "{value}");
        if !moving {
            break;
        }
    }
    assert_eq!((value, vel), (0.5, 0.0));
    let (mut value, mut vel) = (0.0, 0.0);
    for _ in 0..120 {
        let moving = step_scalar_spring(&mut value, &mut vel, 0.5, 1.0 / 60.0, SPRING_HIDE_REVEAL);
        peak = peak.max(value);
        if !moving {
            break;
        }
    }
    assert!(peak > 0.501, "Fluid reveal must overshoot: {peak}");
    assert_eq!((value, vel), (0.5, 0.0));
    // The release preset is under-damped: it overshoots, then comes back.
    let (mut value, mut vel) = (0.8, 0.0);
    let mut peak: f32 = value;
    for _ in 0..120 {
        let moving =
            step_scalar_spring(&mut value, &mut vel, 1.0, 1.0 / 60.0, SPRING_PRESS_RELEASE);
        peak = peak.max(value);
        if !moving {
            break;
        }
    }
    assert!(peak > 1.005 && peak <= SPRING_PRESS_RELEASE.max_bound);
    assert_eq!(value, 1.0);
    // Closed form: one 32 ms step equals two 16 ms steps.
    for params in [SPRING_PRESS_RELEASE, SPRING_HIDE_REVEAL] {
        let (mut a, mut a_vel) = (0.8, 0.3);
        let (mut b, mut b_vel) = (0.8, 0.3);
        step_scalar_spring(&mut a, &mut a_vel, 1.0, 0.032, params);
        step_scalar_spring(&mut b, &mut b_vel, 1.0, 0.016, params);
        step_scalar_spring(&mut b, &mut b_vel, 1.0, 0.016, params);
        assert!((a - b).abs() < 0.0001, "{a} {b}");
        assert!((a_vel - b_vel).abs() < 0.001, "{a_vel} {b_vel}");
    }
}

#[test]
fn scalar_spring_bounds_clamp_target_and_stop_outward_velocity() {
    let (mut value, mut vel) = (0.9, 50.0);
    let moving = step_scalar_spring(&mut value, &mut vel, 5.0, 1.0 / 60.0, SPRING_HIDE_REVEAL);
    assert!(!moving);
    assert_eq!((value, vel), (1.0, 0.0));
    // An unreachable target still settles, on the bound.
    let (mut value, mut vel) = (0.5, 0.0);
    let mut frames = 0;
    while step_scalar_spring(&mut value, &mut vel, -3.0, 1.0 / 60.0, SPRING_HIDE_TUCK) {
        frames += 1;
        assert!(frames < 120);
    }
    assert_eq!((value, vel), (0.0, 0.0));
}

#[test]
fn scalar_spring_survives_hostile_input() {
    let hostile = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
    ];
    let steps = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        999.0,
        -1.0,
        0.0,
        1.0 / 60.0,
    ];
    for (_, params) in SPRING_PRESETS {
        for dt in steps {
            for bad in hostile {
                for slot in 0..3 {
                    let mut input = [params.min_bound, 0.0, params.max_bound];
                    input[slot] = bad;
                    let [mut value, mut vel, target] = input;
                    let moving = step_scalar_spring(&mut value, &mut vel, target, dt, params);
                    assert_in_bounds(value, vel, params);
                    if !bad.is_finite() {
                        assert!(!moving);
                        assert_eq!(vel, 0.0);
                    }
                }
            }
            // A bad frame time alone must not break a healthy spring.
            let (mut value, mut vel) = (params.min_bound, 0.0);
            step_scalar_spring(&mut value, &mut vel, params.max_bound, dt, params);
            assert_in_bounds(value, vel, params);
        }
    }
    // A NaN target holds the current value.
    let (mut value, mut vel) = (0.4, 1.0);
    assert!(!step_scalar_spring(
        &mut value,
        &mut vel,
        f32::NAN,
        0.016,
        SPRING_HIDE_REVEAL
    ));
    assert_eq!((value, vel), (0.4, 0.0));
    // Unusable tuning snaps straight to the target.
    for omega in [f32::NAN, f32::INFINITY, 0.0, -5.0] {
        let params = ScalarSpringParams {
            omega,
            ..SPRING_HIDE_REVEAL
        };
        let (mut value, mut vel) = (0.0, 2.0);
        assert!(!step_scalar_spring(
            &mut value, &mut vel, 1.0, 0.016, params
        ));
        assert_eq!((value, vel), (1.0, 0.0));
    }
    let params = ScalarSpringParams {
        zeta: f32::NAN,
        ..SPRING_HIDE_REVEAL
    };
    let (mut value, mut vel) = (0.0, 2.0);
    assert!(!step_scalar_spring(
        &mut value, &mut vel, 1.0, 0.016, params
    ));
    assert_eq!((value, vel), (1.0, 0.0));
}

#[test]
fn scalar_spring_clamps_frame_times_and_defaults_non_finite_times() {
    let step = |dt| {
        let (mut value, mut vel) = (0.0, 0.0);
        let moving = step_scalar_spring(&mut value, &mut vel, 1.0, dt, SPRING_HIDE_REVEAL);
        (value, vel, moving)
    };
    assert_eq!(step(999.0), step(0.05));
    assert_eq!(step(-1.0), step(0.001));
    for dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(step(dt), step(0.016));
    }
}

#[test]
fn scalar_spring_snaps_with_invalid_bounds_or_tolerances() {
    for (min_bound, max_bound) in [
        (f32::NAN, 1.0),
        (0.0, f32::INFINITY),
        (f32::NEG_INFINITY, 1.0),
        (1.0, 0.0),
    ] {
        let params = ScalarSpringParams {
            min_bound,
            max_bound,
            ..SPRING_HIDE_REVEAL
        };
        let (mut value, mut vel) = (0.0, 1.0);
        assert!(!step_scalar_spring(
            &mut value, &mut vel, 0.5, 0.016, params
        ));
        assert_eq!((value, vel), (0.5, 0.0));
        assert!(!step_scalar_spring(
            &mut value,
            &mut vel,
            f32::INFINITY,
            0.016,
            params
        ));
        assert_eq!((value, vel), (f32::MAX, 0.0));
    }
    for (pos_eps, vel_eps) in [(f32::NAN, 0.005), (0.001, -1.0)] {
        let params = ScalarSpringParams {
            pos_eps,
            vel_eps,
            ..SPRING_HIDE_REVEAL
        };
        let (mut value, mut vel) = (0.0, 1.0);
        assert!(!step_scalar_spring(
            &mut value, &mut vel, 0.5, 0.016, params
        ));
        assert_eq!((value, vel), (0.5, 0.0));
    }
}

#[test]
fn launch_bounce_is_two_parabolic_arcs_with_exact_rest() {
    for tau in [
        -1.0,
        0.0,
        1.0,
        2.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        assert_eq!(launch_bounce_dips(tau), 0.0, "{tau}");
    }
    for (apex, expected_height) in [(0.31, 13.0), (0.81, 4.8)] {
        let height = launch_bounce_dips(apex);
        let before = launch_bounce_dips(apex - 0.01);
        let after = launch_bounce_dips(apex + 0.01);
        assert!((height - expected_height).abs() < 0.001);
        assert!(before < height && after < height);
        assert!((before - after).abs() < 0.0001);
    }
    assert_eq!(launch_bounce_dips(0.62), 0.0);
    let mut previous = 0.0;
    for i in 0..=1000 {
        let height = launch_bounce_dips(i as f32 / 1000.0);
        assert!((0.0..=13.0001).contains(&height), "{height}");
        // No jumps: the steepest slope is about 0.084 DIP per 1/1000.
        assert!((height - previous).abs() < 0.15);
        previous = height;
    }
    assert_eq!(previous, 0.0);
}

#[test]
fn restore_hop_is_one_short_arc() {
    for tau in [-0.5, 0.0, 1.0, 1.5, f32::NAN, f32::INFINITY] {
        assert_eq!(restore_hop_dips(tau), 0.0, "{tau}");
    }
    assert_eq!(restore_hop_dips(0.5), 3.0);
    assert!((restore_hop_dips(0.25) - 2.25).abs() < 0.0001);
    assert!((restore_hop_dips(0.75) - 2.25).abs() < 0.0001);
}

#[test]
fn cubic_ease_out_clamps_and_ignores_nan() {
    assert_eq!(cubic_ease_out(-1.0), 0.0);
    assert_eq!(cubic_ease_out(2.0), 1.0);
    assert_eq!(cubic_ease_out(f32::NAN), 0.0);
    assert_eq!(cubic_ease_out(f32::INFINITY), 1.0);
    assert_eq!(cubic_ease_out(f32::NEG_INFINITY), 0.0);
}

#[test]
fn ordering_insertion_has_hysteresis() {
    let slots = [(0.0, 40.0), (49.0, 40.0), (98.0, 40.0)];
    assert_eq!(insertion_index(&slots, 60.0, -1, 0.0), 1);
    assert_eq!(insertion_index(&slots, 60.0, 2, 5.0), 1);
    assert_eq!(insertion_index(&slots, 40.0, 2, 5.0), 1);
    assert_eq!(insertion_index(&slots, 20.0, 0, 0.0), 0);
}

#[test]
fn typed_start_placement_hides_the_start_button() {
    let mut settings = DockSettings::default();
    let order = ["app:a"].map(str::to_owned);
    assert!(
        apply_pinned_groups(&order, &settings)
            .first()
            .is_some_and(|s| s == "start")
    );
    settings.start_placement = StartButtonPlacement::Hidden;
    assert!(
        !apply_pinned_groups(&order, &settings)
            .iter()
            .any(|s| s == "start")
    );
    // Legacy extra key remains a compatible fallback.
    let mut settings = DockSettings::default();
    settings
        .extra
        .insert("StartPlacement".into(), json!("Hidden"));
    assert!(
        !apply_pinned_groups(&order, &settings)
            .iter()
            .any(|s| s == "start")
    );
}

#[test]
fn start_placement_end_and_in_widgets_move_the_token_to_the_trail() {
    let mut settings = DockSettings {
        show_tray_button: true,
        show_recycle_bin: true,
        // This test is about Start placement only; keep the lead group minimal.
        show_search_button: false,
        show_task_view_button: false,
        ..DockSettings::default()
    };
    let order = ["app:a", "widget:clock"].map(str::to_owned);

    settings.start_placement = StartButtonPlacement::Start;
    let head = apply_pinned_groups(&order, &settings);
    assert_eq!(head.first().map(String::as_str), Some("start"));

    settings.start_placement = StartButtonPlacement::End;
    let end = apply_pinned_groups(&order, &settings);
    assert!(end.first().is_none_or(|s| s != "start"));
    assert_eq!(end, ["app:a", "widget:clock", "start", "tray", "bin"]);

    settings.start_placement = StartButtonPlacement::InWidgets;
    let widgets = apply_pinned_groups(&order, &settings);
    assert_eq!(widgets, ["app:a", "widget:clock", "tray", "bin", "start"]);

    // Legacy string values keep working, and unknown strings normalize to
    // the typed field rather than silently dropping the button.
    let mut legacy = DockSettings::default();
    legacy.extra.insert("StartPlacement".into(), json!("End"));
    assert_eq!(
        normalized_start_placement(&legacy),
        StartButtonPlacement::End
    );
    legacy
        .extra
        .insert("StartPlacement".into(), json!("InWidgets"));
    assert_eq!(
        normalized_start_placement(&legacy),
        StartButtonPlacement::InWidgets
    );
    legacy
        .extra
        .insert("StartPlacement".into(), json!("SomethingElse"));
    assert_eq!(
        normalized_start_placement(&legacy),
        StartButtonPlacement::Start
    );
}

/// `DockLayoutChecks` vectors driven through the shipped function, not
/// through a local copy of the grouping rule.
#[test]
fn reference_pinned_group_vectors_call_the_production_function() {
    let mut settings = DockSettings {
        show_tray_button: true,
        show_recycle_bin: true,
        ..DockSettings::default()
    };
    settings
        .extra
        .insert("ShowSearchButton".into(), json!(true));
    settings
        .extra
        .insert("ShowTaskViewButton".into(), json!(true));

    let cases: [(&[&str], &[&str]); 3] = [
        (
            &[
                "app:b", "bin", "search", "app:a", "tray", "start", "taskview",
            ],
            &[
                "start", "search", "taskview", "app:b", "app:a", "tray", "bin",
            ],
        ),
        (
            &["bin", "app:x", "tray", "start"],
            &["start", "search", "taskview", "app:x", "tray", "bin"],
        ),
        (
            &["app:a", "widget:clock"],
            &[
                "start",
                "search",
                "taskview",
                "app:a",
                "widget:clock",
                "tray",
                "bin",
            ],
        ),
    ];
    for (input, expected) in cases {
        let order: Vec<String> = input.iter().map(|token| (*token).to_owned()).collect();
        let expected: Vec<String> = expected.iter().map(|token| (*token).to_owned()).collect();
        assert_eq!(apply_pinned_groups(&order, &settings), expected);
    }

    // Mirrored input keeps the same group edges; the flags decide presence.
    let mirrored: Vec<String> = ["start", "tray", "app:x", "bin"]
        .iter()
        .map(|token| (*token).to_owned())
        .collect();
    let applied = apply_pinned_groups(&mirrored, &settings);
    assert_eq!(applied.first().map(String::as_str), Some("start"));
    assert_eq!(applied.last().map(String::as_str), Some("bin"));

    settings
        .extra
        .insert("ShowSearchButton".into(), json!(false));
    settings
        .extra
        .insert("ShowTaskViewButton".into(), json!(false));
    let applied = apply_pinned_groups(&mirrored, &settings);
    assert!(!applied.iter().any(|token| token == "search"));
    assert!(!applied.iter().any(|token| token == "taskview"));
}

#[test]
fn move_visible_item_keeps_hidden_items_in_place() {
    let saved = [
        "app:a",
        "app:closed",
        "widget:clock",
        "widget:disabled",
        "app:b",
    ]
    .map(str::to_owned);
    let shown = ["app:a", "widget:clock", "app:b"].map(str::to_owned);
    let moved = move_visible_item(&saved, &shown, "widget:clock", 0);
    assert_eq!(
        moved,
        [
            "widget:clock",
            "app:closed",
            "app:a",
            "widget:disabled",
            "app:b"
        ]
    );
    assert_eq!(move_visible_item(&saved, &saved, "nope", 0), saved);
}

#[test]
fn newly_opened_app_is_saved_beside_its_neighbor_not_behind_a_hidden_widget() {
    // Media is hidden while no music plays; a newly opened game shows up
    // after the other apps and the user drags something to save the order.
    let saved = ["app:a", "app:b", "widget:media", "widget:clock"].map(str::to_owned);
    let shown = ["app:a", "app:b", "app:game", "widget:clock"].map(str::to_owned);
    let order = move_visible_item(&saved, &shown, "app:a", 2);
    assert_eq!(
        order,
        ["app:b", "app:a", "app:game", "widget:media", "widget:clock"]
    );
    // When music starts, the game stays among the apps.
    let cell = |index, token: &str, x: f32| ContentCell {
        item: if token.starts_with("widget:") {
            ContentItem::Widget(index)
        } else {
            ContentItem::App(index)
        },
        token: token.to_owned(),
        rect: (x, 0.0, x + 10.0, 10.0),
        axis: DockAxis::Horizontal,
    };
    let cells = vec![
        cell(0, "app:a", 0.0),
        cell(1, "app:b", 10.0),
        cell(2, "app:game", 20.0),
        cell(0, "widget:media", 30.0),
        cell(1, "widget:clock", 40.0),
    ];
    let placed: Vec<_> = ordered_content_cells(cells, &order)
        .into_iter()
        .map(|cell| cell.token)
        .collect();
    assert_eq!(
        placed,
        ["app:b", "app:a", "app:game", "widget:media", "widget:clock"]
    );

    // A new item that leads the strip goes before the first visible item.
    let order = move_visible_item(
        &["widget:hidden".to_owned(), "app:a".to_owned()],
        &["app:new".to_owned(), "app:a".to_owned()],
        "app:a",
        1,
    );
    assert_eq!(order, ["widget:hidden", "app:new", "app:a"]);
}

#[test]
fn quoted_arguments_follow_windows_argv_rules() {
    let args = [
        "C:\\Program Files\\App.exe".to_owned(),
        "say \"hi\"".to_owned(),
        "".to_owned(),
    ];
    assert_eq!(
        build_quoted_arguments(&args),
        "\"C:\\Program Files\\App.exe\" \"say \\\"hi\\\"\" \"\""
    );
    assert_eq!(build_quoted_arguments(&["plain".to_owned()]), "plain");
}

#[test]
fn stack_preview_badge_and_drop_rules() {
    let cells = folder_stack_preview_cells(10);
    assert_eq!(cells.len(), 8);
    assert_eq!(cells[3], (3, 0));
    assert_eq!(cells[4], (0, 1));
    assert_eq!(stack_badge_text(0), "");
    assert_eq!(stack_badge_text(3), "+3");
    assert!(is_stack_visible_file("report.pdf"));
    assert!(!is_stack_visible_file("movie.crdownload"));
    assert!(!is_stack_visible_file("part.part"));
    assert!(drop_targets_recycle_bin(true, &["a.txt".into()]));
    assert!(!drop_targets_recycle_bin(false, &["a.txt".into()]));
}

#[test]
fn group_helpers_report_live_count_and_reorder() {
    let members = ["explorer.exe", "wt.exe", "code.exe"]
        .map(str::to_owned)
        .to_vec();
    let running = ["WT.EXE".to_owned(), "code.exe".to_owned()];
    assert_eq!(group_live_count(&members, &running), 2);
    assert_eq!(
        group_reorder(&members, 2, 0),
        ["code.exe", "explorer.exe", "wt.exe"]
    );
    assert_eq!(group_reorder(&members, 0, 9), members);
}

#[test]
fn cubic_ease_and_auto_hide_guard() {
    assert_eq!(cubic_ease_out(0.0), 0.0);
    assert_eq!(cubic_ease_out(1.0), 1.0);
    assert!(cubic_ease_out(0.5) > 0.5);
    assert!((cubic_ease_in_out(0.5) - 0.5).abs() < 0.0001);
    assert!(!revealed_guard_should_hide(
        AutoHideMode::Always,
        false,
        false,
        false,
        false,
        false,
        true
    ));
    assert!(revealed_guard_should_hide(
        AutoHideMode::Always,
        false,
        false,
        false,
        false,
        false,
        false
    ));
    assert!(revealed_guard_should_hide(
        AutoHideMode::Smart,
        false,
        false,
        true,
        false,
        false,
        false
    ));
    assert!(!revealed_guard_should_hide(
        AutoHideMode::Smart,
        false,
        false,
        false,
        false,
        false,
        false
    ));
}

#[test]
fn keyboard_content_focus_follows_mixed_order_and_skips_shell_controls() {
    let make = |item, token: &str| ContentCell {
        item,
        token: token.to_owned(),
        rect: (0.0, 0.0, 40.0, 40.0),
        axis: DockAxis::Horizontal,
    };
    let cells = [
        make(ContentItem::Start, "start"),
        make(ContentItem::App(0), "app:one"),
        make(ContentItem::Widget(0), "widget:clock"),
        make(ContentItem::Stack(0), "stack:documents"),
        make(ContentItem::Tray, "tray-group"),
    ];

    assert_eq!(next_keyboard_focus_cell_index(&cells, None, false), Some(1));
    assert_eq!(
        next_keyboard_focus_cell_index(&cells, Some("app:one"), false),
        Some(2)
    );
    assert_eq!(
        next_keyboard_focus_cell_index(&cells, Some("widget:clock"), false),
        Some(3)
    );
    assert_eq!(
        next_keyboard_focus_cell_index(&cells, Some("stack:documents"), true),
        Some(2)
    );
    assert_eq!(
        next_keyboard_focus_cell_index(&cells, Some("stack:documents"), false),
        None
    );
    assert_eq!(
        next_keyboard_focus_cell_index(&cells, Some("app:removed"), false),
        Some(1)
    );
}

#[test]
fn overlap_scan_throttle_decision_table() {
    let now = Instant::now();
    // With no prior scan the first request (dirty or the initial periodic
    // deadline) is due; a scan still needs an actual request.
    assert!(overlap_scan_due(None, false, true, now));
    assert!(overlap_scan_due(None, true, false, now));
    assert!(overlap_scan_due(None, true, true, now));
    assert!(!overlap_scan_due(None, false, false, now));
    // A real shell/foreground change (dirty) may NEVER bypass the 1 s minimum.
    assert!(!overlap_scan_due(
        Some(now - Duration::from_millis(100)),
        true,
        true,
        now
    ));
    assert!(!overlap_scan_due(
        Some(now - Duration::from_millis(999)),
        true,
        false,
        now
    ));
    // A periodic deadline is equally throttled.
    assert!(!overlap_scan_due(
        Some(now - Duration::from_millis(200)),
        false,
        true,
        now
    ));
    // At the deadline either a dirty request or the periodic tick scans once.
    assert!(overlap_scan_due(
        Some(now - OVERLAP_SCAN_MIN_INTERVAL),
        false,
        true,
        now
    ));
    assert!(overlap_scan_due(
        Some(now - Duration::from_secs(2)),
        true,
        false,
        now
    ));
}

#[test]
fn animation_request_rate_limit_decision_table() {
    let now = Instant::now();
    assert!(animation_request_due(None, now));
    assert!(!animation_request_due(
        Some(now - Duration::from_millis(1)),
        now
    ));
    assert!(!animation_request_due(
        Some(now - Duration::from_millis(7)),
        now
    ));
    assert!(animation_request_due(
        Some(now - ANIMATION_REQUEST_MIN_INTERVAL),
        now
    ));
    assert!(animation_request_due(
        Some(now - Duration::from_millis(100)),
        now
    ));
}

/// Pure decision table for the animation toggle / VSync chain:
/// (in-app toggle, focus mode, motion pending) -> tick allowed.

#[test]
fn resolve_motion_policy_combines_app_focus_and_os_preference() {
    assert_eq!(resolve_motion_policy(true, false, true), MotionPolicy::Full);
    assert_eq!(
        resolve_motion_policy(true, false, false),
        MotionPolicy::Reduced
    );
    assert_eq!(
        resolve_motion_policy(true, true, true),
        MotionPolicy::Reduced
    );
    assert_eq!(
        resolve_motion_policy(false, false, true),
        MotionPolicy::Reduced
    );
}

#[test]
fn identical_mouse_moves_are_coalesced() {
    let mut last = None;
    assert!(mouse_move_coalesce(&mut last, 120.0, 40.0));
    assert_eq!(last, Some((120.0, 40.0)));
    // A 1000 Hz mouse delivering the same point does no hit-test work.
    assert!(!mouse_move_coalesce(&mut last, 120.0, 40.0));
    assert!(!mouse_move_coalesce(&mut last, 120.0, 40.0));
    assert!(mouse_move_coalesce(&mut last, 120.5, 40.0));
    assert!(mouse_move_coalesce(&mut last, 120.5, 40.5));
    assert_eq!(last, Some((120.5, 40.5)));
}

#[test]
fn hover_session_survives_gaps_but_starts_only_on_artwork() {
    // Nothing is magnified yet: padding next to an icon must not start a session.
    assert!(!hover_session_continues(false, false, true));
    assert!(hover_session_continues(false, true, true));
    // Running session: padding and gaps between icons keep the arch alive...
    assert!(hover_session_continues(true, false, true));
    assert!(hover_session_continues(true, true, true));
    // ...but leaving the app strip still ends it.
    assert!(!hover_session_continues(true, false, false));
}

#[test]
fn deferred_settings_reload_flag_coalesces_and_consumes() {
    let mut pending = false;
    assert!(claim_deferred_reload(&mut pending));
    assert!(pending);
    // Many hover-close events in one frame produce a single posted message.
    assert!(!claim_deferred_reload(&mut pending));
    assert!(!claim_deferred_reload(&mut pending));
    assert!(take_deferred_reload(&mut pending));
    assert!(!pending);
    assert!(!take_deferred_reload(&mut pending));
    // A later change can arm a fresh reload.
    assert!(claim_deferred_reload(&mut pending));
    assert!(take_deferred_reload(&mut pending));
}

#[test]
fn aero_peek_registry_gate_defaults_on_and_explicit_zero_disables() {
    assert!(aero_peek_enabled(None));
    assert!(aero_peek_enabled(Some(1)));
    assert!(aero_peek_enabled(Some(0xffff_ffff)));
    assert!(!aero_peek_enabled(Some(0)));
}

#[test]
fn start_strip_group_comes_from_the_live_pinned_group_policy() {
    let mut settings = DockSettings::default();
    assert_eq!(start_strip_group(&settings), StartStripGroup::Head);
    settings.start_placement = StartButtonPlacement::End;
    assert_eq!(start_strip_group(&settings), StartStripGroup::AfterApps);
    settings.start_placement = StartButtonPlacement::InWidgets;
    assert_eq!(start_strip_group(&settings), StartStripGroup::InWidgets);
    // Legacy extra string drives the same decision.
    let mut legacy = DockSettings::default();
    legacy
        .extra
        .insert("StartPlacement".into(), json!("InWidgets"));
    assert_eq!(start_strip_group(&legacy), StartStripGroup::InWidgets);
    legacy.extra.insert("StartPlacement".into(), json!("End"));
    assert_eq!(start_strip_group(&legacy), StartStripGroup::AfterApps);
}

#[test]
fn start_widget_index_clamps_to_the_widget_strip() {
    let mut settings = DockSettings {
        start_widget_index: 5,
        ..DockSettings::default()
    };
    assert_eq!(resolved_start_widget_index(&settings, 3), 3);
    assert_eq!(resolved_start_widget_index(&settings, 8), 5);
    settings.start_widget_index = -2;
    assert_eq!(resolved_start_widget_index(&settings, 3), 0);
}

#[test]
fn mirror_overrides_light_strip_but_not_single_monitor_mode() {
    let mut settings = DockSettings::default();
    // Default: `mirror_main_dock = true` and `secondary_apps = AllMonitors`
    // so dual/multi-monitor setups match the primary monitor's apps and space.
    assert!(settings.mirror_main_dock);
    assert_eq!(
        secondary_dock_layout(&settings, false),
        SecondaryLayout::PrimaryDock
    );
    assert!(secondary_apps_all_monitors(&settings));

    settings.mirror_main_dock = false;
    assert_eq!(
        secondary_dock_layout(&settings, false),
        SecondaryLayout::LightStrip
    );
    settings.mirror_main_dock = true;
    assert_eq!(
        secondary_dock_layout(&settings, true),
        SecondaryLayout::PrimaryDock
    );
    settings.show_on_all_monitors = false;
    assert_eq!(
        secondary_dock_layout(&settings, false),
        SecondaryLayout::Hidden
    );
    settings.secondary_apps = SecondaryAppScope::CurrentMonitorOnly;
    assert!(!secondary_apps_all_monitors(&settings));
    settings.secondary_apps = SecondaryAppScope::AllMonitors;
    assert!(secondary_apps_all_monitors(&settings));
}

#[test]
fn notification_badges_saturate_at_99() {
    assert_eq!(notification_badge_count(0, 1), 1);
    assert_eq!(notification_badge_count(5, 3), 8);
    assert_eq!(notification_badge_count(98, 5), 99);
    assert_eq!(notification_badge_count(0, 0), 1);
}

#[test]
fn cursor_point_survives_lparam_round_trip() {
    for &(x, y) in &[
        (0, 0),
        (120, 40),
        (-1920, 1080),
        (3839, -12),
        (-32768, 32767),
        (32767, -32768),
        #[cfg(target_pointer_width = "64")]
        (i32::MAX, i32::MIN),
    ] {
        assert_eq!(unpack_cursor_point(pack_cursor_point(x, y)), (x, y));
    }
}

#[test]
fn vsync_repost_is_single_shot() {
    assert!(vsync_repost_allowed(false));
    assert!(!vsync_repost_allowed(true));
}

#[test]
fn window_snapshot_and_widget_refresh_are_throttled() {
    let now = Instant::now();
    assert!(widget_refresh_due(None, now));
    assert!(!widget_refresh_due(
        Some(now - Duration::from_millis(20)),
        now
    ));
    assert!(widget_refresh_due(
        Some(now - WIDGET_REFRESH_MIN_INTERVAL),
        now
    ));
}

#[test]
fn creation_event_arms_a_bounded_follow_up_chain() {
    // Regression: creation events precede visibility/title, so the dock must
    // arm its own short follow-up scan instead of waiting for the 800 ms poll.
    // The old implementation had no timer: `arm` here is the only arming path.
    let mut chain = WindowCreationFollowUp::default();
    assert!(!chain.is_active());
    let first = chain.arm(false).expect("creation must arm a follow-up");
    assert!(chain.is_active());
    assert!(first <= Duration::from_millis(100));
    assert!(first < Duration::from_millis(750));

    // The sequence terminates: each completion yields the next delay, then None.
    let mut delays = vec![first];
    while let Some(next) = chain.on_snapshot() {
        delays.push(next);
    }
    assert!(!chain.is_active());
    assert!(delays.len() >= 2);
    assert!(delays.windows(2).all(|w| w[0] < w[1]), "{delays:?}");
    assert_eq!(chain.on_snapshot(), None);
    // A settled chain does not re-arm when poked again.
    assert_eq!(chain.on_snapshot(), None);
    assert!(!chain.is_active());
}

#[test]
fn creation_bursts_coalesce_into_one_bounded_chain() {
    let mut chain = WindowCreationFollowUp::default();
    for _ in 0..50 {
        // Every creation restarts the same chain instead of stacking timers.
        assert!(chain.arm(false).is_some());
    }
    // `arm` already yielded the first follow-up; each completion yields the next.
    let mut scans = 1;
    while chain.on_snapshot().is_some() {
        scans += 1;
        assert!(scans <= WINDOW_CREATION_FOLLOW_UP_DELAYS.len());
    }
    assert_eq!(scans, WINDOW_CREATION_FOLLOW_UP_DELAYS.len());
}

#[test]
fn creation_follow_up_defers_during_drag_but_never_loops() {
    let mut chain = WindowCreationFollowUp::default();
    chain.arm(false).expect("creation arms a follow-up");
    // A drag lasting the whole chain: each fire re-arms the same step, bounded
    // by the number of delays, and never advances the scan index.
    let mut re_arms = 0;
    while let Some(delay) = chain.on_drag_deferred() {
        assert_eq!(delay, WINDOW_CREATION_FOLLOW_UP_DELAYS[0]);
        assert_eq!(chain.attempt(), 0);
        re_arms += 1;
        assert!(re_arms <= WINDOW_CREATION_FOLLOW_UP_DELAYS.len() + 1);
    }
    assert_eq!(re_arms, WINDOW_CREATION_FOLLOW_UP_DELAYS.len());
    assert!(chain.is_active());
    // Budget spent: the next fire advances (drag ended or not) and the chain
    // still completes its remaining scans.
    assert_eq!(
        chain.on_snapshot(),
        Some(WINDOW_CREATION_FOLLOW_UP_DELAYS[1])
    );
    assert!(chain.is_active());
}

#[test]
fn creation_follow_up_resumes_after_drag_ends() {
    let mut chain = WindowCreationFollowUp::default();
    chain.arm(false).expect("creation arms a follow-up");
    assert!(chain.on_drag_deferred().is_some());
    // Drag ended: the deferred step scans, then the chain advances normally.
    assert_eq!(
        chain.on_snapshot(),
        Some(WINDOW_CREATION_FOLLOW_UP_DELAYS[1])
    );
    assert_eq!(
        chain.current_delay(),
        Some(WINDOW_CREATION_FOLLOW_UP_DELAYS[1])
    );
    assert_eq!(
        chain.on_snapshot(),
        Some(WINDOW_CREATION_FOLLOW_UP_DELAYS[2])
    );
    assert_eq!(chain.on_snapshot(), None);
    assert!(!chain.is_active());
}

#[test]
fn inactive_creation_chain_defers_nothing() {
    let mut chain = WindowCreationFollowUp::default();
    assert_eq!(chain.on_drag_deferred(), None);
    assert_eq!(chain.current_delay(), None);
}

#[test]
fn suspended_dock_arms_no_creation_follow_up() {
    let mut chain = WindowCreationFollowUp::default();
    assert_eq!(chain.arm(true), None);
    assert!(!chain.is_active());
    assert_eq!(chain.on_snapshot(), None);
}

#[test]
fn creation_follow_up_requests_scans_explicitly() {
    // Event-driven follow-ups request scans explicitly; the periodic path is
    // the only one that waits for the reconciliation deadline.
    let now = Instant::now();
    assert!(!window_snapshot_reconcile_due(
        Some(now - Duration::from_millis(10)),
        now
    ));
    assert!(window_snapshot_reconcile_due(
        Some(now - PERIODIC_WINDOW_SNAPSHOT_RECONCILE),
        now
    ));
}

#[test]
fn reference_size_profile_vectors_are_exact() {
    let expected = [
        (48.0, 38.0, 28.0, 16.0, 52.0, 76.0),
        (58.0, 44.0, 34.0, 19.0, 60.0, 84.0),
        (66.0, 50.0, 38.0, 22.0, 68.0, 92.0),
    ];
    for (size, vector) in [DockSize::Compact, DockSize::Medium, DockSize::Large]
        .into_iter()
        .zip(expected)
    {
        let settings = DockSettings {
            size,
            magnification_expands_dock: false,
            ..DockSettings::default()
        };
        let profile = size_profile(&settings);
        assert_eq!(
            (
                profile.shelf,
                profile.cell,
                profile.icon,
                profile.radius,
                profile.secondary_shelf,
                profile.headroom
            ),
            vector
        );
        assert_eq!(
            profile.preview_card,
            if size == DockSize::Large {
                PREVIEW_CARD_LARGE_DIPS
            } else {
                PREVIEW_CARD_DIPS
            }
        );
    }
    let large = DockSettings {
        size: DockSize::Large,
        ..DockSettings::default()
    };
    assert_eq!(size_profile(&large).preview_card, PREVIEW_CARD_LARGE_DIPS);
}

#[test]
fn magnification_expands_dock_removes_headroom() {
    let settings = DockSettings::default();
    // reference #182 default: magnification may expand the dock surface.
    assert!(magnification_expands_dock(&settings));
    assert_eq!(size_profile(&settings).headroom, 0.0);
    let mut fixed = settings.clone();
    fixed.magnification_expands_dock = false;
    assert!(!magnification_expands_dock(&fixed));
    assert!(size_profile(&fixed).headroom > 0.0);
}

#[test]
fn typed_magnification_setting_wins_over_stale_extra_key() {
    let mut settings = DockSettings {
        magnification_expands_dock: false,
        ..DockSettings::default()
    };
    settings
        .extra
        .insert("MagnificationExpandsDock".into(), serde_json::json!(true));
    assert!(!magnification_expands_dock(&settings));
    assert!(size_profile(&settings).headroom > 0.0);

    settings.magnification_expands_dock = true;
    settings
        .extra
        .insert("MagnificationExpandsDock".into(), serde_json::json!(false));
    assert!(magnification_expands_dock(&settings));
    assert_eq!(size_profile(&settings).headroom, 0.0);
}

#[test]
fn wheel_direction_and_step_match_reference() {
    let step = wheel_scroll_step(38.0, 9.0);
    assert_eq!(step, 94.0);
    for edge in [DockEdge::Bottom, DockEdge::Left, DockEdge::Right] {
        assert_eq!(wheel_to_axis_delta(120, false, edge, step), -step);
        assert_eq!(wheel_to_axis_delta(-120, false, edge, step), step);
    }
    assert_eq!(wheel_to_axis_delta(120, true, DockEdge::Bottom, step), step);
    assert!(has_scroll_overflow(0.6));
    assert!(!has_scroll_overflow(0.4));
}

#[test]
fn keyboard_scroll_reveals_the_focused_rect_and_clamps_to_the_range() {
    assert_eq!(
        scroll_offset_for_visible_rect(30.0, 100.0, 40.0, 60.0, 30.0, 70.0),
        30.0
    );
    assert_eq!(
        scroll_offset_for_visible_rect(30.0, 100.0, 20.0, 40.0, 30.0, 70.0),
        20.0
    );
    assert_eq!(
        scroll_offset_for_visible_rect(30.0, 100.0, 60.0, 90.0, 30.0, 70.0),
        50.0
    );
    assert_eq!(
        scroll_offset_for_visible_rect(5.0, 100.0, 20.0, 40.0, 30.0, 70.0),
        0.0
    );
    assert_eq!(
        scroll_offset_for_visible_rect(95.0, 100.0, 160.0, 180.0, 30.0, 70.0),
        100.0
    );
}

#[test]
fn keyboard_focus_uses_the_shared_scroll_range_at_reference_dock_widths() {
    assert_eq!(
        scroll_offset_for_visible_rect(0.0, 0.0, 430.0, 490.0, 0.0, 497.0),
        0.0
    );
    assert_eq!(
        scroll_offset_for_visible_rect(0.0, 0.0, 315.0, 355.0, 0.0, 355.0),
        0.0
    );
    let offset = scroll_offset_for_visible_rect(0.0, 260.0, 450.0, 496.0, 0.0, 236.0);
    assert_eq!(offset, 260.0);
    assert_eq!((450.0 - offset, 496.0 - offset), (190.0, 236.0));
}

#[test]
fn keyboard_scroll_keeps_the_current_offset_for_invalid_or_empty_geometry() {
    assert_eq!(
        scroll_offset_for_visible_rect(35.0, 100.0, f32::NAN, 50.0, 0.0, 80.0),
        35.0
    );
    assert_eq!(
        scroll_offset_for_visible_rect(35.0, 100.0, 20.0, 50.0, 80.0, 80.0),
        35.0
    );
    assert_eq!(
        scroll_offset_for_visible_rect(35.0, 0.0, 20.0, 50.0, 0.0, 80.0),
        0.0
    );
}

#[test]
fn content_alignment_and_gesture_toggles_are_decided_by_policy() {
    assert_eq!(
        content_alignment_offset(500.0, 300.0, DockContentAlignment::Left),
        (0.0, 0.0)
    );
    assert_eq!(
        content_alignment_offset(500.0, 300.0, DockContentAlignment::Center),
        (100.0, 0.0)
    );
    assert_eq!(
        content_alignment_offset(500.0, 300.0, DockContentAlignment::Right),
        (200.0, 0.0)
    );
    assert_eq!(
        content_alignment_offset(500.0, 300.0, DockContentAlignment::Split),
        (0.0, 200.0)
    );
    assert_eq!(
        content_alignment_offset(300.0, 500.0, DockContentAlignment::Center),
        (0.0, 0.0)
    );
}

#[test]
fn single_padding_model_applies_spacing_exactly_once() {
    let mut settings = DockSettings::default();
    for padding in [0, 12] {
        settings.dock_icon_padding = padding;
        let p = padding as f32;
        // The cell stays square; spacing lives only in the gaps.
        assert_eq!(size_profile(&settings).cell, 38.0);
        assert_eq!(slot_gap(&settings), 9.0 + p);
        assert_eq!(shell_gap(&settings), 4.0 + p);
        assert_eq!(widget_gap(&settings), 6.0 + p);
        // One shared section-width primitive for shell/apps/widgets.
        assert_eq!(
            section_width(38.0, slot_gap(&settings), 4),
            152.0 + 3.0 * (9.0 + p)
        );
        assert_eq!(
            content_strip_width(139.0 + 2.0 * p, 152.0, 101.0 + p, 0.0),
            420.0 + 3.0 * p
        );
    }
}

#[test]
fn typed_shell_button_flags_drive_pinned_groups_with_legacy_fallback() {
    let order = ["app:a"].map(str::to_owned);
    let mut settings = DockSettings::default();

    // Typed OFF wins over a stale `extra` key (the #184 side effect).
    settings
        .extra
        .insert("ShowSearchButton".into(), json!(true));
    settings.show_search_button = false;
    let applied = apply_pinned_groups(&order, &settings);
    assert!(!applied.iter().any(|token| token == "search"));

    // Typed ON with no legacy key shows the button.
    settings.extra.remove("ShowSearchButton");
    settings.show_search_button = true;
    assert!(show_search_button(&settings));
    assert!(
        apply_pinned_groups(&order, &settings)
            .iter()
            .any(|token| token == "search")
    );

    // A legacy `extra: false` is still honoured while typed stays at default.
    settings
        .extra
        .insert("ShowSearchButton".into(), json!(false));
    assert!(!show_search_button(&settings));

    settings.show_task_view_button = false;
    assert!(!show_task_view_button(&settings));
    assert!(
        !apply_pinned_groups(&order, &settings)
            .iter()
            .any(|token| token == "taskview")
    );
    assert!(
        !apply_pinned_groups(&order, &settings)
            .iter()
            .any(|token| token == "notifications")
    );

    settings.show_notification_center_button = true;
    assert!(
        apply_pinned_groups(&order, &settings)
            .iter()
            .any(|token| token == "notifications")
    );
}

#[test]
fn shell_fisheye_gate_decision_table_and_spring() {
    let table = [
        (true, true, false, true),
        (true, true, true, false), // Focus Mode suppresses shell magnification
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
    ];
    for (magnification, animations, focus_mode, expected) in table {
        let settings = DockSettings {
            magnification_enabled: magnification,
            animations_enabled: animations,
            focus_mode,
            ..DockSettings::default()
        };
        assert_eq!(fisheye_enabled(&settings), expected);
    }

    let settings = DockSettings {
        magnification_enabled: true,
        animations_enabled: true,
        ..DockSettings::default()
    };
    let centers = [100.0_f32, 400.0, 700.0, 1000.0];
    let targets =
        centers.map(|center| fisheye_target_scale(&settings, Some(100.0), center, 1.5, 1.0));
    assert!(targets[0] > 1.0, "Start hover must magnify the Start glyph");
    assert_eq!(targets[1], 1.0);
    assert_eq!(targets[2], 1.0);
    assert_eq!(targets[3], 1.0);
    let mut scales = [1.0_f32; 4];
    let mut velocities = [0.0_f32; 4];
    let (stiffness, damping) = fisheye_spring_params(true);
    step_shell_spring(
        &mut scales,
        &mut velocities,
        targets,
        1.0 / 60.0,
        1.5,
        stiffness,
        damping,
    );
    assert!(scales[0] > 1.0);
    assert_eq!(scales[1], 1.0);
    assert_eq!(scales[3], 1.0);

    let focus = DockSettings {
        focus_mode: true,
        ..settings.clone()
    };
    let gated = centers.map(|center| fisheye_target_scale(&focus, Some(100.0), center, 1.5, 1.0));
    assert_eq!(gated, [1.0; 4]);
    for _ in 0..120 {
        step_shell_spring(
            &mut scales,
            &mut velocities,
            gated,
            1.0 / 60.0,
            1.5,
            stiffness,
            damping,
        );
    }
    assert!((scales[0] - 1.0).abs() < 0.01);
}

#[test]
fn centered_shell_rect_anchor_comes_from_the_cell_center() {
    for center in [46.0_f32, 70.0, 94.0] {
        let rect = centered_shell_rect(center, 38.0, 960.0, 1004.0);
        assert_eq!((rect.0 + rect.2) * 0.5, center);
        assert_eq!(rect.1, 960.0);
        assert_eq!(rect.2 - rect.0, 38.0);
    }
}

#[test]
fn mirror_dock_overrides_light_strip_but_not_single_monitor_policy() {
    let mut settings = DockSettings {
        show_on_all_monitors: false,
        mirror_main_dock: true,
        ..DockSettings::default()
    };
    assert_eq!(
        secondary_dock_layout(&settings, false),
        SecondaryLayout::Hidden
    );
    settings.show_on_all_monitors = true;
    assert_eq!(
        secondary_dock_layout(&settings, false),
        SecondaryLayout::PrimaryDock
    );
    settings.mirror_main_dock = false;
    assert_eq!(
        secondary_dock_layout(&settings, false),
        SecondaryLayout::LightStrip
    );
    settings
        .extra
        .insert("secondary_light_strip".into(), serde_json::json!(false));
    assert_eq!(
        secondary_dock_layout(&settings, false),
        SecondaryLayout::PrimaryDock
    );
}

#[test]
fn fixed_width_fisheye_never_grows_and_expanding_uses_the_free_room() {
    assert_eq!(fisheye_growth_budget(false, true, 900.0, 600.0), 0.0);
    assert_eq!(fisheye_growth_budget(true, false, 900.0, 600.0), 0.0);
    assert_eq!(fisheye_growth_budget(true, true, 900.0, 600.0), 300.0);
    assert_eq!(fisheye_growth_budget(true, true, 500.0, 600.0), 0.0);

    let stride = 44.0 + 9.0;
    let reserve = fisheye_expansion_reserve_dips(stride, 0.5);
    assert!(reserve >= FULL_ARCH_WEIGHT_SUM * 0.5 * stride * SLOT_EXPANSION_FACTOR);
    assert_eq!(fisheye_expansion_reserve_dips(stride, 0.0), 0.0);

    // A fixed-width dock has no budget, so the peak falls back to the
    // no-overlap scale; an expanding dock with room reaches the configured peak.
    let fixed = capture_expansion_budget(stride, 34.0, 1.5, 0.0, 0.0, 0.0, 1.5);
    assert!(
        (fixed.effective_max_scale - compute_no_overlap_max_scale(stride, 34.0, 1.5)).abs() < 1e-4
    );
    let expanding = capture_expansion_budget(stride, 34.0, 1.5, reserve, 0.0, 0.0, 1.5);
    assert!((expanding.effective_max_scale - 1.5).abs() < 1e-3);
}

#[test]
fn mixed_content_order_preserves_width_and_reserved_start() {
    let make = |item, token: &str, left, width| ContentCell {
        item,
        token: token.to_owned(),
        rect: (left, 0.0, left + width, 40.0),
        axis: DockAxis::Horizontal,
    };
    let cells = vec![
        make(ContentItem::App(0), "app:a", 0.0, 40.0),
        make(ContentItem::Stack(0), "stack:folder", 44.0, 40.0),
        make(ContentItem::Start, "start", 92.0, 40.0),
        make(ContentItem::Widget(0), "widget:Clock", 136.0, 80.0),
    ];
    let order = vec![
        "widget:Clock".to_owned(),
        "stack:folder".to_owned(),
        "app:a".to_owned(),
    ];
    let placed = ordered_content_cells(cells, &order);
    assert_eq!(placed[0].item, ContentItem::Widget(0));
    assert_eq!(placed[1].item, ContentItem::Stack(0));
    assert_eq!(placed[2].item, ContentItem::Start);
    assert_eq!(placed[3].item, ContentItem::App(0));
    assert_eq!(placed[0].rect.0, 0.0);
    assert_eq!(placed[3].rect.2, 216.0);
    assert_eq!(placed[1].rect.0 - placed[0].rect.2, 4.0);
}

#[test]
fn partial_order_places_new_apps_and_folders_before_widgets() {
    let make = |item, token: &str, left| ContentCell {
        item,
        token: token.to_owned(),
        rect: (left, 0.0, left + 40.0, 40.0),
        axis: DockAxis::Horizontal,
    };
    let cells = vec![
        make(ContentItem::App(0), "exe:a.exe", 0.0),
        make(ContentItem::App(1), "b.exe", 44.0),
        make(ContentItem::Stack(0), "stack:docs", 88.0),
        make(ContentItem::Widget(0), "widget:Clock", 132.0),
        make(ContentItem::Widget(1), "widget:Audio", 176.0),
    ];
    let placed = ordered_content_cells(cells, &["Widget:clock".to_owned()]);
    assert_eq!(
        placed.iter().map(|cell| cell.item).collect::<Vec<_>>(),
        [
            ContentItem::App(0),
            ContentItem::App(1),
            ContentItem::Stack(0),
            ContentItem::Widget(0),
            ContentItem::Widget(1),
        ]
    );
}

#[test]
fn custom_mixed_order_survives_new_items_and_legacy_app_tokens() {
    let make = |item, token: &str, left| ContentCell {
        item,
        token: token.to_owned(),
        rect: (left, 0.0, left + 40.0, 40.0),
        axis: DockAxis::Horizontal,
    };
    let cells = vec![
        make(ContentItem::App(0), "exe:a.exe", 0.0),
        make(ContentItem::App(1), "b.exe", 44.0),
        make(ContentItem::App(2), "c.exe", 88.0),
        make(ContentItem::Stack(0), "stack:docs", 132.0),
        make(ContentItem::Widget(0), "widget:Clock", 176.0),
        make(ContentItem::Widget(1), "widget:Audio", 220.0),
    ];
    let order = vec![
        "a.exe".to_owned(),
        "widget:Clock".to_owned(),
        "b.exe".to_owned(),
    ];
    let placed = ordered_content_cells(cells, &order);
    assert_eq!(
        placed.iter().map(|cell| cell.item).collect::<Vec<_>>(),
        [
            ContentItem::App(0),
            ContentItem::Widget(0),
            ContentItem::App(1),
            ContentItem::App(2),
            ContentItem::Stack(0),
            ContentItem::Widget(1),
        ]
    );
}

#[test]
fn order_tokens_match_pin_and_running_identities_without_merging_distinct_aumids() {
    assert!(content_token_matches(
        "C:\\Apps\\a.exe",
        "exe:c:\\apps\\a.exe"
    ));
    assert!(content_token_matches(
        "shell:AppsFolder\\App!Main",
        "aumid:app!main"
    ));
    assert!(!content_token_matches("aumid:app!main", "aumid:app!other"));
    assert!(!content_token_matches("stack:a.exe", "exe:a.exe"));
}

#[test]
fn order_tokens_survive_versioned_install_folders() {
    for (old, new) in [
        (
            r"exe:c:\users\u\appdata\local\discord\app-1.0.9271\discord.exe",
            r"exe:c:\users\u\appdata\local\discord\app-1.0.9275\discord.exe",
        ),
        (
            r"exe:c:\program files\windowsapps\claude_18.19841.1.0_x64__pzs8sxrjxfjjc\app\claude.exe",
            r"exe:c:\program files\windowsapps\claude_19.39161.4.0_x64__pzs8sxrjxfjjc\app\claude.exe",
        ),
        (
            r"exe:c:\users\u\appdata\local\programs\veyra\versions\2.2.3-21a7b1fb7f62\veyra.exe",
            r"exe:C:\Users\u\AppData\Local\Programs\Veyra\versions\2.3.0-9c0ffee\veyra.exe",
        ),
        // A legacy plain path still matches a running-slot key.
        (
            r"c:\apps\tool\app-1.2\tool.exe",
            r"exe:c:\apps\tool\app-1.3\tool.exe",
        ),
    ] {
        assert!(content_token_matches(old, new), "{old} vs {new}");
    }

    for (a, b) in [
        // Different executables in the same versioned folder layout.
        (
            r"exe:c:\program files\windowsapps\claude_18.1.0.0_x64__pzs8sxrjxfjjc\app\claude.exe",
            r"exe:c:\program files\windowsapps\upnote_9.22.9.0_x64__kq65c2wy2rx02\app\claude.exe",
        ),
        (
            r"exe:c:\games\vodka\vodka-launcher.exe",
            r"exe:c:\games\vodka\vodka.exe",
        ),
        // Unversioned sibling installs stay distinct.
        (
            r"exe:c:\users\u\obs-portable\bin\64bit\obs64.exe",
            r"exe:c:\users\u\obs-stream\bin\64bit\obs64.exe",
        ),
        (r"exe:c:\apps\tool-1.2.exe", r"exe:c:\apps\tool-1.3.exe"),
    ] {
        assert!(!content_token_matches(a, b), "{a} vs {b}");
    }
}

#[test]
fn updated_app_keeps_its_saved_dock_position() {
    let cell = |index, token: &str, x: f32| ContentCell {
        item: ContentItem::App(index),
        token: token.to_owned(),
        rect: (x, 0.0, x + 10.0, 10.0),
        axis: DockAxis::Horizontal,
    };
    // The user moved the game to the far right while Discord ran 1.0.9271.
    let saved: Vec<String> = [
        r"exe:c:\discord\app-1.0.9271\discord.exe",
        r"exe:c:\notes\notes.exe",
        r"exe:c:\games\game.exe",
    ]
    .map(str::to_owned)
    .to_vec();
    // After a reboot the game starts first and Discord has updated.
    let cells = vec![
        cell(0, r"exe:c:\games\game.exe", 0.0),
        cell(1, r"exe:c:\discord\app-1.0.9275\discord.exe", 10.0),
        cell(2, r"exe:c:\notes\notes.exe", 20.0),
    ];
    let placed: Vec<_> = ordered_content_cells(cells, &saved)
        .into_iter()
        .map(|cell| cell.item)
        .collect();
    assert_eq!(
        placed,
        [
            ContentItem::App(1),
            ContentItem::App(2),
            ContentItem::App(0)
        ]
    );
}

#[test]
fn exact_order_token_wins_over_the_latest_version_alias() {
    let cell = |index, token: &str, x: f32| ContentCell {
        item: ContentItem::App(index),
        token: token.to_owned(),
        rect: (x, 0.0, x + 10.0, 10.0),
        axis: DockAxis::Horizontal,
    };
    let order = |saved: &[&str]| {
        let saved: Vec<String> = saved.iter().map(|token| (*token).to_owned()).collect();
        let cells = vec![
            cell(0, r"exe:c:\a\a.exe", 0.0),
            cell(1, r"exe:c:\d\app-1.0.3\d.exe", 10.0),
            cell(2, r"exe:c:\b\b.exe", 20.0),
        ];
        ordered_content_cells(cells, &saved)
            .into_iter()
            .map(|cell| cell.item)
            .collect::<Vec<_>>()
    };
    // No exact token: the most recently recorded version alias decides.
    assert_eq!(
        order(&[
            r"exe:c:\d\app-1.0.1\d.exe",
            r"exe:c:\a\a.exe",
            r"exe:c:\b\b.exe",
            r"exe:c:\d\app-1.0.2\d.exe",
        ]),
        [
            ContentItem::App(0),
            ContentItem::App(2),
            ContentItem::App(1)
        ]
    );
    // The current version's own token takes precedence over older aliases.
    assert_eq!(
        order(&[
            r"exe:c:\a\a.exe",
            r"exe:c:\d\app-1.0.3\d.exe",
            r"exe:c:\b\b.exe",
            r"exe:c:\d\app-1.0.2\d.exe",
        ]),
        [
            ContentItem::App(0),
            ContentItem::App(1),
            ContentItem::App(2)
        ]
    );
}

#[test]
fn saving_the_order_collapses_stale_version_aliases() {
    let saved: Vec<String> = [
        r"exe:c:\d\app-1.0.1\d.exe",
        r"exe:c:\a\a.exe",
        r"exe:c:\d\app-1.0.2\d.exe",
        r"exe:c:\closed\closed.exe",
    ]
    .map(str::to_owned)
    .to_vec();
    let visible: Vec<String> = [r"exe:c:\a\a.exe", r"exe:c:\d\app-1.0.3\d.exe"]
        .map(str::to_owned)
        .to_vec();
    let next = move_content_token(&saved, &visible, r"exe:c:\d\app-1.0.3\d.exe", 0);
    assert_eq!(
        next,
        [
            r"exe:c:\d\app-1.0.3\d.exe",
            r"exe:c:\a\a.exe",
            r"exe:c:\closed\closed.exe",
        ]
    );
}

#[test]
fn tray_group_trails_only_behind_every_visible_widget() {
    let widgets = ["widget:Clock", "widget:Audio"].map(str::to_owned);
    let order = |tokens: &[&str]| tokens.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
    // Empty or tray-less orders keep the default trailing place.
    assert!(tray_group_trails(&[], &widgets));
    assert!(tray_group_trails(&order(&["widget:Clock"]), &widgets));
    assert!(tray_group_trails(
        &order(&["widget:audio", "widget:Clock", "tray-group"]),
        &widgets
    ));
    // A hidden widget saved after the group does not pull it inline.
    assert!(tray_group_trails(
        &order(&[
            "widget:Clock",
            "widget:Audio",
            "tray-group",
            "widget:Weather"
        ]),
        &widgets
    ));
    assert!(!tray_group_trails(
        &order(&["widget:Clock", "tray-group", "widget:Audio"]),
        &widgets
    ));
    // An unlisted visible widget joins before the group, retaining divider room.
    assert!(tray_group_trails(
        &order(&["widget:Clock", "tray-group"]),
        &widgets
    ));
    // A widget explicitly placed after the group still moves it inline.
    assert!(!tray_group_trails(
        &order(&["tray-group", "widget:Audio"]),
        &widgets
    ));
}

#[test]
fn mixed_move_canonicalizes_legacy_aliases_and_keeps_hidden_tokens() {
    let visible = ["exe:a.exe", "widget:Clock", "b.exe", "stack:docs"].map(str::to_owned);
    let saved = ["a.exe", "widget:Weather", "widget:clock", "b.exe"].map(str::to_owned);
    let next = move_content_token(&saved, &visible, "widget:Clock", 3);
    assert_eq!(
        next,
        [
            "exe:a.exe",
            "widget:Weather",
            "b.exe",
            "widget:Clock",
            "stack:docs"
        ]
    );
    let next = move_content_token(
        &next,
        &["exe:a.exe", "b.exe", "widget:Clock", "stack:docs"].map(str::to_owned),
        "widget:Clock",
        0,
    );
    assert_eq!(
        next,
        [
            "widget:Clock",
            "widget:Weather",
            "exe:a.exe",
            "b.exe",
            "stack:docs"
        ]
    );
}

#[test]
fn expanding_pill_keeps_its_center_at_every_width() {
    let window_width = 800.0;
    for width in [200.0, 350.0, 500.0, 800.0] {
        let left = centered_pill_left(window_width, width);
        assert_eq!(left + width * 0.5, window_width * 0.5);
        assert!(left >= 0.0);
        assert!(left + width <= window_width);
    }
}

#[test]
fn wheel_twins_from_hook_and_window_fire_once() {
    let mut dedup = WheelDedup::default();
    let t0 = Instant::now();
    assert!(dedup.accept(WheelSource::Hook, 120, false, t0));
    assert!(!dedup.accept(
        WheelSource::Window,
        120,
        false,
        t0 + Duration::from_millis(3)
    ));
    // Two fast notches from the hook alone are both kept.
    assert!(dedup.accept(WheelSource::Hook, 120, false, t0 + Duration::from_millis(5)));
    assert!(dedup.accept(WheelSource::Hook, 120, false, t0 + Duration::from_millis(8)));
    // Different axis or direction never pairs.
    assert!(dedup.accept(
        WheelSource::Window,
        -120,
        false,
        t0 + Duration::from_millis(9)
    ));
    assert!(dedup.accept(
        WheelSource::Window,
        120,
        true,
        t0 + Duration::from_millis(9)
    ));
    // A stale twin outside the window is a new notch.
    let late = t0 + WHEEL_DEDUP_WINDOW + Duration::from_millis(200);
    assert!(dedup.accept(WheelSource::Window, 60, false, late));
    assert!(dedup.accept(
        WheelSource::Hook,
        60,
        false,
        late + WHEEL_DEDUP_WINDOW + Duration::from_millis(1)
    ));
}

/// Zone under `rel_x` on the original Quick Settings chip.
fn original_quick_settings_zone(rel_x: f32, width: f32) -> u8 {
    quick_settings_zone(rel_x, width, &QuickSettingsGroup::ALL)
}

#[test]
fn quick_settings_has_six_zones_with_the_chevron_last() {
    assert_eq!(original_quick_settings_zone(0.0, 216.0), 0);
    assert_eq!(original_quick_settings_zone(20.0, 216.0), 0);
    assert_eq!(original_quick_settings_zone(54.0, 216.0), 1);
    assert_eq!(original_quick_settings_zone(85.0, 216.0), 2);
    assert_eq!(original_quick_settings_zone(112.0, 216.0), 3);
    assert_eq!(original_quick_settings_zone(145.0, 216.0), 4);
    assert_eq!(original_quick_settings_zone(185.0, 216.0), 5);
    assert_eq!(original_quick_settings_zone(500.0, 216.0), 5);
    assert_eq!(original_quick_settings_zone(-5.0, 216.0), 0);
}

#[test]
fn quick_settings_controls_fit_and_remain_clickable_when_narrowed() {
    // Normal, compact, automatic overflow compaction and a narrow island chip.
    for width in [216.0, 177.12, 181.44, 148.78, 80.0] {
        let layout = quick_settings_layout(width, &QuickSettingsGroup::ALL);
        let zones = layout.zones;
        assert!(zones[0].0 > 0.0);
        assert!(zones[5].1 < width);
        for (index, (left, right)) in zones.into_iter().enumerate() {
            assert!(right > left);
            assert_eq!(
                original_quick_settings_zone((left + right) * 0.5, width),
                index as u8
            );
            if index > 0 {
                assert!(left >= zones[index - 1].1);
            }
        }
    }

    let full = quick_settings_layout(216.0, &QuickSettingsGroup::ALL);
    assert_eq!(full.scale, 1.0);
    assert_eq!(
        full.zones,
        [
            (13.0, 45.0),
            (45.0, 63.0),
            (73.0, 105.0),
            (105.0, 123.0),
            (133.0, 163.0),
            (173.0, 203.0)
        ]
    );
}

#[test]
fn reordered_quick_settings_press_the_button_under_the_pointer() {
    use QuickSettingsGroup::{Bluetooth, NightLight, Panel, WiFi};
    let orders = [
        QuickSettingsGroup::ALL,
        [Panel, NightLight, Bluetooth, WiFi],
        [NightLight, WiFi, Panel, Bluetooth],
    ];
    for order in orders {
        let drawn = quick_settings_drawn_zones(&order);
        for width in [216.0, 177.12, 80.0] {
            let layout = quick_settings_layout(width, &order);
            // Drawn left to right without overlap, inside the chip and in the chosen order.
            let mut last = 0.0;
            for zone in drawn {
                let (left, right) = layout.zones[usize::from(zone)];
                assert!(left >= last && right > left, "{order:?} {width} {zone}");
                last = right;
                let center = (left + right) * 0.5;
                assert_eq!(quick_settings_zone(center, width, &order), zone);
                // The click runs the action of that button.
                let click = quick_settings_click_x(zone, width);
                assert_eq!(original_quick_settings_zone(click, width), zone);
            }
            assert!(last < width);
            assert_eq!(quick_settings_zone(-5.0, width, &order), drawn[0]);
            assert_eq!(quick_settings_zone(500.0, width, &order), drawn[5]);
        }
    }
    // The arrow that opens a radio's picker stays right behind the radio.
    assert_eq!(quick_settings_drawn_zones(&orders[1]), [5, 4, 2, 3, 0, 1]);
}

#[test]
fn screenshot_looks_capture_the_mode_under_the_pointer() {
    use crate::widgets::widget_screenshot::screenshot_chip_zone;
    use opentaskbar_core::settings::ChipLook;

    let captured = |look, x| screenshot_chip_zone(screenshot_click_x(look, x, 150.0), 150.0);
    for x in [0.0, 49.0, 51.0, 99.0, 101.0, 150.0] {
        let original = screenshot_chip_zone(x, 150.0);
        assert_eq!(captured(ChipLook::Original, x), original);
        assert_eq!(captured(ChipLook::Labels, x), original);
        assert_eq!(captured(ChipLook::Single, x), 0);
    }
    // Region first, then two 30 DIP buttons at the end.
    for (x, zone) in [
        (5.0, 0),
        (80.0, 0),
        (90.0, 1),
        (114.0, 1),
        (118.0, 2),
        (150.0, 2),
    ] {
        assert_eq!(captured(ChipLook::Split, x), zone, "{x}");
    }
}

#[test]
fn portrait_quick_settings_keeps_its_single_wifi_action() {
    for x in [1.0, 19.0, 37.0] {
        let rel_x = widget_direct_click_x("quicksettings", x, true);
        assert_eq!(original_quick_settings_zone(rel_x, 38.0), 0);
        assert_eq!(widget_direct_click_x("quicksettings", x, false), x);
        assert_eq!(widget_direct_click_x("weather", x, true), x);
    }
}

#[test]
fn folder_stack_entries_skip_hidden_system_and_temp_items() {
    assert!(stack_entry_visible("Report.pdf", false, false));
    assert!(stack_entry_visible("Projects", false, false));
    assert!(!stack_entry_visible("secret.txt", true, false));
    assert!(!stack_entry_visible("pagefile.sys", false, true));
    assert!(!stack_entry_visible(".git", false, false));
    assert!(!stack_entry_visible("desktop.ini", false, false));
    assert!(!stack_entry_visible("build.tmp", false, false));
    assert!(!stack_entry_visible("movie.mkv.crdownload", false, false));
    assert!(!stack_entry_visible("~$draft.docx", false, false));

    assert_eq!(stack_label(r"C:\Users\Me\Downloads\"), "Downloads");
    assert_eq!(stack_label(r"D:\"), r"D:\");
    assert_eq!(stack_tooltip("Downloads", Some(4)), "Downloads (4)");
    assert_eq!(stack_tooltip("Downloads", None), "Downloads");

    let mut folders = vec![r"C:\Users\Me\Downloads".to_owned()];
    assert!(!add_stack_folder(&mut folders, r"c:\users\me\downloads"));
    assert!(add_stack_folder(&mut folders, r"C:\Projects"));
    assert!(!add_stack_folder(&mut folders, "  "));
    assert_eq!(folders.len(), 2);
}

const ALL_DOCK_SIZES: [DockSize; 6] = [
    DockSize::ExtraSmall,
    DockSize::Small,
    DockSize::Compact,
    DockSize::Medium,
    DockSize::Large,
    DockSize::ExtraLarge,
];

#[test]
fn every_size_combination_keeps_content_inside_the_shelf() {
    for size in ALL_DOCK_SIZES {
        for scale_pct in 50..=150 {
            for icon_pct in [70, 100, 120] {
                let settings = DockSettings {
                    size,
                    dock_scale: f64::from(scale_pct) / 100.0,
                    dock_icon_scale: f64::from(icon_pct) / 100.0,
                    ..DockSettings::default()
                };
                let profile = size_profile(&settings);
                let case = format!("{size:?} {scale_pct}% icons {icon_pct}%: {profile:?}");
                assert!(profile.icon <= profile.cell - 2.0, "{case}");
                let (top, bottom, dot_top) =
                    crate::dock::app_icon_vertical_metrics(0.0, profile.shelf, profile.icon);
                let dot_height = 3.5 * small_dock_factor(profile.shelf);
                assert!(top >= 0.0 && bottom <= profile.shelf, "{case}");
                assert!(dot_top + dot_height <= profile.shelf, "{case}");
                // The indicator may touch the icon but never cover it by a DIP.
                assert!(dot_top > bottom - 1.0, "{case}");
                // Widget chips are as tall as a cell.
                assert!(profile.cell <= profile.shelf, "{case}");
                assert!(slot_gap(&settings) >= 0.0, "{case}");
            }
        }
    }
}

#[test]
fn smallest_dock_is_well_below_the_old_minimum() {
    let smallest = size_profile(&DockSettings {
        size: DockSize::ExtraSmall,
        dock_scale: 0.5,
        ..DockSettings::default()
    });
    assert_eq!(
        (smallest.shelf, smallest.cell, smallest.icon),
        (20.0, 18.0, 12.0)
    );
    // The previous minimum was Compact at 75%: a 36 DIP shelf.
    let compact_half = size_profile(&DockSettings {
        dock_scale: 0.5,
        ..DockSettings::default()
    });
    assert_eq!(compact_half.shelf, 24.0);
}

#[test]
fn presets_grow_strictly_and_regular_docks_keep_their_spacing() {
    let profiles: Vec<SizeProfile> = ALL_DOCK_SIZES
        .into_iter()
        .map(|size| {
            size_profile(&DockSettings {
                size,
                ..DockSettings::default()
            })
        })
        .collect();
    for pair in profiles.windows(2) {
        assert!(pair[0].shelf < pair[1].shelf);
        assert!(pair[0].cell < pair[1].cell);
        assert!(pair[0].icon < pair[1].icon);
    }
    // The standard dock keeps its exact metrics.
    let standard = DockSettings::default();
    assert_eq!(slot_gap(&standard), BASE_CELL_GAP_DIPS);
    let shelf = size_profile(&standard).shelf;
    assert_eq!(small_dock_factor(shelf), 1.0);
    assert_eq!(cell_inset_dips(shelf), 6.0);
    assert_eq!(divider_height_dips(shelf), 26.0);
    assert_eq!(shell_glyph_floor_dips(shelf), 22.0);
    // Chips are drawn unzoomed, at the standard cell height.
    assert_eq!(crate::design::widget_fit_scale(shelf), 1.0);
    assert_eq!(size_profile(&standard).cell, 38.0);
}

#[test]
fn a_smaller_dock_is_the_standard_one_scaled_down() {
    let half = DockSettings {
        dock_scale: 0.5,
        ..DockSettings::default()
    };
    let shelf = size_profile(&half).shelf;
    assert_eq!(shelf, 24.0);
    assert_eq!(small_dock_factor(shelf), 0.5);
    assert_eq!(slot_gap(&half), (BASE_CELL_GAP_DIPS * 0.5).round());
    assert_eq!(cell_inset_dips(shelf), 3.0);
    assert_eq!(divider_height_dips(shelf), 13.0);
    // Widgets shrink with the bar instead of keeping their full size.
    assert_eq!(crate::design::widget_fit_scale(shelf), 0.5);
    assert_eq!(size_profile(&half).cell, 19.0);
    // Every step down shrinks the widget content, with no flat stretch.
    let mut previous = 0.0;
    for pill in 20..=48 {
        let zoom = crate::design::widget_fit_scale(pill as f32);
        assert_eq!(zoom, small_dock_factor(pill as f32));
        assert!(zoom > previous, "{pill}: {zoom}");
        previous = zoom;
    }
}

#[test]
fn icon_scale_changes_only_the_icon() {
    let base = size_profile(&DockSettings::default());
    let smaller = size_profile(&DockSettings {
        dock_icon_scale: 0.7,
        ..DockSettings::default()
    });
    let larger = size_profile(&DockSettings {
        dock_icon_scale: 1.2,
        ..DockSettings::default()
    });
    assert!(smaller.icon < base.icon && base.icon < larger.icon);
    for other in [smaller, larger] {
        assert_eq!((other.shelf, other.cell), (base.shelf, base.cell));
    }
}

#[test]
fn negative_spacing_tightens_icons_without_letting_them_touch() {
    let spaced = |size, dock_scale, dock_icon_padding| DockSettings {
        size,
        dock_scale,
        dock_icon_padding,
        ..DockSettings::default()
    };
    // On the standard dock each step below zero closes the gap by one DIP.
    let standard = |padding| slot_gap(&spaced(DockSize::Compact, 1.0, padding));
    assert_eq!(standard(0), 9.0);
    assert_eq!(standard(-4), 5.0);
    assert_eq!(standard(-9), 0.0);
    assert!(standard(-16) < 0.0);

    for size in ALL_DOCK_SIZES {
        for scale in [0.5, 0.62, 1.0, 1.5] {
            let mut previous = f32::MIN;
            for padding in -16..=12 {
                let settings = spaced(size, scale, padding);
                let profile = size_profile(&settings);
                let case = format!("{size:?} x{scale} spacing {padding}");
                let apps = slot_gap(&settings);
                assert!(
                    profile.cell + apps - profile.icon >= MIN_ICON_SEPARATION_DIPS,
                    "{case}: icons too close"
                );
                assert!(widget_gap(&settings) >= MIN_CARD_GAP_DIPS, "{case}");
                assert!(apps >= previous, "{case}: gap must not shrink going up");
                previous = apps;
            }
        }
    }
    // Values outside the slider range are clamped.
    assert_eq!(
        icon_padding_dips(&spaced(DockSize::Compact, 1.0, -99)),
        -16.0
    );
}

#[test]
fn configured_edge_pad_defaults_and_clamps_to_the_slider_range() {
    // Unset falls back to the default end padding.
    assert_eq!(
        configured_edge_pad(&DockSettings::default()),
        CONTENT_EDGE_PAD_DIPS as i64
    );

    let with_pad = |value: serde_json::Value| {
        let mut settings = DockSettings::default();
        settings
            .extra
            .insert(CONTENT_EDGE_PAD_SETTING.into(), value);
        settings
    };
    assert_eq!(configured_edge_pad(&with_pad(json!(20))), 20);
    // Out-of-range values are clamped to the 0..=24 DIP slider range.
    assert_eq!(configured_edge_pad(&with_pad(json!(-5))), 0);
    assert_eq!(
        configured_edge_pad(&with_pad(json!(100))),
        CONTENT_EDGE_PAD_MAX_DIPS
    );

    // The capsule corner style adds its fixed cap padding on top of the pad.
    let mut capsule = with_pad(json!(10));
    capsule.dock_corner_style = opentaskbar_core::settings::DockCornerStyle::Capsule;
    assert_eq!(content_edge_pad(&capsule), 16.0);
}

#[test]
fn tray_group_cell_resolves_between_the_saved_widgets() {
    let cell = |item, token: &str, x: f32| ContentCell {
        item,
        token: token.to_owned(),
        rect: (x, 0.0, x + 10.0, 10.0),
        axis: DockAxis::Horizontal,
    };
    let ordered = |cells, saved: &[&str]| {
        let saved: Vec<String> = saved.iter().map(|token| (*token).to_owned()).collect();
        ordered_content_cells(cells, &saved)
            .into_iter()
            .map(|cell| cell.token)
            .collect::<Vec<_>>()
    };

    // A saved tray-group token places the group between the widgets.
    let cells = vec![
        cell(ContentItem::Widget(0), "widget:Clock", 0.0),
        cell(ContentItem::Widget(1), "widget:Audio", 10.0),
        cell(ContentItem::Tray, TRAY_GROUP_TOKEN, 20.0),
    ];
    assert_eq!(
        ordered(cells, &["widget:Clock", "tray-group", "widget:Audio"]),
        ["widget:Clock", "tray-group", "widget:Audio"]
    );

    // Without a saved group position, an unlisted widget joins before the tray.
    let cells = vec![
        cell(ContentItem::Widget(0), "widget:Clock", 0.0),
        cell(ContentItem::Tray, TRAY_GROUP_TOKEN, 10.0),
        cell(ContentItem::Widget(1), "widget:Audio", 20.0),
    ];
    assert_eq!(
        ordered(cells, &["widget:Clock"]),
        ["widget:Clock", "widget:Audio", "tray-group"]
    );

    // A newly visible clock also joins before an explicitly saved trailing tray.
    let cells = vec![
        cell(ContentItem::Widget(0), "widget:Audio", 0.0),
        cell(ContentItem::Widget(1), "widget:Clock", 10.0),
        cell(ContentItem::Tray, TRAY_GROUP_TOKEN, 20.0),
    ];
    assert_eq!(
        ordered(cells, &["widget:Audio", "tray-group"]),
        ["widget:Audio", "widget:Clock", "tray-group"]
    );
}

#[test]
fn tray_group_does_not_move_when_reordering_other_content() {
    assert!(!can_reorder_content_item(
        ContentItem::Widget(0),
        ContentItem::Tray
    ));
    assert!(!can_reorder_content_item(
        ContentItem::App(0),
        ContentItem::Tray
    ));
    assert!(can_reorder_content_item(
        ContentItem::Tray,
        ContentItem::Widget(0)
    ));
    assert!(can_reorder_content_item(
        ContentItem::Tray,
        ContentItem::Tray
    ));
}

#[test]
fn widget_drag_keeps_trailing_tray_after_the_reordered_widgets() {
    let saved = ["widget:Clock", "widget:Master", "widget:Time", "tray-group"].map(str::to_owned);
    let visible = ["widget:Clock", "widget:Master", "widget:Time"].map(str::to_owned);
    let moved =
        move_content_token_before_trailing_tray(&saved, &visible, "widget:Master", visible.len());

    assert_eq!(
        moved,
        ["widget:Clock", "widget:Time", "widget:Master", "tray-group"]
    );
}

#[test]
fn urgent_window_snapshots_force_a_fresh_pass() {
    assert_eq!(window_snapshot_max_age(true), None);
    assert_eq!(
        window_snapshot_max_age(false),
        Some(PERIODIC_WINDOW_SNAPSHOT_MAX_AGE)
    );
    // A shared pass must stay well inside one poll interval.
    assert!(PERIODIC_WINDOW_SNAPSHOT_MAX_AGE < Duration::from_millis(800));

    // The periodic safety net is slow; events request urgent passes instead.
    let now = Instant::now();
    assert!(window_snapshot_reconcile_due(None, now));
    assert!(!window_snapshot_reconcile_due(
        Some(now - Duration::from_millis(800)),
        now
    ));
    assert!(window_snapshot_reconcile_due(
        Some(now - PERIODIC_WINDOW_SNAPSHOT_RECONCILE),
        now
    ));
}

#[test]
fn horizontal_dock_origin_x_interpolates_and_clamps_inside_monitor() {
    let mon = monitor();
    assert_eq!(horizontal_dock_origin_x(&mon, 600, 12, 0.0), 12);
    assert_eq!(horizontal_dock_origin_x(&mon, 600, 12, 0.5), 660);
    assert_eq!(horizontal_dock_origin_x(&mon, 600, 12, 1.0), 1308);
    assert_eq!(horizontal_dock_origin_x(&mon, 600, 12, 0.25), 336);
    assert_eq!(horizontal_dock_origin_x(&mon, 600, 12, 0.75), 984);
    assert_eq!(horizontal_dock_origin_x(&mon, 600, 12, -1.0), 12);
    assert_eq!(horizontal_dock_origin_x(&mon, 600, 12, 2.0), 1308);
    assert_eq!(horizontal_dock_origin_x(&mon, 600, 12, f32::NAN), 660);

    // Negative monitor coordinates stay within the monitor bounds.
    let left_mon = MonitorInfo {
        left: -1920,
        right: 0,
        ..mon.clone()
    };
    let (x, _, w, _) = window_rect_for_edge_with_ratio(
        DockEdge::Bottom,
        &left_mon,
        DockPosition::Center,
        Some(0.25),
        600.0,
        60.0,
        12,
        false,
    );
    assert_eq!(x, -1920 + 336);
    assert!(x >= left_mon.left && x + w <= left_mon.right);

    // A dock wider than `monitor.width() - 2 * margin` still clamps inside the monitor.
    for ratio in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let x = horizontal_dock_origin_x(&mon, 1916, 12, ratio);
        assert!(
            x >= mon.left && x + 1916 <= mon.right,
            "ratio {ratio}: x={x}"
        );
    }
    assert_eq!(horizontal_dock_origin_x(&mon, 1920, 12, 1.0), mon.left);
}

#[test]
#[ignore = "manual timing probe for saved-order reflow and slide springs"]
fn bench_widget_reflow() {
    use std::hint::black_box;
    for count in [4, 16, 32] {
        let tokens: Vec<String> = (0..count).map(|i| format!("widget:instance-{i}")).collect();
        let token_refs: Vec<&str> = tokens.iter().map(String::as_str).collect();
        let template: Vec<_> = (0..count)
            .map(|i| {
                let left = i as f32 * 84.0;
                PlacedCell {
                    item: ContentItem::Widget(i),
                    rect: (left, 0.0, left + 80.0, 40.0),
                    axis: DockAxis::Horizontal,
                }
            })
            .collect();
        let saved: Vec<_> = tokens.iter().rev().cloned().collect();
        let mut slides = vec![(0.0, 0.0); count];
        let mut cache = ContentOrderCache::default();
        let mut placed = Vec::with_capacity(count);
        let mut frame = |i: usize| {
            if i.is_multiple_of(60) {
                slides[i % count].0 = 84.0;
            }
            placed.clear();
            placed.extend_from_slice(black_box(&template));
            cache.place_placed(&mut placed, black_box(&token_refs), black_box(&saved));
            for (x, v) in &mut slides {
                if *x == 0.0 && *v == 0.0 {
                    continue;
                }
                black_box(step_scalar_spring(x, v, 0.0, 1.0 / 120.0, SPRING_SLIDE));
            }
            black_box(placed.as_slice());
        };
        frame(0);
        let start = Instant::now();
        for i in 0..1000 {
            frame(i);
        }
        eprintln!(
            "after {count} widgets: {:.2} us/frame",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
}

#[test]
#[ignore = "manual timing probe for saved-order reflow and slide springs"]
fn bench_widget_reflow_baseline() {
    use std::hint::black_box;
    for count in [4, 16, 32] {
        let cells: Vec<_> = (0..count)
            .map(|i| {
                let left = i as f32 * 84.0;
                ContentCell {
                    item: ContentItem::Widget(i),
                    token: format!("widget:instance-{i}"),
                    rect: (left, 0.0, left + 80.0, 40.0),
                    axis: DockAxis::Horizontal,
                }
            })
            .collect();
        let saved: Vec<_> = cells.iter().rev().map(|cell| cell.token.clone()).collect();
        let mut slides = vec![(0.0, 0.0); count];
        let mut frame = |i: usize| {
            if i.is_multiple_of(60) {
                slides[i % count].0 = 84.0;
            }
            let placed = baseline_content_cells(black_box(cells.clone()), black_box(&saved));
            for (x, v) in &mut slides {
                black_box(step_scalar_spring(x, v, 0.0, 1.0 / 120.0, SPRING_SLIDE));
            }
            black_box(placed);
        };
        frame(0);
        let start = Instant::now();
        for i in 0..1000 {
            frame(i);
        }
        eprintln!(
            "before {count} widgets: {:.2} us/frame",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
}

#[test]
fn cached_order_follows_live_geometry_and_invalidates_on_identity_or_preview_change() {
    let mut cache = ContentOrderCache::default();
    let cell = |index, token: &str, left, right| ContentCell {
        item: ContentItem::Widget(index),
        token: token.to_owned(),
        rect: (left, 1.0, right, 41.0),
        axis: DockAxis::Horizontal,
    };
    let saved = ["widget:b".to_owned(), "widget:a".to_owned()];
    let mut cells = [
        cell(0, "widget:a", 0.0, 20.0),
        cell(1, "widget:b", 24.0, 64.0),
    ];
    cache.place(&mut cells, &saved);
    assert_eq!(cells[0].item, ContentItem::Widget(1));
    let mut live = [
        cell(0, "widget:a", 5.0, 45.0),
        cell(1, "widget:b", 53.0, 83.0),
    ];
    cache.place(&mut live, &saved);
    assert_eq!(live[0].rect, (5.0, 1.0, 35.0, 41.0));
    assert_eq!(live[1].rect, (43.0, 1.0, 83.0, 41.0));
    let mut changed = [
        cell(0, "widget:b", 0.0, 20.0),
        cell(1, "widget:a", 24.0, 64.0),
    ];
    cache.place(&mut changed, &saved);
    assert_eq!(changed[0].item, ContentItem::Widget(0));
    cache.place(&mut changed, &["widget:a".to_owned()]);
    assert_eq!(changed[0].item, ContentItem::Widget(1));
}

#[test]
fn placed_order_cache_matches_baseline_across_widget_counts() {
    for count in [4, 16, 32] {
        let cells: Vec<_> = (0..count)
            .map(|i| {
                let left = i as f32 * 84.0;
                ContentCell {
                    item: ContentItem::Widget(i),
                    token: format!("widget:instance-{i}"),
                    rect: (left, 2.0, left + 60.0 + (i % 5) as f32 * 8.0, 42.0),
                    axis: DockAxis::Horizontal,
                }
            })
            .collect();
        let saved: Vec<_> = cells.iter().rev().map(|cell| cell.token.clone()).collect();
        let expected = baseline_content_cells(cells.clone(), &saved);

        let tokens: Vec<&str> = cells.iter().map(|cell| cell.token.as_str()).collect();
        let mut placed: Vec<_> = cells
            .iter()
            .map(|cell| PlacedCell {
                item: cell.item,
                rect: cell.rect,
                axis: cell.axis,
            })
            .collect();
        let mut cache = ContentOrderCache::default();
        // First pass populates cache; second pass exercises the zero-alloc hit path.
        for _ in 0..2 {
            for (dst, src) in placed.iter_mut().zip(&cells) {
                *dst = PlacedCell {
                    item: src.item,
                    rect: src.rect,
                    axis: src.axis,
                };
            }
            cache.place_placed(&mut placed, &tokens, &saved);
            assert_eq!(placed.len(), expected.len());
            for (got, want) in placed.iter().zip(&expected) {
                assert_eq!(got.item, want.item);
                assert_eq!(got.rect, want.rect);
            }
        }
    }
}

#[test]
fn expanded_widths_reused_buffer_matches_fresh_and_clears_on_early_exit() {
    let scales = [1.0, 1.5, 2.0];
    let mut fresh = Vec::new();
    expanded_widths(&mut fresh, scales.iter().copied(), 40.0, || 10.0);
    assert_eq!(fresh.len(), scales.len());
    // Stale, longer content in a reused buffer must not survive.
    let mut reused = vec![99.0; 8];
    expanded_widths(&mut reused, scales.iter().copied(), 40.0, || 10.0);
    assert_eq!(reused, fresh);
    // The no-magnification and no-budget early exits leave it empty.
    expanded_widths(&mut reused, [1.0, 1.0].into_iter(), 40.0, || 10.0);
    assert_eq!(reused, [] as [f32; 0]);
    expanded_widths(&mut reused, scales.iter().copied(), 40.0, || 0.0);
    assert_eq!(reused, [] as [f32; 0]);
}
