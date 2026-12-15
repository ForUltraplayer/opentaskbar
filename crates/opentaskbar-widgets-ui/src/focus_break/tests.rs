use super::*;

#[test]
fn focus_phase_transitions_to_break_and_back() {
    let mut s = FocusSession {
        focus_minutes: 25,
        break_minutes: 5,
        remaining_secs: 25 * 60,
        running: true,
        ..Default::default()
    };
    assert_eq!(s.tick(25 * 60), FocusEvent::PhaseEnded(FocusPhase::Focus));
    assert_eq!(s.phase, FocusPhase::Break);
    assert_eq!(s.remaining_secs, 5 * 60);
    assert_eq!(s.sessions_completed, 1);
    assert_eq!(s.tick(5 * 60), FocusEvent::CycleCompleted);
    assert_eq!(s.phase, FocusPhase::Focus);
    assert_eq!(s.session_number, 2);
}

#[test]
fn settings_drive_session_lengths() {
    let mut settings = DockSettings::default();
    settings
        .extra
        .insert("FocusMinutes".into(), serde_json::json!(50));
    settings
        .extra
        .insert("FocusBreakMinutes".into(), serde_json::json!(10));
    settings
        .extra
        .insert("FocusSessions".into(), serde_json::json!(6));
    let s = FocusSession::from_settings(&settings);
    assert_eq!(s.focus_minutes, 50);
    assert_eq!(s.break_minutes, 10);
    assert_eq!(s.sessions_target, 6);
    assert_eq!(s.remaining_secs, 50 * 60);
}

#[test]
fn reset_restores_focus_phase() {
    let mut s = FocusSession {
        running: true,
        phase: FocusPhase::Break,
        ..Default::default()
    };
    s.reset();
    assert_eq!(s.phase, FocusPhase::Focus);
    assert!(!s.running);
    assert_eq!(s.remaining_secs, s.focus_minutes * 60);
}

#[test]
fn phase_overflow_is_carried_into_the_next_phase() {
    let mut s = FocusSession {
        focus_minutes: 25,
        break_minutes: 5,
        remaining_secs: 25 * 60,
        running: true,
        ..Default::default()
    };
    // 25 min focus + 30 s into the 5 min break; the old code dropped the 30 s.
    assert_eq!(
        s.tick(25 * 60 + 30),
        FocusEvent::PhaseEnded(FocusPhase::Focus)
    );
    assert_eq!(s.phase, FocusPhase::Break);
    assert_eq!(s.remaining_secs, 5 * 60 - 30);
    // A zero-length break carries the overflow into the next focus phase and keeps the chime.
    let mut s = FocusSession {
        focus_minutes: 1,
        break_minutes: 0,
        remaining_secs: 60,
        running: true,
        ..Default::default()
    };
    assert_eq!(s.tick(90), FocusEvent::PhaseEnded(FocusPhase::Focus));
    assert_eq!(s.phase, FocusPhase::Focus);
    assert_eq!(s.remaining_secs, 30);
    assert_eq!(s.session_number, 2);
}

#[test]
fn skip_phase_works_while_paused() {
    let mut s = FocusSession {
        remaining_secs: 60,
        running: false,
        ..Default::default()
    };
    s.skip_phase();
    assert_eq!(s.phase, FocusPhase::Break);
    assert!(!s.running, "skip must not resume a paused session");
}

#[test]
fn shared_session_snapshot_is_independent() {
    let shared = SharedFocusSession::default();
    shared.with_mut(|s| s.sessions_completed = 3);
    let snap = shared.snapshot();
    assert_eq!(snap.sessions_completed, 3);
    shared.with_mut(|s| s.sessions_completed = 4);
    assert_eq!(snap.sessions_completed, 3);
}

#[test]
fn sync_from_settings_updates_when_idle_and_preserves_running() {
    let mut s = FocusSession::default();
    let mut settings = DockSettings::default();
    settings
        .extra
        .insert("FocusMinutes".into(), serde_json::json!(40));
    settings
        .extra
        .insert("FocusBreakMinutes".into(), serde_json::json!(8));
    settings
        .extra
        .insert("FocusSessions".into(), serde_json::json!(5));
    s.sync_from_settings(&settings);
    assert_eq!(s.focus_minutes, 40);
    assert_eq!(s.break_minutes, 8);
    assert_eq!(s.sessions_target, 5);
    assert_eq!(s.remaining_secs, 40 * 60);

    s.running = true;
    s.remaining_secs = 123;
    settings
        .extra
        .insert("FocusMinutes".into(), serde_json::json!(15));
    s.sync_from_settings(&settings);
    assert_eq!(s.focus_minutes, 40);
    assert_eq!(s.remaining_secs, 123);
}

#[test]
fn build_focus_flyout_respects_theme_and_removes_duplicates() {
    let s = FocusSession::default();
    let dark = build_focus_flyout(&s, true);
    let light = build_focus_flyout(&s, false);
    assert_eq!(dark.blocks.len(), light.blocks.len());
    assert!(
        dark.blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::SegmentedTabs { items, .. } if items.len() == 3))
    );
    assert!(
        dark.blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::StageProgress { total: 4, .. }))
    );
    assert!(dark.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::InlineNumberInput {
            id: FOCUS_DURATION_INPUT_ID,
            ..
        }
    )));
}

#[test]
fn pomodoro_three_modes_and_four_round_long_break_work() {
    let mut s = FocusSession::default();
    assert_eq!(s.mode_index(), 0);
    s.select_mode(1);
    assert_eq!(s.mode_index(), 1);
    assert_eq!(s.remaining_secs, 5 * 60);
    s.select_mode(2);
    assert_eq!(s.mode_index(), 2);
    assert_eq!(s.remaining_secs, 15 * 60);
    s.apply_duration_input("0");
    assert!(s.duration_invalid);
    s.apply_duration_input("20");
    assert!(!s.duration_invalid);
    assert_eq!(s.long_break_minutes, 20);
    assert_eq!(s.remaining_secs, 20 * 60);

    // 4 completed focus rounds advance to Long Break automatically.
    let mut cycle = FocusSession {
        sessions_completed: 3,
        running: true,
        remaining_secs: 60,
        ..Default::default()
    };
    assert_eq!(cycle.tick(60), FocusEvent::PhaseEnded(FocusPhase::Focus));
    assert_eq!(cycle.phase, FocusPhase::Break);
    assert!(cycle.is_long_break);
    assert_eq!(cycle.remaining_secs, cycle.long_break_minutes * 60);
}
