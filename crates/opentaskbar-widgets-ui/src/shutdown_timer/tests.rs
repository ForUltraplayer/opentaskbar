use super::*;

const NOON: u32 = 12 * 3600;

fn action_ids(blocks: &[FlyoutBlock]) -> Vec<u32> {
    blocks
        .iter()
        .flat_map(|block| match block {
            FlyoutBlock::GlyphActionRow { id, .. } => vec![*id],
            FlyoutBlock::ButtonBar(buttons) => buttons.iter().map(|button| button.id).collect(),
            _ => Vec::new(),
        })
        .collect()
}

fn picked_time(blocks: &[FlyoutBlock]) -> Option<String> {
    blocks.iter().find_map(|block| match block {
        FlyoutBlock::TextInput { value, .. } => Some(value.clone()),
        _ => None,
    })
}

fn never_runs(_: &[&str]) -> Option<i32> {
    panic!("shutdown.exe must not run");
}

#[test]
fn default_pick_is_an_hour_ahead_on_a_step() {
    assert_eq!(default_target(12 * 60), 13 * 60);
    assert_eq!(default_target(12 * 60 + 1), 13 * 60 + 15);
    assert_eq!(default_target(23 * 60 + 50), 60);
}

#[test]
fn seconds_until_wraps_to_tomorrow() {
    assert_eq!(seconds_until(NOON, 13 * 60), 3600);
    assert_eq!(seconds_until(NOON + 30, 13 * 60), 3570);
    // A minute that already started today is tomorrow's.
    assert_eq!(seconds_until(NOON + 30, 12 * 60), SECONDS_PER_DAY - 30);
    assert_eq!(seconds_until(NOON, 11 * 60), 23 * 3600);
    assert_eq!(seconds_until(NOON, 12 * 60), SECONDS_PER_DAY);
}

#[test]
fn folded_section_is_one_row() {
    let timer = ShutdownTimer::default();
    let blocks = timer.blocks(NOON, Instant::now(), true, true);
    assert_eq!(action_ids(&blocks), [SECTION_ID]);
}

#[test]
fn typed_times_are_read_in_common_forms() {
    for (text, minute) in [
        ("23:30", 23 * 60 + 30),
        (" 7.05 ", 7 * 60 + 5),
        ("2330", 23 * 60 + 30),
        ("930", 9 * 60 + 30),
        ("23", 23 * 60),
        ("0:00", 0),
        ("11:30 PM", 23 * 60 + 30),
        ("12am", 0),
        ("12:15 pm", 12 * 60 + 15),
    ] {
        assert_eq!(parse_time(text), Some(minute), "{text}");
    }
    for text in ["", "24:00", "23:60", "13pm", "0am", "12345", "abc", "23:"] {
        assert_eq!(parse_time(text), None, "{text}");
    }
}

#[test]
fn the_field_takes_a_typed_time_and_rejects_garbage() {
    let now = Instant::now();
    let mut timer = ShutdownTimer::default();
    timer.click(SECTION_ID, NOON, now, never_runs);
    let blocks = timer.blocks(NOON, now, true, true);
    assert_eq!(picked_time(&blocks).as_deref(), Some("13:00"));
    assert_eq!(action_ids(&blocks), [SECTION_ID, SCHEDULE_ID]);

    timer.commit_time("2345");
    let blocks = timer.blocks(NOON, now, true, true);
    assert_eq!(picked_time(&blocks).as_deref(), Some("23:45"));
    assert!(
        !blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::Note(text) if text.contains("23:30")))
    );

    timer.commit_time("later");
    let blocks = timer.blocks(NOON, now, true, true);
    assert_eq!(picked_time(&blocks).as_deref(), Some("23:45"));
    assert!(matches!(blocks.last(), Some(FlyoutBlock::Note(_))));

    let mut sent = Vec::new();
    timer.click(SCHEDULE_ID, NOON, now, |args| {
        sent = args.iter().map(|arg| (*arg).to_owned()).collect();
        Some(0)
    });
    assert_eq!(sent, ["/s", "/f", "/t", "42300"]);
}

#[test]
fn scheduling_forces_a_shutdown_at_the_pick_and_offers_cancel() {
    let now = Instant::now();
    let mut timer = ShutdownTimer::default();
    timer.click(SECTION_ID, NOON + 30, now, never_runs);
    let mut sent = Vec::new();
    timer.click(SCHEDULE_ID, NOON + 30, now, |args| {
        sent = args.iter().map(|arg| (*arg).to_owned()).collect();
        Some(0)
    });
    assert_eq!(sent, ["/s", "/f", "/t", "3570"]);
    let blocks = timer.blocks(NOON + 30, now, true, true);
    assert_eq!(action_ids(&blocks), [SECTION_ID, CANCEL_ID]);
    assert_eq!(picked_time(&blocks), None);

    timer.click(CANCEL_ID, NOON + 60, now, |args| {
        assert_eq!(args, ["/a"]);
        Some(0)
    });
    assert_eq!(
        action_ids(&timer.blocks(NOON + 60, now, true, true)),
        [SECTION_ID]
    );
}

#[test]
fn a_pending_shutdown_from_elsewhere_can_be_cancelled() {
    let now = Instant::now();
    let mut timer = ShutdownTimer::default();
    timer.click(SCHEDULE_ID, NOON, now, |_| {
        Some(ERROR_SHUTDOWN_IS_SCHEDULED)
    });
    assert_eq!(
        action_ids(&timer.blocks(NOON, now, true, true)),
        [SECTION_ID, CANCEL_ID]
    );
    // Nothing left to cancel still clears the state.
    timer.click(CANCEL_ID, NOON, now, |_| {
        Some(ERROR_NO_SHUTDOWN_IN_PROGRESS)
    });
    assert_eq!(
        action_ids(&timer.blocks(NOON, now, true, true)),
        [SECTION_ID]
    );
}

#[test]
fn failures_are_reported_and_keep_the_state() {
    let now = Instant::now();
    let mut timer = ShutdownTimer::default();
    timer.click(SECTION_ID, NOON, now, never_runs);
    timer.click(SCHEDULE_ID, NOON, now, |_| None);
    let blocks = timer.blocks(NOON, now, true, true);
    assert!(matches!(blocks.last(), Some(FlyoutBlock::Note(_))));
    assert!(picked_time(&blocks).is_some());

    timer.click(SCHEDULE_ID, NOON, now, |_| Some(0));
    timer.click(CANCEL_ID, NOON, now, |_| Some(5));
    let blocks = timer.blocks(NOON, now, true, true);
    assert!(action_ids(&blocks).contains(&CANCEL_ID));
    assert!(matches!(blocks.last(), Some(FlyoutBlock::Note(_))));
}

#[test]
fn a_shutdown_that_never_came_is_forgotten() {
    let now = Instant::now();
    let mut timer = ShutdownTimer::default();
    timer.click(SCHEDULE_ID, NOON, now, |_| Some(0));
    let deadline = now + Duration::from_hours(1);
    assert!(action_ids(&timer.blocks(NOON, deadline, true, true)).contains(&CANCEL_ID));
    assert_eq!(
        action_ids(&timer.blocks(NOON, deadline + EXPIRY_GRACE, true, true)),
        [SECTION_ID]
    );
}

#[test]
fn the_section_only_shows_when_opened_or_pending() {
    let now = Instant::now();
    let mut timer = ShutdownTimer::default();
    assert!(!timer.show_in_quick_settings(now));
    assert_eq!(timer.pending_label(now, true), None);

    timer.click(SECTION_ID, NOON, now, never_runs);
    assert!(timer.show_in_quick_settings(now));

    timer.click(SCHEDULE_ID, NOON, now, |_| Some(0));
    assert!(timer.show_in_quick_settings(now));
    assert!(timer.pending_label(now, true).is_some());

    timer.click(CANCEL_ID, NOON, now, |_| Some(0));
    assert!(!timer.show_in_quick_settings(now));
    assert_eq!(timer.pending_label(now, true), None);
}
