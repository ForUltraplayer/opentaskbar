use super::*;
use std::time::UNIX_EPOCH;

const DAY: LocalDate = (2026, 12, 16);
const NOTHING: [DueReminder; 0] = [];

#[test]
fn calendar_headings_follow_their_own_dates_and_locale() {
    let zh = loc::resolve_locale("zh-CN").unwrap();
    assert_eq!(
        calendar_day_text(zh, (2025, 7, 23), Some("星期三")),
        "7月23日 星期三 · 六月廿九"
    );
    assert_eq!(
        calendar_day_text(zh, (2025, 7, 25), None),
        "7月25日 · 闰六月初一"
    );
    let en = loc::resolve_locale("en-US").unwrap();
    let date = telemetry::format_month_day(en.tag(), 7, 23, false);
    assert_eq!(calendar_day_text(en, (2025, 7, 23), None), date);
    assert_eq!(
        calendar_day_text(en, (2025, 7, 23), Some("Wednesday")),
        format!("{date} Wednesday")
    );
}

fn at(date: LocalDate, hour: u32, minute: u32) -> LocalMoment {
    LocalMoment {
        date,
        minute: hour * 60 + minute,
    }
}

/// A fresh file path in its own temporary folder.
fn temp_file(name: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "otb-reminders-{name}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir.join(FILE_NAME)
}

fn texts(due: &[DueReminder]) -> Vec<&str> {
    due.iter().map(|d| d.text.as_str()).collect()
}

#[test]
fn parse_time_handles_24h_12h_and_rejects_invalid_inputs() {
    assert_eq!(parse_time("00:00"), Some(0));
    assert_eq!(parse_time("9:05"), Some(9 * 60 + 5));
    assert_eq!(parse_time("23:59"), Some(23 * 60 + 59));
    assert_eq!(parse_time("12:00 AM"), Some(0));
    assert_eq!(parse_time("12:30 PM"), Some(12 * 60 + 30));
    assert_eq!(parse_time("2:15 pm"), Some(14 * 60 + 15));
    assert_eq!(parse_time(""), None);
    assert_eq!(parse_time("24:00"), None);
    assert_eq!(parse_time("12:60"), None);
    assert_eq!(parse_time("13:00 PM"), None);
    assert_eq!(parse_time("0:15 AM"), None);
    assert_eq!(parse_time("9:5"), None);
    assert_eq!(default_target(9 * 60 + 7), 9 * 60 + 30);
    assert_eq!(default_target(23 * 60 + 50), LAST_MINUTE);
}

#[test]
fn add_rejects_empty_text_and_past_times() {
    let mut book = ReminderBook::default();
    let now = at(DAY, 12, 0);
    assert_eq!(
        book.add(at(DAY, 13, 0), "   ", now),
        Err(AddError::EmptyText)
    );
    assert_eq!(
        book.add(at(DAY, 12, 0), "now", now),
        Err(AddError::InThePast)
    );
    assert_eq!(
        book.add(at(DAY, 11, 59), "past", now),
        Err(AddError::InThePast)
    );
    assert_eq!(book.add(at(DAY, 12, 58), "  birthday ", now), Ok(1));
    assert_eq!(
        book.on_day(DAY).next().map(|r| r.text.as_str()),
        Some("birthday")
    );
}

#[test]
fn next_due_is_the_earliest_unshown_reminder() {
    let mut book = ReminderBook::default();
    let now = at((2026, 12, 1), 8, 0);
    assert_eq!(book.next_due(), None);
    book.add(at(DAY, 18, 0), "late", now).unwrap();
    book.add(at((2026, 12, 2), 9, 30), "soon", now).unwrap();
    book.add(at(DAY, 12, 58), "noon", now).unwrap();
    assert_eq!(book.next_due(), Some(at((2026, 12, 2), 9, 30)));
    // Once shown it no longer counts.
    assert_eq!(texts(&book.take_due(at((2026, 12, 2), 9, 30))), ["soon"]);
    assert_eq!(book.next_due(), Some(at(DAY, 12, 58)));
    // Removing the next one moves the schedule to the one after.
    let noon = book.on_day(DAY).next().unwrap().id;
    assert!(book.remove(noon));
    assert!(!book.remove(noon));
    assert_eq!(book.next_due(), Some(at(DAY, 18, 0)));
}

#[test]
fn take_due_shows_each_reminder_once_and_flags_late_ones() {
    let mut book = ReminderBook::default();
    let now = at(DAY, 8, 0);
    book.add(at(DAY, 9, 0), "early", now).unwrap();
    book.add(at(DAY, 12, 58), "birthday", now).unwrap();
    book.add(at(DAY, 13, 0), "later", now).unwrap();

    let due = book.take_due(at(DAY, 12, 58));
    assert_eq!(texts(&due), ["early", "birthday"]);
    assert!(due[0].missed, "shown hours late");
    assert!(!due[1].missed, "shown on time");
    assert_eq!(book.take_due(at(DAY, 12, 59)), NOTHING);
    // Shown reminders stay on their day until deleted.
    assert_eq!(book.on_day(DAY).count(), 3);
    assert!(book.on_day(DAY).take(2).all(|r| r.shown));
}

#[test]
fn wait_until_counts_seconds_across_days() {
    let now = at(DAY, 23, 59);
    assert_eq!(
        wait_until(now, 0, at((2026, 12, 17), 0, 0)),
        Duration::from_mins(1)
    );
    assert_eq!(
        wait_until(now, 30, at((2026, 12, 17), 0, 1)),
        Duration::from_secs(90)
    );
    assert_eq!(
        wait_until(at((2026, 12, 31), 12, 0), 0, at((2027, 1, 1), 12, 0)),
        Duration::from_hours(24)
    );
    // Already started: no wait.
    assert_eq!(wait_until(now, 10, at(DAY, 23, 59)), Duration::ZERO);
}

#[test]
fn json_round_trip_keeps_every_field() {
    let mut book = ReminderBook::default();
    let now = at(DAY, 8, 0);
    book.add(at(DAY, 12, 58), "babamın doğum günü", now)
        .unwrap();
    book.add(at((2027, 2, 28), 0, 5), "\"quoted\" text", now)
        .unwrap();
    book.take_due(at(DAY, 13, 0));
    let parsed = ReminderBook::from_json(&book.to_json()).expect("round trip");
    assert_eq!(parsed, book);
    assert!(parsed.on_day(DAY).next().unwrap().shown);
}

#[test]
fn from_json_rejects_other_files_and_skips_bad_entries() {
    assert_eq!(ReminderBook::from_json("not json"), None);
    assert_eq!(ReminderBook::from_json("[1, 2]"), None);
    assert_eq!(ReminderBook::from_json(r#"{"reminders": 3}"#), None);
    let book = ReminderBook::from_json(
        r#"{"version":1,"reminders":[
            {"id":1,"date":"2026-12-16","time":"12:58","text":"ok"},
            {"id":2,"date":"2026-02-30","time":"12:00","text":"no such day"},
            {"id":3,"date":"2026-12-16","time":"24:00","text":"no such time"},
            {"id":4,"date":"2026-12-16","time":"10:00","text":"  "},
            {"id":5,"date":"2026-12-16","time":"10:00"}
        ]}"#,
    )
    .expect("valid root");
    let kept: Vec<u64> = book.on_day(DAY).map(|r| r.id).collect();
    assert_eq!(kept, [1]);
}

#[test]
fn service_persists_across_restarts() {
    let path = temp_file("persist");
    let now = at(DAY, 8, 0);
    let mut service = ReminderService::with_path(path.clone());
    service
        .add(at(DAY, 12, 58), "birthday", now)
        .unwrap()
        .unwrap();
    service.add(at(DAY, 13, 0), "lunch", now).unwrap().unwrap();
    let lunch = service.book().on_day(DAY).nth(1).unwrap().id;
    service.remove(lunch).expect("saved");

    let mut restarted = ReminderService::with_path(path.clone());
    let kept: Vec<&str> = restarted
        .book()
        .on_day(DAY)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(kept, ["birthday"]);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn corrupt_file_is_set_aside_and_the_book_starts_empty() {
    let path = temp_file("corrupt");
    std::fs::write(&path, "{ broken").unwrap();
    let mut service = ReminderService::with_path(path.clone());
    assert_eq!(service.book(), &ReminderBook::default());
    let dir = path.parent().unwrap();
    let copies: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("reminders.json.invalid-"))
        .collect();
    assert_eq!(copies.len(), 1, "the unreadable file is kept");
    assert_eq!(
        std::fs::read_to_string(dir.join(&copies[0])).unwrap(),
        "{ broken"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn poll_catches_up_on_start_caps_sleep_for_dst_and_waits_for_next() {
    let path = temp_file("poll");
    let earlier = at(DAY, 8, 0);
    let mut first_run = ReminderService::with_path(path.clone());
    first_run
        .add(at(DAY, 9, 0), "missed", earlier)
        .unwrap()
        .unwrap();
    first_run
        .add(at(DAY, 13, 0), "upcoming", earlier)
        .unwrap()
        .unwrap();

    // Started again at 12:00:30, three hours after "missed" came due.
    let now = at(DAY, 12, 0);
    let wall = UNIX_EPOCH + Duration::from_secs(1_000_000);
    let mut service = ReminderService::with_path(path.clone());
    let due = service.poll(wall, || (now, 30));
    assert_eq!(texts(&due), ["missed"]);
    assert!(due[0].missed);

    // Within the 60 s cap, the clock is not even read.
    assert_eq!(
        service.poll(wall + Duration::from_secs(59), || panic!("still sleeping")),
        NOTHING
    );

    // At 60 s, the DST-safe cap wakes up and checks local time (still not due).
    assert_eq!(
        service.poll(wall + Duration::from_mins(1), || (at(DAY, 12, 1), 30)),
        NOTHING
    );

    // Once 13:00 arrives, "upcoming" fires.
    let due = service.poll(wall + Duration::from_secs(3600 - 30), || {
        (at(DAY, 13, 0), 0)
    });
    assert_eq!(texts(&due), ["upcoming"]);
    assert!(!due[0].missed);
    // Nothing left: polls stay idle.
    assert_eq!(
        service.poll(wall + Duration::from_hours(2), || panic!("idle")),
        NOTHING
    );

    // The shown state survives a restart, so nothing is shown twice.
    let mut restarted = ReminderService::with_path(path.clone());
    assert_eq!(restarted.poll(wall, || (at(DAY, 14, 0), 0)), NOTHING);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn adding_a_reminder_reschedules_the_wake_up() {
    let path = temp_file("reschedule");
    let now = at(DAY, 12, 0);
    let wall = UNIX_EPOCH + Duration::from_secs(1_000_000);
    let mut service = ReminderService::with_path(path.clone());
    assert_eq!(service.poll(wall, || (now, 0)), NOTHING);
    assert_eq!(service.poll(wall, || panic!("nothing scheduled")), NOTHING);
    service.add(at(DAY, 12, 1), "soon", now).unwrap().unwrap();
    assert_eq!(service.poll(wall, || (now, 0)), NOTHING);
    let due = service.poll(wall + Duration::from_mins(1), || (at(DAY, 12, 1), 0));
    assert_eq!(texts(&due), ["soon"]);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn panel_creates_lists_and_deletes_a_reminder() {
    let path = temp_file("panel");
    let mut service = ReminderService::with_path(path.clone());
    let mut panel = ReminderPanel::default();
    let now = at((2026, 12, 6), 9, 7);

    panel.click(CREATE_ID, DAY, &mut service, now);
    // Another day starts at 09:00; the typed time replaces it.
    assert!(matches!(panel.mode, Mode::Creating { minute: 540, .. }));
    panel.click(SAVE_ID, DAY, &mut service, now);
    assert_eq!(panel.notice, Notice::EmptyText);
    panel.commit(TEXT_ID, " babamın doğum günü ");
    panel.commit(TIME_ID, "nonsense");
    assert_eq!(panel.notice, Notice::InvalidTime);
    panel.commit(TIME_ID, "12:58");
    assert_eq!(panel.notice, Notice::None);
    panel.click(SAVE_ID, DAY, &mut service, now);
    assert_eq!(panel.mode, Mode::Viewing);
    assert_eq!(
        service
            .book()
            .on_day(DAY)
            .next()
            .map(|r| (r.at, r.text.as_str())),
        Some((at(DAY, 12, 58), "babamın doğum günü"))
    );

    // The first row arms the delete; Delete removes it.
    panel.click(ROW_BASE, DAY, &mut service, now);
    assert!(matches!(panel.mode, Mode::ConfirmDelete(_)));
    panel.click(DELETE_ID, DAY, &mut service, now);
    assert_eq!(panel.mode, Mode::Viewing);
    assert!(!service.book().has_on(DAY));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn panel_refuses_a_time_that_already_passed_today() {
    let path = temp_file("past");
    let mut service = ReminderService::with_path(path.clone());
    let mut panel = ReminderPanel::default();
    let now = at(DAY, 12, 0);
    panel.click(CREATE_ID, DAY, &mut service, now);
    // Today's default is ahead of now.
    assert!(matches!(panel.mode, Mode::Creating { minute, .. } if minute > now.minute));
    panel.commit(TEXT_ID, "call");
    panel.commit(TIME_ID, "11:00");
    panel.click(SAVE_ID, DAY, &mut service, now);
    assert_eq!(panel.notice, Notice::InThePast);
    assert!(!service.book().has_on(DAY));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn panel_ids_do_not_overlap_the_calendar() {
    for calendar_id in [1, 2, 3, 4, 5, 6, 10, 11]
        .into_iter()
        .chain(100..100 + opentaskbar_ui::flyout::CalendarWeeks::CELLS)
    {
        assert!(!owns(calendar_id), "{calendar_id}");
    }
    assert!(owns(CREATE_NOTE_ID) && owns(CREATE_ID) && owns(DELETE_ID) && owns(ROW_BASE));
}

#[test]
fn day_notes_work_on_any_date_persist_and_never_fire_toasts() {
    let path = temp_file("day_notes");
    let past_day = (2025, 1, 15);
    let now = at(DAY, 12, 0);
    let mut service = ReminderService::with_path(path.clone());
    let mut panel = ReminderPanel::default();

    panel.click(CREATE_NOTE_ID, past_day, &mut service, now);
    assert!(matches!(panel.mode, Mode::CreatingNote { .. }));
    panel.commit(TEXT_ID, "  Release checklist  ");
    panel.click(SAVE_ID, past_day, &mut service, now);
    assert_eq!(panel.mode, Mode::Viewing);
    assert_eq!(panel.notice, Notice::None);
    assert!(service.book().has_note_on(past_day));
    assert!(!service.book().has_reminder_on(past_day));
    assert_eq!(service.book().next_due(), None);

    // Notes survive JSON round-trip and never produce due toasts.
    let mut restarted = ReminderService::with_path(path.clone());
    assert!(restarted.book().has_note_on(past_day));
    let entry = restarted.book().on_day(past_day).next().unwrap();
    assert_eq!(entry.kind, EntryKind::Note);
    assert_eq!(entry.text, "Release checklist");
    assert_eq!(
        restarted.poll(UNIX_EPOCH + Duration::from_secs(1_000_000), || (now, 0)),
        NOTHING
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
