use super::*;

fn utc(year: i64, month: i64, day: i64, hour: i64, min: i64, sec: i64) -> i64 {
    days_from_civil(year, month, day) * 86_400 + hour * 3600 + min * 60 + sec
}

#[test]
fn unfolds_crlf_and_lf_folded_lines() {
    let raw = "BEGIN:VCALENDAR\r\nSUMMARY:Quarterly Product\r\n  Roadmap\r\n\tReview\r\nDESCRIPTION:Join at https://meet.goo\r\n gle.com/abc-defg-hij\r\nEND:VCALENDAR\r\n";
    let lines = unfold_ics_lines(raw);
    assert_eq!(lines[0], "BEGIN:VCALENDAR");
    assert_eq!(lines[1], "SUMMARY:Quarterly Product RoadmapReview");
    assert_eq!(
        lines[2],
        "DESCRIPTION:Join at https://meet.google.com/abc-defg-hij"
    );
    assert_eq!(lines[3], "END:VCALENDAR");
}

#[test]
fn parses_utc_floating_tzid_and_all_day_events_and_ignores_valarm() {
    let ics = concat!(
        "BEGIN:VCALENDAR\r\n",
        "VERSION:2.0\r\n",
        "BEGIN:VTIMEZONE\r\n",
        "TZID:Custom/Zone\r\n",
        "BEGIN:STANDARD\r\n",
        "TZOFFSETTO:+0200\r\n",
        "END:STANDARD\r\n",
        "END:VTIMEZONE\r\n",
        "BEGIN:VEVENT\r\n",
        "UID:utc-1\r\n",
        "SUMMARY:Design Sync\\, Q4\r\n",
        "DTSTART:20261207T140000Z\r\n",
        "DTEND:20261207T144500Z\r\n",
        "BEGIN:VALARM\r\n",
        "ACTION:DISPLAY\r\n",
        "DESCRIPTION:Reminder should not overwrite event\r\n",
        "DURATION:PT5M\r\n",
        "END:VALARM\r\n",
        "END:VEVENT\r\n",
        "BEGIN:VEVENT\r\n",
        "UID:float-1\r\n",
        "SUMMARY:Local Standup\r\n",
        "DTSTART:20261207T160000\r\n",
        "DURATION:PT30M\r\n",
        "END:VEVENT\r\n",
        "BEGIN:VEVENT\r\n",
        "UID:tz-1\r\n",
        "SUMMARY:Zone Check\r\n",
        "DTSTART;TZID=\"Custom/Zone\":20261207T180000\r\n",
        "DURATION:PT1H\r\n",
        "END:VEVENT\r\n",
        "BEGIN:VEVENT\r\n",
        "UID:allday-1\r\n",
        "SUMMARY:Release Day\r\n",
        "DTSTART;VALUE=DATE:20261207\r\n",
        "DTEND;VALUE=DATE:20261208\r\n",
        "END:VEVENT\r\n",
        "END:VCALENDAR\r\n",
    );
    let now = utc(2026, 12, 7, 13, 0, 0);
    let local_offset = 3 * 3600; // UTC+3
    let events = parse_ics_window(ics, now, local_offset);
    assert_eq!(events.len(), 4);

    let allday = events.iter().find(|e| e.uid == "allday-1").unwrap();
    assert!(allday.all_day);
    assert_eq!(allday.start_unix, utc(2026, 12, 7, 0, 0, 0) - local_offset);
    assert_eq!(allday.end_unix - allday.start_unix, 86_400);

    let utc_ev = events.iter().find(|e| e.uid == "utc-1").unwrap();
    assert!(!utc_ev.all_day);
    assert_eq!(utc_ev.summary, "Design Sync, Q4");
    assert_eq!(utc_ev.start_unix, utc(2026, 12, 7, 14, 0, 0));
    assert_eq!(utc_ev.end_unix, utc(2026, 12, 7, 14, 45, 0));

    let float_ev = events.iter().find(|e| e.uid == "float-1").unwrap();
    assert_eq!(
        float_ev.start_unix,
        utc(2026, 12, 7, 16, 0, 0) - local_offset
    );
    assert_eq!(float_ev.end_unix - float_ev.start_unix, 1800);

    let tz_ev = events.iter().find(|e| e.uid == "tz-1").unwrap();
    assert_eq!(tz_ev.start_unix, utc(2026, 12, 7, 16, 0, 0));
    assert_eq!(tz_ev.end_unix - tz_ev.start_unix, 3600);
}

#[test]
fn expands_daily_and_weekly_rrule_with_byday_exdate_and_cancelled_skips() {
    // 2026-12-07 is a Monday.
    let ics = concat!(
        "BEGIN:VCALENDAR\r\n",
        "VERSION:2.0\r\n",
        // Daily rule starting 3 years ago (verifies O(1) fast-forward).
        "BEGIN:VEVENT\r\n",
        "UID:daily-standup\r\n",
        "SUMMARY:Daily Standup\r\n",
        "DTSTART:20230101T090000Z\r\n",
        "DURATION:PT15M\r\n",
        "RRULE:FREQ=DAILY;INTERVAL=1\r\n",
        "EXDATE:20261208T090000Z\r\n",
        "END:VEVENT\r\n",
        // Weekly rule on Mon & Wed with UNTIL on 2026-12-08 (so Wed Dec 9 is excluded).
        "BEGIN:VEVENT\r\n",
        "UID:weekly-sync\r\n",
        "SUMMARY:Team Sync\r\n",
        "DTSTART:20261130T150000Z\r\n",
        "DURATION:PT30M\r\n",
        "RRULE:FREQ=WEEKLY;BYDAY=MO,WE;UNTIL=20261208T235959Z\r\n",
        "END:VEVENT\r\n",
        // Cancelled event must be skipped.
        "BEGIN:VEVENT\r\n",
        "UID:cancelled-1\r\n",
        "SUMMARY:Cancelled Call\r\n",
        "STATUS:CANCELLED\r\n",
        "DTSTART:20261207T110000Z\r\n",
        "DTEND:20261207T120000Z\r\n",
        "END:VEVENT\r\n",
        "END:VCALENDAR\r\n",
    );

    let now = utc(2026, 12, 7, 10, 0, 0);
    let events = parse_ics_window(ics, now, 0);

    // Check the original live slice of the wider grid expansion.
    let events: Vec<_> = events
        .into_iter()
        .filter(|ev| {
            ev.end_unix > now - CALENDAR_WINDOW_PAST_SECS
                && ev.start_unix <= now + CALENDAR_WINDOW_FUTURE_SECS
        })
        .collect();
    // Daily standup should appear on Dec 7 and Dec 9, skipping Dec 8 (EXDATE).
    let daily: Vec<i64> = events
        .iter()
        .filter(|e| e.uid == "daily-standup")
        .map(|e| e.start_unix)
        .collect();
    assert_eq!(
        daily,
        vec![utc(2026, 12, 7, 9, 0, 0), utc(2026, 12, 9, 9, 0, 0)]
    );

    // Weekly sync should appear on Mon Dec 7 only (Wed Dec 9 is past UNTIL).
    let weekly: Vec<i64> = events
        .iter()
        .filter(|e| e.uid == "weekly-sync")
        .map(|e| e.start_unix)
        .collect();
    assert_eq!(weekly, vec![utc(2026, 12, 7, 15, 0, 0)]);

    // Cancelled event must not appear.
    assert!(events.iter().all(|e| e.uid != "cancelled-1"));
}

#[test]
fn expands_monthly_rrule_and_respects_count_and_recurrence_id_override() {
    let ics = concat!(
        "BEGIN:VCALENDAR\r\n",
        "BEGIN:VEVENT\r\n",
        "UID:monthly-allhands\r\n",
        "SUMMARY:Monthly All-Hands\r\n",
        "DTSTART:20261005T160000Z\r\n",
        "DURATION:PT1H\r\n",
        "RRULE:FREQ=MONTHLY;BYDAY=1MO;COUNT=3\r\n",
        "END:VEVENT\r\n",
        // Override the Dec 7 instance (1st Monday of Dec 2026) to 17:00 UTC.
        "BEGIN:VEVENT\r\n",
        "UID:monthly-allhands\r\n",
        "RECURRENCE-ID:20261207T160000Z\r\n",
        "SUMMARY:Monthly All-Hands (Moved)\r\n",
        "DTSTART:20261207T170000Z\r\n",
        "DURATION:PT1H\r\n",
        "END:VEVENT\r\n",
        "END:VCALENDAR\r\n",
    );
    let now = utc(2026, 12, 7, 12, 0, 0);
    let events = parse_ics_window(ics, now, 0);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].start_unix, utc(2026, 11, 2, 16, 0, 0));
    assert_eq!(events[1].summary, "Monthly All-Hands (Moved)");
    assert_eq!(events[1].start_unix, utc(2026, 12, 7, 17, 0, 0));
}

#[test]
fn extracts_meeting_links_for_major_providers_and_rejects_unsafe_urls() {
    let meet = extract_meeting_link(
        Some("https://meet.google.com/abc-defg-hij"),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(meet.provider, MeetingProvider::GoogleMeet);
    assert_eq!(meet.url, "https://meet.google.com/abc-defg-hij");

    let zoom = extract_meeting_link(
        None,
        None,
        Some("Zoom Room"),
        Some("Join Zoom Meeting: https://acme.zoom.us/j/98765432109?pwd=xyz."),
    )
    .unwrap();
    assert_eq!(zoom.provider, MeetingProvider::Zoom);
    assert_eq!(zoom.url, "https://acme.zoom.us/j/98765432109?pwd=xyz");

    let teams = extract_meeting_link(
        None,
        None,
        None,
        Some("<https://teams.microsoft.com/l/meetup-join/19%3ameeting_abc/0>"),
    )
    .unwrap();
    assert_eq!(teams.provider, MeetingProvider::Teams);
    assert_eq!(
        teams.url,
        "https://teams.microsoft.com/l/meetup-join/19%3ameeting_abc/0"
    );

    let discord =
        extract_meeting_link(None, None, Some("https://discord.gg/opentaskbar"), None).unwrap();
    assert_eq!(discord.provider, MeetingProvider::Discord);

    let webex = extract_meeting_link(
        None,
        Some("https://company.webex.com/meet/alex"),
        None,
        None,
    )
    .unwrap();
    assert_eq!(webex.provider, MeetingProvider::Webex);

    let jitsi =
        extract_meeting_link(None, None, None, Some("(https://meet.jit.si/WeeklySync)")).unwrap();
    assert_eq!(jitsi.provider, MeetingProvider::Jitsi);
    assert_eq!(jitsi.url, "https://meet.jit.si/WeeklySync");

    // Insecure http:// and non-https schemes must never be returned.
    assert!(
        extract_meeting_link(
            Some("http://meet.google.com/abc-defg-hij"),
            Some("javascript:alert(1)"),
            Some("file:///C:/Windows/calc.exe"),
            Some("https://user:pass@meet.google.com/abc-defg-hij"),
        )
        .is_none()
    );
}

#[test]
fn validates_https_urls_and_classifies_sources() {
    assert!(is_safe_https_url(
        "https://calendar.google.com/calendar/ical/abc/basic.ics"
    ));
    assert!(!is_safe_https_url(
        "http://calendar.google.com/calendar/ical/abc/basic.ics"
    ));
    assert!(!is_safe_https_url("https://calendar.google.com/a b"));
    assert!(!is_safe_https_url(
        "https://user@calendar.google.com/basic.ics"
    ));
    assert!(!is_safe_https_url("file:///C:/cal.ics"));

    assert_eq!(
        classify_calendar_source(
            "  https://outlook.office365.com/owa/calendar/a/reachcalendar.ics  "
        ),
        Some(CalendarSourceKind::HttpsUrl(
            "https://outlook.office365.com/owa/calendar/a/reachcalendar.ics".to_owned()
        ))
    );
    assert_eq!(
        classify_calendar_source(r#" "C:\Users\Alex\work.ics" "#),
        Some(CalendarSourceKind::LocalFile(PathBuf::from(
            r"C:\Users\Alex\work.ics"
        )))
    );
    assert!(classify_calendar_source("http://example.com/cal.ics").is_none());
    assert!(classify_calendar_source("not-a-calendar.txt").is_none());
    assert!(classify_calendar_source("   ").is_none());
}

#[test]
fn evaluates_in_meeting_upcoming_soon_later_and_free_states() {
    let make = |uid: &str, start_h: i64, start_m: i64, dur_m: i64, link: bool| CalendarEvent {
        uid: uid.to_owned(),
        summary: uid.to_owned(),
        start_unix: utc(2026, 12, 7, start_h, start_m, 0),
        end_unix: utc(2026, 12, 7, start_h, start_m, 0) + dur_m * 60,
        all_day: false,
        location: None,
        meeting: link.then(|| MeetingLink {
            provider: MeetingProvider::GoogleMeet,
            url: "https://meet.google.com/abc-defg-hij".to_owned(),
        }),
    };
    let events = vec![
        CalendarEvent {
            uid: "holiday".to_owned(),
            summary: "Company Day".to_owned(),
            start_unix: utc(2026, 12, 7, 0, 0, 0),
            end_unix: utc(2026, 12, 8, 0, 0, 0),
            all_day: true,
            location: None,
            meeting: None,
        },
        make("Standup", 10, 0, 30, true),
        make("Design", 14, 30, 45, false),
        CalendarEvent {
            uid: "tomorrow".to_owned(),
            summary: "Tomorrow Kickoff".to_owned(),
            start_unix: utc(2026, 12, 8, 9, 0, 0),
            end_unix: utc(2026, 12, 8, 9, 30, 0),
            all_day: false,
            location: None,
            meeting: None,
        },
    ];

    // 10:12 -> InMeeting (18m remaining), all-day hidden when show_all_day = false.
    let in_call = evaluate_calendar_view(&events, utc(2026, 12, 7, 10, 12, 0), 0, false);
    assert_eq!(in_call.mood, CalendarMood::InMeeting);
    assert_eq!(in_call.current.as_ref().unwrap().uid, "Standup");
    assert_eq!(in_call.minutes_remaining, Some(18));
    assert_eq!(in_call.next.as_ref().unwrap().uid, "Design");
    assert!(in_call.upcoming.iter().all(|e| !e.all_day));

    // 09:52 -> UpcomingSoon (8m until Standup).
    let soon = evaluate_calendar_view(&events, utc(2026, 12, 7, 9, 52, 0), 0, true);
    assert_eq!(soon.mood, CalendarMood::UpcomingSoon);
    assert!(soon.current.is_none());
    assert_eq!(soon.next.as_ref().unwrap().uid, "Standup");
    assert_eq!(soon.minutes_until_next, Some(8));
    assert!(soon.upcoming.iter().any(|e| e.all_day));

    // 11:00 -> UpcomingLater (Design at 14:30 today).
    let later = evaluate_calendar_view(&events, utc(2026, 12, 7, 11, 0, 0), 0, false);
    assert_eq!(later.mood, CalendarMood::UpcomingLater);
    assert_eq!(later.next.as_ref().unwrap().uid, "Design");

    // 16:00 -> Free today (only tomorrow's event remains).
    let free = evaluate_calendar_view(&events, utc(2026, 12, 7, 16, 0, 0), 0, false);
    assert_eq!(free.mood, CalendarMood::Free);
    assert!(free.current.is_none());
    assert_eq!(free.next.as_ref().unwrap().uid, "tomorrow");
}

#[test]
fn parse_ics_rejects_malformed_multibyte_dates_without_panicking() {
    let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:bad-all-day\r\n\
SUMMARY:Corrupt all-day\r\n\
DTSTART;VALUE=DATE:1234\u{4F60}a\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:bad-dt\r\n\
SUMMARY:Corrupt datetime\r\n\
DTSTART:abc\u{4F60}deT123456\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:valid-event\r\n\
SUMMARY:Valid Sync\r\n\
DTSTART:20261207T140000Z\r\n\
DTEND:20261207T143000Z\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    let now = utc(2026, 12, 7, 13, 0, 0);
    let events = parse_ics_window(ics, now, 0);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].uid, "valid-event");
}

#[test]
fn grid_window_is_bounded_and_preserves_live_meetings() {
    let now = utc(2026, 12, 7, 9, 0, 0);
    let series = "BEGIN:VEVENT\nUID:daily\nDTSTART:20260101T090000Z\nDURATION:PT15M\nRRULE:FREQ=DAILY\nEND:VEVENT\n";
    let events = parse_ics_window(&format!("BEGIN:VCALENDAR\n{series}END:VCALENDAR"), now, 0);
    assert_eq!(events.len(), 136);
    assert_eq!(events[0].start_unix, now - 45 * SECONDS_PER_DAY);
    assert_eq!(events[135].start_unix, now + 90 * SECONDS_PER_DAY);
    assert_eq!(
        evaluate_calendar_view(&events, now, 0, true),
        evaluate_calendar_view(&events[45..48], now, 0, true)
    );

    let many = (0..10)
        .map(|i| series.replace("UID:daily", &format!("UID:{i}")))
        .collect::<String>();
    let events = parse_ics_window(&format!("BEGIN:VCALENDAR\n{many}END:VCALENDAR"), now, 0);
    assert_eq!(events.len(), 1_000);
    assert!(
        events
            .iter()
            .any(|ev| ev.uid == "9" && ev.start_unix == now)
    );
}
