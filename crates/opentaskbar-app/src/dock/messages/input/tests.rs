use super::super::wndproc::{nchit_for_dock, screen_point_from_dock};
use super::{app_slot_from_point, middle_press_matches};
use crate::dock::{MiddlePressTarget, RunningWindow, primary_group_close_windows};
use windows_sys::Win32::UI::WindowsAndMessaging::{HTCLIENT, HTTRANSPARENT};

#[test]
fn click_slot_comes_from_the_point_not_the_hover_snapshot() {
    // A stale `hovered_idx` must never win: both the hit gate and the x hit
    // test are evaluated at the click coordinates.
    assert_eq!(app_slot_from_point(true, Some(3)), Some(3));
    assert_eq!(app_slot_from_point(true, None), None);
    assert_eq!(app_slot_from_point(false, Some(3)), None);
    assert_eq!(app_slot_from_point(false, None), None);
}

#[test]
fn screen_point_uses_the_dock_origin_and_monitor_dpi() {
    let point = screen_point_from_dock(-1920, 100, 1.0, 240.0, 28.0);
    assert_eq!((point.x, point.y), (-1680, 128));
    // 150% DIPs round to physical pixels and may be negative for a monitor
    // left of the primary one.
    let point = screen_point_from_dock(-2560, 0, 1.5, 100.0, 30.0);
    assert_eq!((point.x, point.y), (-2410, 45));
    // Invalid DPI must not invert or collapse the mapping.
    let point = screen_point_from_dock(0, 0, 0.0, 10.0, 10.0);
    assert_eq!((point.x, point.y), (5, 5));
}

#[test]
fn right_capture_claims_hit_testing_to_avoid_taskbar_passthrough() {
    assert_eq!(nchit_for_dock(true, false), HTCLIENT);
    assert_eq!(nchit_for_dock(false, false), HTTRANSPARENT as u32);
    // While the right press is captured, even an off-pill point stays client.
    assert_eq!(nchit_for_dock(false, true), HTCLIENT);
    assert_eq!(nchit_for_dock(true, true), HTCLIENT);
}

#[test]
fn start_flyout_uses_the_clicked_button_anchor() {
    let input = include_str!("../input.rs");
    let up = input
        .split("pub(crate) fn handle_lbutton_up")
        .nth(1)
        .expect("lbutton up handler")
        .split("pub(crate) fn handle_mbutton_down")
        .next()
        .unwrap_or_default();
    // Press captures the resting button screen rect (the painted cell) with the
    // owning dock, and the open path republishes the same resting rect so the
    // flyout cannot drift to a magnified cell or the whole-window rect.
    assert!(input.contains("shell_button_screen_anchor(ShellButton::Start)"));
    assert!(!input.contains("live_shell_button_screen_anchor"));
    assert!(input.contains("note_press_with_owner(now, self.hwnd, anchor)"));
    assert!(input.contains("publish_shell_button_anchor(self.hwnd, FlyoutKind::Start, clicked)"));
    assert!(up.contains("ShellButton::Start => self.toggle_start_menu(false)"));

    let wndproc = include_str!("../wndproc.rs");
    // Shell-button right-clicks resolve a button-cell anchor, and the shared
    // right-click wrapper supplies the click point via with_explicit_menu_origin.
    assert!(wndproc.contains("if let Some(shell) = self.hit_shell_button(mx, my)"));
    assert!(wndproc.contains("with_explicit_menu_origin(point, anchor, move || {"));
}

#[test]
fn start_open_prepositions_the_canvas_before_the_syscommand() {
    // The centered-panel flash came from queueing the move behind the
    // UNCLOAKED hook: the resting-origin canvas was already visible for
    // 40-250 ms before the worker applied the cached target. The open
    // branch must apply the cached canvas synchronously, while it is
    // still cloaked, strictly before sending the open syscommand.
    let input = include_str!("../input.rs");
    let toggle = input
        .split("pub(crate) fn toggle_start_menu")
        .nth(1)
        .expect("toggle_start_menu")
        .split("pub(crate) fn handle_lbutton_up")
        .next()
        .unwrap_or_default();
    let preposition = toggle
        .find("apply_cached_start_canvas(")
        .expect("open branch must pre-position the cached Start canvas");
    let syscommand = toggle
        .find("open_start_via_syscommand(self.hwnd)")
        .expect("open branch must still open via syscommand");
    assert!(
        preposition < syscommand,
        "pre-position must run while the canvas is still cloaked, before the open"
    );
    assert!(
        toggle.contains("shell_button_anchor_for(self.hwnd, FlyoutKind::Start)"),
        "fallback anchor must come from the registry when no press rect was captured"
    );
}

#[test]
fn middle_click_close_routes_single_windows_through_genie() {
    let input = include_str!("../input.rs");
    let arm = input
        .split("MiddleClickAction::CloseWindow => {")
        .nth(1)
        .expect("close window middle-click arm")
        .split("MiddleClickAction::Nothing")
        .next()
        .unwrap_or_default();
    let genie = arm
        .find("close_dock_window(idx, *hwnd, *pid)")
        .expect("single-window middle-click close must try the genie path");
    let native = arm
        .find("close_window_verified(hwnd, pid)")
        .expect("native close fallback must remain");
    assert!(
        genie < native,
        "genie close is attempted first; native close is the fallback"
    );
}

#[test]
fn search_open_prepositions_the_cloaked_window_before_the_chord() {
    let input = include_str!("../input.rs");
    let toggle = input
        .split("pub(crate) fn toggle_search_menu")
        .nth(1)
        .expect("toggle_search_menu")
        .split("pub(crate) fn toggle_start_menu")
        .next()
        .unwrap_or_default();
    let preposition = toggle
        .find("apply_cached_search_window(")
        .expect("search open branch must pre-position the cached Search window");
    let chord = toggle
        .find("open_search_with_owner(self.hwnd)")
        .expect("search open branch must still open via the chord");
    assert!(
        preposition < chord,
        "pre-position must run while the Search window is still cloaked, before the open"
    );
}

#[test]
fn click_handlers_hit_test_the_click_point_in_both_down_and_up() {
    let src = include_str!("../input.rs");
    let down = src
        .split("pub(crate) fn handle_lbutton_down")
        .nth(1)
        .expect("lbutton down handler")
        .split("pub(crate) fn toggle_start_menu")
        .next()
        .unwrap_or_default();
    let up = src
        .split("pub(crate) fn handle_lbutton_up")
        .nth(1)
        .expect("lbutton up handler")
        .split("pub(crate) fn handle_mbutton_down")
        .next()
        .unwrap_or_default();
    assert!(
        down.contains("self.app_slot_at(mx, my)"),
        "left press must derive its app slot from the click coordinates"
    );
    assert!(
        up.contains("self.app_slot_at(mx, my)"),
        "left release must re-hit-test app slots from the click coordinates"
    );
    assert!(
        !down.contains("if let Some(idx) = self.hovered_idx"),
        "left press must not rely on the WM_MOUSEMOVE hover snapshot"
    );
}

#[test]
fn shell_press_spring_settles_below_one_without_spinning() {
    let mut scale = 1.0_f32;
    let mut vel = 0.0_f32;
    let mut settled = false;
    for _ in 0..120 {
        let (next, next_vel, is_settled) =
            crate::dock::layout::step_spring_with(scale, 0.92, vel, 0.016, 1.10, 420.0, 40.0);
        scale = next;
        vel = next_vel;
        if is_settled {
            settled = true;
            break;
        }
    }
    assert!(settled, "press spring must settle at target 0.92");
    assert!((scale - 0.92).abs() < 0.005);
}

#[test]
fn start_press_avoids_sync_process_scan_and_capture_loss_clears_pressed_shell() {
    let input = include_str!("../input.rs");
    let press = input
        .split("pub(crate) fn press_shell_button")
        .nth(1)
        .expect("press_shell_button")
        .split("pub(crate) fn handle_lbutton_down")
        .next()
        .unwrap_or_default();
    assert!(
        !press.contains("find_start_window("),
        "WM_LBUTTONDOWN must not synchronously scan all processes via find_start_window"
    );

    let wndproc = include_str!("../wndproc.rs");
    let capture = wndproc
        .split("WM_CAPTURECHANGED |")
        .nth(1)
        .expect("WM_CAPTURECHANGED")
        .split("WM_RBUTTONUP =>")
        .next()
        .unwrap_or_default();
    assert!(
        capture.contains("state.clear_pointer_press()")
            && input
                .split("fn clear_pointer_press")
                .nth(1)
                .and_then(|body| body.split("pub(crate) fn toggle_pin_for_slot").next())
                .is_some_and(|body| body.contains("self.pressed_shell.take()")),
        "WM_CAPTURECHANGED must clear pressed_shell so shell press animations cannot spin forever"
    );

    let producer = include_str!("../../vsync.rs");
    let vsync = producer
        .split("let hr = unsafe { DwmFlush() };")
        .nth(1)
        .expect("DwmFlush check in dock-vsync");
    assert!(
        vsync.contains("Duration::from_millis(16)"),
        "dock-vsync must sleep when DwmFlush fails or returns immediately"
    );
}

#[test]
fn middle_click_acts_only_on_the_press_target() {
    use MiddlePressTarget::{App, TrayPin, Widget};
    assert!(middle_press_matches(Some(App(2)), Some(App(2))));
    assert!(middle_press_matches(
        Some(Widget("clock".to_owned())),
        Some(Widget("clock".to_owned()))
    ));
    assert!(middle_press_matches(Some(TrayPin(1)), Some(TrayPin(1))));
    // Pressed A, released over B: no action (never the stale hover target).
    assert!(!middle_press_matches(Some(App(2)), Some(App(3))));
    assert!(!middle_press_matches(
        Some(App(2)),
        Some(Widget("clock".to_owned()))
    ));
    // Press began off-target or was cancelled: release over an item is inert.
    assert!(!middle_press_matches(None, Some(App(2))));
    assert!(!middle_press_matches(Some(App(2)), None));
    assert!(!middle_press_matches(None, None));
}

#[test]
fn middle_click_release_rehit_tests_the_release_point_not_hover() {
    let input = include_str!("../input.rs");
    let up = input
        .split("pub(crate) fn handle_mbutton_up")
        .nth(1)
        .expect("mbutton up handler")
        .split("pub(crate) fn wheel_widget_at")
        .next()
        .unwrap_or_default();
    assert!(
        up.contains("self.middle_target_at(mx, my)"),
        "middle release must re-hit-test at the release coordinates"
    );
    assert!(
        !up.contains("hovered_idx")
            && !up.contains("hovered_widget")
            && !up.contains("hovered_tray_pin"),
        "middle release must never fall back to the hover snapshot"
    );
    let wndproc = include_str!("../wndproc.rs");
    let up_msg = wndproc
        .split("WM_MBUTTONUP => {")
        .nth(1)
        .expect("WM_MBUTTONUP arm")
        .split("WM_MOUSEWHEEL")
        .next()
        .unwrap_or_default();
    assert!(
        up_msg.contains("state.handle_mbutton_up(mx, my)"),
        "WM_MBUTTONUP must forward the release coordinates"
    );
}

#[test]
fn group_middle_close_only_takes_primary_member_windows() {
    let running = vec![
        RunningWindow {
            hwnd: 1,
            pid: 10,
            title: "Doc".into(),
            exe_path: r"C:\Office\WINWORD.EXE".into(),
            aumid: "".into(),
            is_foreground: false,
        },
        RunningWindow {
            hwnd: 2,
            pid: 20,
            title: "Sheet".into(),
            exe_path: r"C:\Office\EXCEL.EXE".into(),
            aumid: "".into(),
            is_foreground: false,
        },
        RunningWindow {
            hwnd: 3,
            pid: 10,
            title: "Doc 2".into(),
            exe_path: r"C:\Office\WINWORD.EXE".into(),
            aumid: "".into(),
            is_foreground: false,
        },
    ];
    let windows = [(1, 10), (2, 20), (3, 10)];
    let close =
        primary_group_close_windows(&windows, Some(r"C:\Office\WINWORD.EXE"), Some(1), &running);
    assert_eq!(
        close,
        vec![(1, 10), (3, 10)],
        "group middle-close must spare every non-primary member's windows"
    );
    // Representative-HWND fallback when no running entry matches.
    let rep_only =
        primary_group_close_windows(&windows, Some(r"C:\Office\WINWORD.EXE"), Some(2), &[]);
    assert_eq!(rep_only, vec![(2, 20)]);
}

#[test]
fn touch_right_click_and_pan_paths_cancel_the_press_first() {
    // F1: every touch branch that abandons the single-finger press runs the
    // central cancel (capture release included) before its own action.
    let input = include_str!("../input.rs");
    let touch = input
        .split("pub(crate) fn handle_touch")
        .nth(1)
        .expect("touch handler")
        .split("fn handle_touch_pan")
        .next()
        .unwrap_or_default();
    let cancel = touch
        .find("self.cancel_touch_pointer_gesture();")
        .expect("touch branches must cancel the armed press");
    let rbutton = touch
        .find("self.handle_rbutton_up(x, y);")
        .expect("long-press still opens the right-click path");
    assert!(cancel < rbutton, "cancel must precede the right-click menu");
    assert!(
        touch.contains(
            "self.cancel_touch_pointer_gesture();\n                    self.handle_touch_flick"
        ),
        "PanEnded must cancel the press before flick inertia"
    );
    let helper = input
        .split("fn cancel_touch_pointer_gesture")
        .nth(1)
        .expect("touch cancel helper")
        .split("fn clear_pointer_press")
        .next()
        .unwrap_or_default();
    assert!(
        helper.contains("self.cancel_active_drag()"),
        "helper reuses the central cancel"
    );
    assert!(
        helper.contains("release_capture(CAP_LEFT)"),
        "helper releases the Down capture"
    );
    let clear = input
        .split("fn clear_pointer_press")
        .nth(1)
        .expect("press clear")
        .split("pub(crate) fn toggle_pin_for_slot")
        .next()
        .unwrap_or_default();
    assert!(
        clear.contains("release_capture(CAP_LEFT)"),
        "clearing the press must release the capture armed at Down"
    );
}

#[test]
fn keyboard_enter_opens_the_group_flyout_for_a_group_slot() {
    let wndproc = include_str!("../wndproc.rs");
    let activate = wndproc
        .split("fn activate_keyboard_app")
        .nth(1)
        .expect("keyboard activation")
        .split("fn activate_keyboard_widget")
        .next()
        .unwrap_or_default();
    let flyout = activate
        .find("self.open_group_flyout(gidx, &launch_path);")
        .expect("grouped slot must open its app flyout on Enter");
    let direct = activate
        .find("self.activate_dock_windows(idx, &identities)")
        .expect("ungrouped slots keep direct activation");
    assert!(
        flyout < direct,
        "the group flyout branch must win over direct window activation"
    );
}
