use super::*;
use opentaskbar_ui::flyout::FlyoutButton;

fn settings(minutes: u32, keep_display: bool) -> DockSettings {
    DockSettings {
        awake_default_minutes: minutes,
        awake_keep_display: keep_display,
        ..DockSettings::default()
    }
}

#[test]
fn session_starts_off_and_times_out_exactly_at_the_deadline() {
    let t0 = Instant::now();
    let mut session = AwakeSession::default();
    assert_eq!(session.mood(), CaffeineMood::Off);
    assert_eq!(session.remaining_secs(t0), None);
    assert_eq!(session.preset_minutes(), None);

    session.start(15, t0);
    assert_eq!(session.mood(), CaffeineMood::ActiveTimed);
    assert_eq!(session.preset_minutes(), Some(15));
    assert_eq!(session.remaining_secs(t0), Some(15 * 60));
    // Sub-second remainders round up so the badge never shows 00:00 early.
    assert_eq!(
        session.remaining_secs(t0 + Duration::from_millis(500)),
        Some(15 * 60)
    );

    let almost = t0 + Duration::from_secs(15 * 60 - 1);
    assert!(!session.expire_if_due(almost));
    assert_eq!(session.remaining_secs(almost), Some(1));

    let deadline = t0 + Duration::from_mins(15);
    assert!(session.expire_if_due(deadline));
    assert_eq!(session.mood(), CaffeineMood::Off);
    assert!(!session.expire_if_due(deadline + Duration::from_mins(1)));
}

#[test]
fn indefinite_sessions_never_expire_and_ignore_extend() {
    let t0 = Instant::now();
    let mut session = AwakeSession::default();
    session.start(0, t0);
    assert_eq!(session.mood(), CaffeineMood::ActiveIndefinite);
    assert_eq!(session.preset_minutes(), Some(0));
    assert_eq!(session.remaining_secs(t0), None);
    session.extend(15, t0);
    assert_eq!(session.mood(), CaffeineMood::ActiveIndefinite);
    assert!(!session.expire_if_due(t0 + Duration::from_hours(365 * 24)));
}

#[test]
fn extend_adds_to_a_running_timer_and_restarts_an_expired_one() {
    let t0 = Instant::now();
    let mut session = AwakeSession::default();
    session.start(30, t0);
    let later = t0 + Duration::from_mins(10);
    session.extend(15, later);
    assert_eq!(session.remaining_secs(later), Some(35 * 60));
    // The highlighted preset stays the one the user picked.
    assert_eq!(session.preset_minutes(), Some(30));

    let mut off = AwakeSession::default();
    off.extend(15, t0);
    assert_eq!(off.mood(), CaffeineMood::ActiveTimed);
    assert_eq!(off.remaining_secs(t0), Some(15 * 60));
}

#[test]
fn controller_holds_the_power_request_only_while_active() {
    // A dedicated thread scopes the thread-affine execution state to this test.
    std::thread::spawn(|| {
        let t0 = Instant::now();
        let s = settings(30, true);
        let mut awake = AwakeController::default();
        assert!(!awake.is_active());
        assert!(!awake.holds_request());

        awake.toggle(&s, t0);
        assert!(awake.is_active());
        assert!(awake.holds_request());
        assert_eq!(awake.snapshot(&s, t0).remaining_secs, Some(30 * 60));

        // Middle-click again turns it off immediately.
        awake.toggle(&s, t0);
        assert!(!awake.is_active());
        assert!(!awake.holds_request());

        // Timed expiry releases the request on the next tick.
        assert!(awake.activate(15, false, t0));
        assert!(!awake.tick(&s, t0 + Duration::from_mins(1)));
        assert!(awake.holds_request());
        assert!(awake.tick(&s, t0 + Duration::from_mins(15)));
        assert!(!awake.is_active());
        assert!(!awake.holds_request());

        // Dropping a running controller releases too (app shutdown path).
        awake.activate(0, true, t0);
        assert!(awake.holds_request());
        drop(awake);
    })
    .join()
    .expect("keep awake controller thread");
}

#[test]
fn toggle_uses_the_saved_default_duration_and_display_scope() {
    std::thread::spawn(|| {
        let t0 = Instant::now();
        let mut awake = AwakeController::default();
        let indefinite = settings(0, false);
        awake.toggle(&indefinite, t0);
        let snap = awake.snapshot(&indefinite, t0);
        assert_eq!(snap.mood, CaffeineMood::ActiveIndefinite);
        assert!(!snap.keep_display);
        awake.deactivate();

        let three_hours = settings(180, true);
        awake.toggle(&three_hours, t0);
        let snap = awake.snapshot(&three_hours, t0);
        assert_eq!(snap.mood, CaffeineMood::ActiveTimed);
        assert_eq!(snap.preset_minutes, Some(180));
        assert_eq!(snap.remaining_secs, Some(180 * 60));
    })
    .join()
    .expect("keep awake toggle thread");
}

#[test]
fn remaining_labels_use_minute_granularity() {
    let snap = |mood, secs| AwakeSnapshot {
        mood,
        remaining_secs: secs,
        preset_minutes: None,
        keep_display: true,
        default_minutes: 60,
    };
    assert_eq!(remaining_label(&snap(CaffeineMood::Off, None)), None);
    assert_eq!(
        remaining_label(&snap(CaffeineMood::ActiveIndefinite, None)).as_deref(),
        Some("\u{221E}")
    );
    let timed = |secs| remaining_label(&snap(CaffeineMood::ActiveTimed, Some(secs))).unwrap();
    assert_eq!(timed(42 * 60), duration_label(42));
    assert_eq!(timed(42 * 60 - 30), duration_label(42));
    assert_eq!(timed(1), duration_label(1));
    assert_eq!(timed(75 * 60), duration_label(75));
    assert_eq!(timed(0), duration_label(1));

    assert_eq!(countdown_clock(58 * 60 + 14), "58:14");
    assert_eq!(countdown_clock(3600 + 5 * 60 + 9), "1:05:09");
    assert_eq!(duration_label(0), "\u{221E}");
    assert_ne!(duration_label(75), duration_label(60));
}

#[test]
fn flyout_highlights_the_running_preset_and_offers_extend_only_when_timed() {
    let base = AwakeSnapshot {
        mood: CaffeineMood::Off,
        remaining_secs: None,
        preset_minutes: None,
        keep_display: true,
        default_minutes: 60,
    };
    let selected = |spec: &FlyoutSpec| -> Vec<u32> {
        spec.blocks
            .iter()
            .filter_map(|block| match block {
                FlyoutBlock::ButtonBar(buttons)
                    if buttons
                        .iter()
                        .any(|FlyoutButton { id, .. }| *id >= AWAKE_ACTION_PRESET_BASE) =>
                {
                    Some(
                        buttons
                            .iter()
                            .filter(|button| button.primary)
                            .filter_map(|FlyoutButton { id, .. }| preset_for_action(*id))
                            .collect::<Vec<_>>(),
                    )
                }
                _ => None,
            })
            .flatten()
            .collect()
    };
    let has_extend = |spec: &FlyoutSpec| {
        spec.blocks.iter().any(|block| {
            matches!(block, FlyoutBlock::ButtonBar(buttons)
                if buttons.iter().any(|FlyoutButton { id, .. }| *id == AWAKE_ACTION_EXTEND))
        })
    };

    let off = build_awake_flyout(&base, true);
    assert_eq!(
        off.atmosphere,
        Some(SurfaceAtmosphere::Caffeine(CaffeineMood::Off))
    );
    assert_eq!(selected(&off), vec![60]);
    assert!(!has_extend(&off));

    let timed = AwakeSnapshot {
        mood: CaffeineMood::ActiveTimed,
        remaining_secs: Some(14 * 60),
        preset_minutes: Some(15),
        ..base
    };
    let spec = build_awake_flyout(&timed, false);
    assert_eq!(selected(&spec), vec![15]);
    assert!(has_extend(&spec));

    let forever = AwakeSnapshot {
        mood: CaffeineMood::ActiveIndefinite,
        preset_minutes: Some(0),
        ..base
    };
    let spec = build_awake_flyout(&forever, true);
    assert_eq!(selected(&spec), vec![0]);
    assert!(!has_extend(&spec));
    assert_eq!(
        spec.atmosphere,
        Some(SurfaceAtmosphere::Caffeine(CaffeineMood::ActiveIndefinite))
    );
}

#[test]
fn preset_action_ids_round_trip_and_reject_out_of_range() {
    for (index, minutes) in AWAKE_DURATION_PRESETS.iter().enumerate() {
        assert_eq!(
            preset_for_action(AWAKE_ACTION_PRESET_BASE + index as u32),
            Some(*minutes)
        );
    }
    assert_eq!(preset_for_action(AWAKE_ACTION_PRESET_BASE - 1), None);
    assert_eq!(
        preset_for_action(AWAKE_ACTION_PRESET_BASE + AWAKE_DURATION_PRESETS.len() as u32),
        None
    );
}

#[test]
fn status_tiles_reflect_scope_and_activity() {
    let mut snap = AwakeSnapshot {
        mood: CaffeineMood::ActiveTimed,
        remaining_secs: Some(600),
        preset_minutes: Some(15),
        keep_display: false,
        default_minutes: 15,
    };
    let tiles = status_tiles(&snap);
    assert_eq!(tiles.len(), 4);
    assert_eq!(tiles[0].1, loc::t("AwakeDisplayMayDim"));
    assert_eq!(tiles[1].1, loc::t("AwakeSleepBlocked"));
    snap.keep_display = true;
    assert_eq!(status_tiles(&snap)[0].1, loc::t("AwakeDisplayKeptOn"));
    snap.mood = CaffeineMood::Off;
    snap.remaining_secs = None;
    let off = status_tiles(&snap);
    assert_eq!(off[0].1, loc::t("AwakeDisplayMayDim"));
    assert_eq!(off[1].1, loc::t("AwakeSleepNormal"));
    assert_eq!(off[2].1, loc::t("AwakeRemainingOff"));
}

#[test]
fn awake_icon_color_uses_yellow_for_timed_and_red_for_unlimited() {
    for is_dark in [true, false] {
        let pal = opentaskbar_design::active_palette(is_dark);
        let off = chip_icon_color(CaffeineMood::Off, is_dark);
        let timed = chip_icon_color(CaffeineMood::ActiveTimed, is_dark);
        let unlimited = chip_icon_color(CaffeineMood::ActiveIndefinite, is_dark);

        assert_eq!(off, pal.text_secondary);
        assert_eq!(timed, pal.warning);
        assert_eq!(unlimited, pal.danger);
        assert_ne!(timed, unlimited);
        assert_ne!(off, timed);
        assert_ne!(off, unlimited);

        // Timed uses warm yellow/amber accent; unlimited is clearly red.
        assert!(timed.0 > 180 && timed.1 > 100 && timed.2 < 60);
        assert!(
            unlimited.0 > 200
                && u16::from(unlimited.0) > u16::from(unlimited.1) * 2
                && u16::from(unlimited.0) > u16::from(unlimited.2) * 2
        );
        assert_eq!(
            mood_accent(CaffeineMood::ActiveIndefinite, is_dark),
            if is_dark {
                opentaskbar_design::DARK.danger
            } else {
                opentaskbar_design::LIGHT.danger
            }
        );
    }
}

#[test]
fn awake_chip_width_has_equal_side_pads_and_no_trailing_slack() {
    for (height, expected_pad, expected_switch_w) in [(40.0, 10.0, 24.0), (48.0, 12.0, 26.0)] {
        assert_eq!(chip_side_pad(height), expected_pad);
        assert_eq!(chip_switch_width(height), expected_switch_w);

        let off_text_w = 44.0;
        let timed_text_w = 18.0;
        let unlimited_text_w = 12.0;

        let off_w = chip_width_for(CaffeineMood::Off, off_text_w, height);
        let timed_w = chip_width_for(CaffeineMood::ActiveTimed, timed_text_w, height);
        let unlimited_w = chip_width_for(CaffeineMood::ActiveIndefinite, unlimited_text_w, height);

        // Exact content width + equal side padding (zero trailing slack).
        assert_eq!(
            off_w,
            expected_pad + chip_content_width(CaffeineMood::Off, off_text_w, height) + expected_pad
        );
        assert_eq!(
            timed_w,
            expected_pad
                + chip_content_width(CaffeineMood::ActiveTimed, timed_text_w, height)
                + expected_pad
        );
        assert_eq!(
            unlimited_w,
            expected_pad
                + chip_content_width(CaffeineMood::ActiveIndefinite, unlimited_text_w, height)
                + expected_pad
        );

        // OFF contains the switch with zero dead gap; ON omits the switch completely.
        let Some(switch) = chip_switch_bounds(off_w, height) else {
            panic!("OFF awake chip must include its toggle switch");
        };
        let text_l = expected_pad + CHIP_ICON_WIDTH + CHIP_ICON_TEXT_GAP;
        assert_eq!(switch.0 - CHIP_TEXT_SWITCH_GAP - text_l, off_text_w);
        assert_eq!(switch.2 - switch.0, expected_switch_w);
        assert_eq!(off_w - switch.2, expected_pad);

        // ON and OFF widths differ as designed: OFF > ON-timed > ON-unlimited.
        assert!(off_w > timed_w);
        assert!(timed_w > unlimited_w);
        assert_eq!(
            chip_width_for(CaffeineMood::Off, 20.0, height)
                - chip_width_for(CaffeineMood::ActiveTimed, 20.0, height),
            CHIP_TEXT_SWITCH_GAP + expected_switch_w
        );
    }
}
