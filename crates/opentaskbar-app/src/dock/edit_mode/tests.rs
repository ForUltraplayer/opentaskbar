use super::*;

#[test]
fn settings_open_close_and_explicit_dismissal_are_edge_triggered() {
    let mut state = Session::default();
    state.settings_changed(Some(10));
    assert!(state.mode == Mode::Settings);
    state.settings_changed(None);
    assert!(state.mode == Mode::Off);
    state.settings_changed(Some(20));
    state.dismiss();
    state.settings_changed(Some(20));
    assert!(state.mode == Mode::Off);
    state.settings_changed(Some(21));
    assert!(state.mode == Mode::Settings);
}

#[test]
fn hold_latches_on_deadline_and_survives_release_and_settings_close() {
    let now = Instant::now();
    for window in [None, Some(42)] {
        let mut session = Session::default();
        session.settings_changed(window);
        session.hold = Some(now);
        assert!(!session.latch_if_due(now + Duration::from_millis(449)));
        assert!(session.latch_if_due(now + Duration::from_millis(450)));
        assert!(session.hold.is_none());
        session.settings_changed(None);
        assert!(session.mode == Mode::Latched);
        session.dismiss();
        assert!(session.mode == Mode::Off);
        assert!(!session.latch_if_due(now + Duration::from_secs(1)));
    }
}

#[test]
fn cancelled_hold_cannot_latch_from_a_stale_timer() {
    let now = Instant::now();
    let mut session = Session {
        hold: Some(now),
        ..Session::default()
    };
    session.dismiss();
    assert!(!session.latch_if_due(now + HOLD));
    assert!(session.mode == Mode::Off);
}

#[test]
fn done_and_escape_share_a_reversible_exit_that_parks_at_zero() {
    let start = Instant::now();
    let mut edit = EditMode::default();
    assert!(!edit.moving());
    edit.session.settings_changed(Some(42));
    edit.transition = Some((start, 0.0));
    let mid = start + TRANSITION / 2;
    assert!(!edit.advance(mid, true));
    assert!((edit.progress - 0.5).abs() < 0.001);
    edit.session.dismiss();
    edit.transition = Some((mid, edit.progress));
    assert!(edit.advance(mid + TRANSITION, true));
    assert!(!edit.active() && !edit.moving());
    assert_eq!(edit.reserve(false), 0.0);
    edit.session.settings_changed(Some(43));
    edit.transition = Some((mid, 0.0));
    assert!(edit.advance(mid, false));
    assert_eq!(edit.progress, 1.0);
    assert!(!edit.moving());
}

#[test]
fn badge_hit_includes_overhang_and_excludes_square_corners_at_fractional_dpi() {
    for dpi in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
        let rect = (51.5, 20.25, 130.0, 64.0);
        let badge = Badge::new(rect, 1.0, dpi);
        assert!(badge.contains(rect.0 - 5.0, rect.1 - 2.0));
        assert!(badge.contains(badge.x + 8.5, badge.y));
        assert!(!badge.contains(badge.x - 8.5, badge.y - 8.5));
        assert!(!badge.contains(rect.0 + 22.0, rect.1 + 10.0));
        assert!(!Badge::new(rect, 0.0, dpi).contains(rect.0, rect.1));
    }
}

#[test]
fn removal_closes_the_gap_on_the_same_clock_as_the_fade() {
    let start = Instant::now();
    let mut removal = Removal {
        id: "clock",
        start,
        progress: 0.0,
    };
    assert_eq!(removal.pose(), (1.0, 1.0));
    assert_eq!(removal.gap(90.0, 6.0), 0.0);
    assert!(!removal.advance(start + Duration::from_millis(110), true));
    assert!((removal.gap(90.0, 6.0) - 48.0).abs() < 0.001);
    assert!((removal.pose().0 - 0.825).abs() < 0.001);
    assert!((removal.pose().1 - 0.5).abs() < 0.001);
    assert!(removal.advance(start + Duration::from_millis(220), true));
    assert_eq!(removal.pose(), (0.65, 0.0));
    assert_eq!(removal.gap(90.0, 6.0), 96.0);
    assert!(removal.advance(start, false));
}

#[test]
fn mixed_drag_and_removal_survive_a_settings_round_trip() -> std::io::Result<()> {
    let mut settings = DockSettings {
        widget_order: vec!["Audio".into(), "Clock".into(), "Weather".into()],
        ..DockSettings::default()
    };
    settings.set_widget_enabled("clock", true);
    settings.set_widget_enabled("audio", true);
    let visible = ["widget:Audio", layout::TRAY_GROUP_TOKEN, "widget:Clock"].map(String::from);
    let target = drag_reorder_target(&[(0.0, 60.0), (66.0, 44.0), (116.0, 80.0)], 5.0, 2, 6.0);
    assert_eq!(target, 0);
    let order = layout::move_content_token(&[], &visible, &visible[2], target);
    save_widget_order(&mut settings, &order);
    settings.dock_item_order = order;
    remove_widget(&mut settings, "audio");
    let path = std::env::temp_dir().join(format!("otb-edit-mode-{}.json", std::process::id()));
    settings::save_to(&path, &settings)?;
    let loaded = settings::try_load_from(&path)?;
    std::fs::remove_file(path)?;
    assert!(loaded.is_widget_enabled("clock"));
    assert!(!loaded.is_widget_enabled("audio"));
    assert_eq!(
        loaded.dock_item_order,
        [visible[2].clone(), visible[0].clone(), visible[1].clone()]
    );
    assert_eq!(
        layout::apply_widget_order(&["audio", "clock", "weather"], &loaded.widget_order),
        ["clock", "audio", "weather"]
    );
    Ok(())
}
