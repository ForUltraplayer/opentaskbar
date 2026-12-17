use std::time::{Duration, Instant};

use super::{
    ATTENTION_FLASH_PHASE_MAX, is_pinnable_launcher, record_attention_flash,
    redraw_ends_flash_phase, relays_attention_event, should_reassert_dock_topmost,
};
use crate::dock::run::attention_relay_targets;
use crate::dock::{
    HSHELL_FLASH_CODE, HSHELL_REDRAW_CODE, HSHELL_WINDOWACTIVATED_CODE, HSHELL_WINDOWCREATED_CODE,
    HSHELL_WINDOWDESTROYED_CODE,
};

const GAME: usize = 0x0020_0d06;
const OTHER: usize = 0x1234;
const MAIN_DOCK: usize = 0x0101;
const SECOND_DOCK: usize = 0x0202;
const THIRD_DOCK: usize = 0x0303;

#[test]
fn dropped_launchers_are_only_pinnable_when_the_target_exists() {
    let dir = std::env::temp_dir().join(format!(
        "otb-external-drop-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(&dir).expect("temp drop test directory");
    let exe = dir.join("Sample App.EXE");
    let document = dir.join("notes.txt");
    std::fs::write(&exe, []).expect("temp launcher");
    std::fs::write(&document, []).expect("temp document");
    assert!(is_pinnable_launcher(&exe.to_string_lossy()));
    assert!(!is_pinnable_launcher(&document.to_string_lossy()));
    assert!(!is_pinnable_launcher(
        &dir.join("missing.exe").to_string_lossy()
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn main_dock_forwards_an_app_flash_to_the_other_monitors() {
    // Only the main dock is a shell hook window; a flash it does not pass on
    // never lights the same app on a secondary monitor's dock.
    for animations in [true, false] {
        assert!(relays_attention_event(true, HSHELL_FLASH_CODE, animations));
    }
    assert_eq!(
        attention_relay_targets(&[MAIN_DOCK, SECOND_DOCK, THIRD_DOCK], MAIN_DOCK)
            .collect::<Vec<_>>(),
        vec![SECOND_DOCK, THIRD_DOCK]
    );
}

#[test]
fn relayed_attention_event_is_not_forwarded_again() {
    for event in [HSHELL_FLASH_CODE, HSHELL_REDRAW_CODE] {
        for animations in [true, false] {
            assert!(!relays_attention_event(false, event, animations));
        }
    }
    assert_eq!(
        attention_relay_targets(&[MAIN_DOCK], MAIN_DOCK).collect::<Vec<_>>(),
        Vec::<usize>::new()
    );
    assert_eq!(
        attention_relay_targets(&[MAIN_DOCK, 0, SECOND_DOCK], MAIN_DOCK).collect::<Vec<_>>(),
        vec![SECOND_DOCK]
    );
}

#[test]
fn redraw_is_forwarded_only_while_it_can_dim_the_highlight() {
    // Title changes redraw constantly; with animations the unlit phase is unused.
    assert!(relays_attention_event(true, HSHELL_REDRAW_CODE, false));
    assert!(!relays_attention_event(true, HSHELL_REDRAW_CODE, true));
}

#[test]
fn window_lifecycle_events_stay_on_the_shell_hook_dock() {
    for event in [
        HSHELL_WINDOWCREATED_CODE,
        HSHELL_WINDOWDESTROYED_CODE,
        HSHELL_WINDOWACTIVATED_CODE,
    ] {
        assert!(!relays_attention_event(true, event, false));
    }
}

#[test]
fn redraw_right_after_a_flash_is_its_unlit_phase() {
    let flashed = Instant::now();
    let mut flashes = Vec::new();
    record_attention_flash(&mut flashes, GAME, flashed);
    let redraw = flashed + Duration::from_millis(500);
    assert!(redraw_ends_flash_phase(&mut flashes, GAME, redraw));
}

#[test]
fn redraw_without_a_flash_is_a_title_change() {
    let mut flashes = Vec::new();
    assert!(!redraw_ends_flash_phase(&mut flashes, GAME, Instant::now()));
}

#[test]
fn redraw_of_another_window_does_not_dim_the_flashing_one() {
    let flashed = Instant::now();
    let mut flashes = Vec::new();
    record_attention_flash(&mut flashes, GAME, flashed);
    assert!(!redraw_ends_flash_phase(
        &mut flashes,
        OTHER,
        flashed + Duration::from_millis(500)
    ));
    // The original flash is still recorded for its own redraw.
    assert!(redraw_ends_flash_phase(
        &mut flashes,
        GAME,
        flashed + Duration::from_millis(500)
    ));
}

#[test]
fn two_apps_flashing_at_once_are_tracked_independently() {
    let first = Instant::now();
    let second = first + Duration::from_millis(100);
    let mut flashes = Vec::new();
    record_attention_flash(&mut flashes, GAME, first);
    record_attention_flash(&mut flashes, OTHER, second);
    assert!(redraw_ends_flash_phase(
        &mut flashes,
        GAME,
        first + Duration::from_millis(500)
    ));
    assert!(redraw_ends_flash_phase(
        &mut flashes,
        OTHER,
        second + Duration::from_millis(500)
    ));
}

#[test]
fn redraw_long_after_the_last_flash_keeps_the_highlight() {
    let flashed = Instant::now();
    let mut flashes = Vec::new();
    record_attention_flash(&mut flashes, GAME, flashed);
    let edge = flashed + ATTENTION_FLASH_PHASE_MAX;
    assert!(redraw_ends_flash_phase(&mut flashes, GAME, edge));
    record_attention_flash(&mut flashes, GAME, flashed);
    assert!(!redraw_ends_flash_phase(
        &mut flashes,
        GAME,
        edge + Duration::from_millis(1)
    ));
}

#[test]
fn foreground_activation_reasserts_topmost_without_breaking_visibility_policies() {
    assert!(should_reassert_dock_topmost(false, false, true));
    assert!(should_reassert_dock_topmost(false, true, true));
    assert!(!should_reassert_dock_topmost(true, false, true));
    assert!(!should_reassert_dock_topmost(false, false, false));
}
