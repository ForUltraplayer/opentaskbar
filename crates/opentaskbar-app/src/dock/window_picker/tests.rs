#![allow(clippy::redundant_closure_for_method_calls)]
use super::*;

static PICKER_GATE_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn page_label_formats_reference_placeholders() {
    // `label` falls back to the English template when a locale omits the key.
    let text = page_label(2, 4);
    assert!(text.contains('3') && text.contains('4'), "{text}");
}

#[test]
fn picker_constants_follow_reference_layout() {
    assert_eq!(HEADER_DIPS, 58.0);
    assert_eq!(PAGING_DIPS, 43.0);
    assert_eq!(CORNER_DIPS, 10.0);
}

#[test]
fn frame_uses_dip_work_area_and_stays_inside_it() {
    // 1920x1032 physical work area at 150%: the grid must be computed for the
    // 1280x688 DIP area, exactly as at 100% on a 1280x688 work area.
    let area = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1032,
    };
    let (geometry, w, h) = frame_for_area(&area, 1.5, 9);
    assert_eq!(geometry, geometry_for_area(1280, 688, 9));
    assert!(w <= 1920 && h <= 1032, "{w}x{h}");

    // A tiny work area clamps the physical frame instead of overflowing it.
    let tiny = RECT {
        left: 0,
        top: 0,
        right: 300,
        bottom: 200,
    };
    let (_, w, h) = frame_for_area(&tiny, 2.0, 4);
    assert!((1..=300).contains(&w) && (1..=200).contains(&h), "{w}x{h}");
}

fn sample_window(hwnd: usize, exe: &str) -> RunningWindow {
    RunningWindow {
        hwnd,
        pid: hwnd as u32 + 10,
        title: format!("Window {hwnd}"),
        exe_path: exe.to_owned(),
        aumid: String::new(),
        is_foreground: false,
    }
}

#[test]
fn preview_gate_blocks_the_modal_picker() {
    let _guard = PICKER_GATE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    set_picker_enabled(false);
    assert!(!enabled());
    assert!(!show(
        0,
        vec![sample_window(1, "app.exe")],
        (0, 0, 100, 100)
    ));
    set_picker_enabled(true);
    assert!(enabled());
}

#[test]
fn refresh_only_accepts_the_invoking_apps_windows() {
    let allowed: HashSet<String> = ["app.exe".to_owned()].into_iter().collect();
    assert!(belongs_to_app(&sample_window(1, "APP.EXE"), &allowed));
    assert!(!belongs_to_app(&sample_window(2, "other.exe"), &allowed));
    assert!(!belongs_to_app(&sample_window(3, ""), &allowed));
    assert!(same_window_list(
        &[sample_window(1, "app.exe")],
        &[sample_window(1, "app.exe")]
    ));
    assert!(!same_window_list(
        &[sample_window(1, "app.exe")],
        &[sample_window(2, "app.exe")]
    ));
}

#[test]
fn modal_picker_close_signal_is_a_harmless_no_op_without_a_picker() {
    let _guard = PICKER_GATE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    assert_ne!(PICKER_CLOSE_MSG, 0);
    // Posting to an empty registry must be a harmless no-op.
    request_close_all();
    set_picker_enabled(false);
    assert!(!enabled());
    set_picker_enabled(true);
    assert!(enabled());
}
