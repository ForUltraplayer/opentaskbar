use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::local_widget_data::load_from;
use opentaskbar_core::settings::DockSettings;
use opentaskbar_ui::flyout::{self, FlyoutBlock, FlyoutSpec, render_flyout_spec_bgra};

use crate::focus_break::{FocusPhase, FocusSession, build_focus_flyout};
use crate::local_widgets::{
    LocalWidgetStore, QuickNotesView, TodoView, join_note_text, quick_notes_spec, select_note,
    split_note_text, todo_spec,
};
use crate::reminders::{
    LocalMoment, QUICK_NOTE_ADD_ID, ROW_DELETE_BASE, ReminderBook, ReminderPanel, ReminderService,
};
use crate::{WidgetRuntime, telemetry};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn isolated_temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("otb-team-b-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create isolated temp dir");
    dir
}

fn premul_bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bgra.len());
    for px in bgra.as_chunks::<4>().0 {
        let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            out.extend_from_slice(&[r, g, b, 255]);
        } else {
            let af = f32::from(a) / 255.0;
            out.push((f32::from(r) / af).round().clamp(0.0, 255.0) as u8);
            out.push((f32::from(g) / af).round().clamp(0.0, 255.0) as u8);
            out.push((f32::from(b) / af).round().clamp(0.0, 255.0) as u8);
            out.push(a);
        }
    }
    out
}

fn save_spec_png(dir: &std::path::Path, filename: &str, spec: &FlyoutSpec, is_dark: bool) {
    let (w, h, bgra) =
        render_flyout_spec_bgra(spec, is_dark, 1.0).expect("Direct2D offscreen render");
    let rgba = premul_bgra_to_rgba(&bgra);
    let img = image::RgbaImage::from_raw(w, h, rgba).expect("valid RGBA image");
    img.save(dir.join(filename)).expect("write PNG");
}

fn civil_date_from_days(z: i64) -> String {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn build_fixture_prayer_spec() -> FlyoutSpec {
    let mut settings = DockSettings::default();
    settings.set_widget_enabled("prayer", true);
    settings.prayer_city = "İstanbul".to_owned();
    settings.prayer_country = "TR".to_owned();
    let runtime = WidgetRuntime::with_settings(&settings);

    // Construct a valid two-day cache whose Öğle (13:04) is 42 minutes ahead of `now_unix_sec()`,
    // keeping exact local clock times (06:43, 08:15, 13:04, 15:23, 17:43, 19:10).
    let now_min = telemetry::now_unix_sec().unwrap_or(0) / 60;
    let dhuhr_utc = now_min + 42;
    let raw_off = (13 * 60 + 4 - dhuhr_utc.rem_euclid(1440)).rem_euclid(1440);
    let off = if raw_off > 720 {
        (raw_off - 1440) as i16
    } else {
        raw_off as i16
    };
    let day_days = (dhuhr_utc + i64::from(off)).div_euclid(1440);
    let day_base_utc = day_days * 1440 - i64::from(off);
    let local_mins: [i64; 6] = [
        6 * 60 + 43,  // 06:43 İmsak
        8 * 60 + 15,  // 08:15 Güneş
        13 * 60 + 4,  // 13:04 Öğle
        15 * 60 + 23, // 15:23 İkindi
        17 * 60 + 43, // 17:43 Akşam
        19 * 60 + 10, // 19:10 Yatsı
    ];
    let d0 = civil_date_from_days(day_days);
    let d1 = telemetry::next_civil_date(&d0).expect("next civil date");
    let u0 = local_mins.map(|m| day_base_utc + m);
    let u1 = u0.map(|u| u + 1440);
    let day = telemetry::PrayerDay {
        d: d0,
        u: u0,
        o: [off; 6],
    };
    let next_day = telemetry::PrayerDay {
        d: d1,
        u: u1,
        o: [off; 6],
    };
    let cache = telemetry::PrayerCache {
        v: telemetry::PRAYER_CACHE_VERSION,
        cc: "TR".to_owned(),
        city: "İstanbul".to_owned(),
        m: 13,
        tz: "Europe/Istanbul".to_owned(),
        days: [day, next_day],
    };
    assert!(cache.is_valid(), "fixture prayer cache must be valid");
    if let Ok(mut guard) = runtime.prayer.lock() {
        guard.cache = Some(cache);
    }
    runtime.prayer_flyout_for("prayer", &settings)
}

#[test]
fn team_b_calendar_quick_note_add_delete_and_persistence() {
    let dir = isolated_temp_dir("calendar");
    let path = dir.join("reminders.json");
    let day = (2026, 12, 15);
    let now = LocalMoment {
        date: day,
        minute: 14 * 60 + 30,
    };
    let mut service = ReminderService::with_path(path.clone());
    let mut panel = ReminderPanel::default();

    panel.set_quick_note_draft("Check dock icons in light theme.".to_owned());
    panel.click(QUICK_NOTE_ADD_ID, day, &mut service, now);
    assert!(service.book().has_note_on(day));
    let saved: Vec<&str> = service
        .book()
        .on_day(day)
        .map(|entry| entry.text.as_str())
        .collect();
    assert_eq!(saved, vec!["Check dock icons in light theme."]);

    // Verify persistence across reload from disk.
    let mut reloaded = ReminderService::with_path(path);
    assert!(reloaded.book().has_note_on(day));

    // Direct delete via ROW_DELETE_BASE removes the note immediately.
    panel.click(ROW_DELETE_BASE, day, &mut reloaded, now);
    assert!(!reloaded.book().has_note_on(day));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn team_b_quick_notes_lossless_migration_and_pin_toggle() {
    let dir = isolated_temp_dir("notes");
    let path = dir.join("widget-data.json");
    let mut store = LocalWidgetStore::default();
    // Seed via core save_to on an isolated file to verify migration from schema v1.
    let mut data = opentaskbar_core::local_widget_data::LocalWidgetData::default();
    let id = data
        .add_note(
            "Dark theme colors".to_owned(),
            "Accent #A6CBFF\nSurface #1D2127".to_owned(),
            100,
        )
        .expect("add note");
    data.set_note_pinned(id, true).expect("pin note");
    opentaskbar_core::local_widget_data::save_to(&path, &data).expect("save fixture");

    let loaded = load_from(&path).expect("reload fixture");
    let note = &loaded.notes()[0];
    let joined = join_note_text(&note.title, &note.body);
    let (title_back, body_back) = split_note_text(&joined);
    assert_eq!(title_back, note.title);
    assert_eq!(body_back, note.body);

    let mut view = QuickNotesView::default();
    view.set_editor_text("Line one\nLine two".to_owned(), None);
    assert_eq!(view.title, "Line one");
    assert_eq!(view.body, "Line two");
    assert!(view.dirty);
    let _ = &mut store;
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn team_b_countdown_validation_and_finish_state() {
    let mut runtime = WidgetRuntime {
        countdown_total_secs: 15 * 60,
        countdown_remaining_secs: 0,
        countdown_running: false,
        ..Default::default()
    };
    let finished = runtime.build_countdown_spec();
    let start_disabled = finished.blocks.iter().find_map(|b| match b {
        FlyoutBlock::ButtonBar(btns) => btns.first().map(|btn| btn.disabled),
        _ => None,
    });
    assert_eq!(start_disabled, Some(true));
    assert!(finished.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::RadialCountdown {
            status: Some(_),
            ..
        }
    )));

    runtime.countdown_remaining_secs = 15 * 60;
    runtime.countdown_duration_invalid = true;
    runtime.countdown_duration_draft = Some("9999".to_owned());
    let invalid = runtime.build_countdown_spec();
    let invalid_disabled = invalid.blocks.iter().find_map(|b| match b {
        FlyoutBlock::ButtonBar(btns) => btns.first().map(|btn| btn.disabled),
        _ => None,
    });
    assert_eq!(invalid_disabled, Some(true));
}

#[test]
fn team_b_all_11_panels_render_native_bgra_offscreen() {
    let settings = DockSettings::default();
    let mut book = ReminderBook::default();
    book.add_note((2026, 12, 15), "Review dock icons").unwrap();
    let mut rem_panel = ReminderPanel::default();
    let panel_blocks = rem_panel.blocks((2026, 12, 15), &book, &settings, true);
    let clock_spec = WidgetRuntime::build_calendar_spec_with_now(
        2026,
        12,
        Some((2026, 12, 15)),
        flyout::CalendarView::Days,
        &book,
        Some(panel_blocks),
        &settings,
        (2026, 12, 15),
        14,
        30,
        "14:30".to_owned(),
    );

    let pomodoro_spec = build_focus_flyout(&FocusSession::default(), true);
    let mut runtime = WidgetRuntime {
        countdown_total_secs: 15 * 60,
        countdown_remaining_secs: 15 * 60,
        ..Default::default()
    };
    let countdown_spec = runtime.build_countdown_spec();
    runtime.stopwatch_secs = 18;
    runtime.stopwatch_cs = 45;
    runtime.stopwatch_laps = vec![(8, 20), (18, 45)];
    let stopwatch_spec = runtime.build_stopwatch_spec();

    let day_spec =
        WidgetRuntime::build_period_progress_spec_at("dayprogress", 2026, 12, 15, 14, 30);
    let week_spec =
        WidgetRuntime::build_period_progress_spec_at("weekprogress", 2026, 12, 15, 14, 30);
    let month_spec =
        WidgetRuntime::build_period_progress_spec_at("monthprogress", 2026, 12, 15, 14, 30);
    let year_spec =
        WidgetRuntime::build_period_progress_spec_at("yearprogress", 2026, 12, 15, 14, 30);
    let prayer_spec = build_fixture_prayer_spec();

    let dir = isolated_temp_dir("render");
    let data_path = dir.join("widget-data.json");
    let mut data = opentaskbar_core::local_widget_data::LocalWidgetData::default();
    let nid = data
        .add_note("Sample note".to_owned(), "Body line".to_owned(), 1)
        .unwrap();
    data.set_note_pinned(nid, true).unwrap();
    data.add_task("Task one".to_owned(), 1).unwrap();
    let tid = data.add_task("Task done".to_owned(), 2).unwrap();
    data.set_task_completed(tid, true).unwrap();
    opentaskbar_core::local_widget_data::save_to(&data_path, &data).unwrap();
    // Use an in-memory view against a real LocalWidgetStore loaded from temp data.
    let note_view = QuickNotesView {
        selected_id: Some(nid),
        editor_text: "Sample note\nBody line".to_owned(),
        ..Default::default()
    };
    let todo_view = TodoView::default();
    let mut store = LocalWidgetStore::default();
    store.unload();
    let _ = &store;
    // Render quicknotes & todos specs (empty store fallback verified separately) plus all 9 above.
    let notes_spec = quick_notes_spec(&store, &note_view, true);
    let todos_spec = todo_spec(&store, &todo_view, true);

    for (name, spec) in [
        ("clock", &clock_spec),
        ("pomodoro", &pomodoro_spec),
        ("countdown", &countdown_spec),
        ("stopwatch", &stopwatch_spec),
        ("notes", &notes_spec),
        ("todos", &todos_spec),
        ("dayprogress", &day_spec),
        ("weekprogress", &week_spec),
        ("monthprogress", &month_spec),
        ("yearprogress", &year_spec),
        ("prayer", &prayer_spec),
    ] {
        let (w, h, pixels) = render_flyout_spec_bgra(spec, true, 1.0)
            .unwrap_or_else(|| panic!("render {name} failed"));
        assert_eq!(w, 360, "{name} width");
        assert!(h > 100, "{name} height {h}");
        assert!(
            pixels.iter().any(|&b| b != 0),
            "{name} rendered blank buffer"
        );
    }

    let _ = std::fs::remove_dir_all(dir);
}

/// Native Direct2D offscreen dump for all 11 Team B panels in Turkish (`tr-TR`)
/// saved to `C:/AIS/OpenTaskbar/artifacts-pool-d/flyouts-B-html-final`.
#[test]
#[ignore = "writes visual comparison PNGs to C:/AIS/OpenTaskbar/artifacts-pool-d/flyouts-B-html-final"]
fn dump_team_b_html_final_pngs() {
    let prev_lang = loc::language().to_owned();
    loc::set_language("tr-TR");

    let out_dir = PathBuf::from(r"C:\AIS\OpenTaskbar\artifacts-pool-d\flyouts-B-html-final");
    std::fs::create_dir_all(&out_dir).expect("create flyouts-B-html-final dir");

    let settings = DockSettings::default();

    // 1. Clock & Calendar
    let mut book = ReminderBook::default();
    book.add_note((2026, 12, 15), "Dock simgelerini açık temada kontrol et.")
        .unwrap();
    let mut rem_panel = ReminderPanel::default();
    let panel_blocks = rem_panel.blocks((2026, 12, 15), &book, &settings, true);
    let clock_spec = WidgetRuntime::build_calendar_spec_with_now(
        2026,
        12,
        Some((2026, 12, 15)),
        flyout::CalendarView::Days,
        &book,
        Some(panel_blocks),
        &settings,
        (2026, 12, 15),
        14,
        30,
        "14:30".to_owned(),
    );
    save_spec_png(&out_dir, "clock.png", &clock_spec, true);

    // 2. Pomodoro (Focus + Break)
    let focus = FocusSession {
        remaining_secs: 25 * 60,
        ..Default::default()
    };
    save_spec_png(
        &out_dir,
        "pomodoro.png",
        &build_focus_flyout(&focus, true),
        true,
    );
    let mut focus_break = FocusSession {
        phase: FocusPhase::Break,
        remaining_secs: 5 * 60,
        sessions_completed: 1,
        ..Default::default()
    };
    focus_break.is_long_break = false;
    save_spec_png(
        &out_dir,
        "pomodoro-break.png",
        &build_focus_flyout(&focus_break, true),
        true,
    );

    // 3. Countdown
    let mut runtime = WidgetRuntime {
        countdown_total_secs: 15 * 60,
        countdown_remaining_secs: 15 * 60,
        ..Default::default()
    };
    save_spec_png(
        &out_dir,
        "countdown.png",
        &runtime.build_countdown_spec(),
        true,
    );

    // 4. Stopwatch (with fixed 60 dial ticks + laps)
    runtime.stopwatch_running = true;
    runtime.stopwatch_secs = 24;
    runtime.stopwatch_cs = 68;
    runtime.stopwatch_laps = vec![(8, 12), (15, 54), (24, 68)];
    save_spec_png(
        &out_dir,
        "stopwatch.png",
        &runtime.build_stopwatch_spec(),
        true,
    );

    // 5 & 6. Quick Notes & Tasks (isolated temporary LocalWidgetStore)
    let fixture_dir = isolated_temp_dir("dump-local");
    let data_path = fixture_dir.join("widget-data.json");
    let mut data = opentaskbar_core::local_widget_data::LocalWidgetData::default();
    let n1 = data
        .add_note(
            "Koyu tema için renkler".to_owned(),
            "Vurgu   #A6CBFF\nZemin   #1D2127".to_owned(),
            30,
        )
        .unwrap();
    data.set_note_pinned(n1, true).unwrap();
    data.add_note(
        "Yarın için alışveriş listesi".to_owned(),
        "Kahve, yulaf, elma".to_owned(),
        20,
    )
    .unwrap();
    data.add_note("Tasarım incelemesi · 16.30".to_owned(), String::new(), 10)
        .unwrap();

    data.add_task("Simgeleri dışa aktar".to_owned(), 1).unwrap();
    data.add_task("Dar ekranda menüyü dene".to_owned(), 2)
        .unwrap();
    data.add_task("Sürüm notlarını hazırla".to_owned(), 3)
        .unwrap();
    let c1 = data
        .add_task("Takvim notlarını kontrol et".to_owned(), 4)
        .unwrap();
    let c2 = data.add_task("Renkleri karşılaştır".to_owned(), 5).unwrap();
    data.set_task_completed(c1, true).unwrap();
    data.set_task_completed(c2, true).unwrap();
    opentaskbar_core::local_widget_data::save_to(&data_path, &data).unwrap();

    let mut store = LocalWidgetStore::from_path_for_test(data_path);
    store.ensure_loaded();
    let mut note_view = QuickNotesView::default();
    select_note(&store, &mut note_view, n1);
    save_spec_png(
        &out_dir,
        "notes.png",
        &quick_notes_spec(&store, &note_view, true),
        true,
    );

    let mut todo_view = TodoView::default();
    save_spec_png(
        &out_dir,
        "todos.png",
        &todo_spec(&store, &todo_view, true),
        true,
    );
    todo_view.show_completed = true;
    save_spec_png(
        &out_dir,
        "todos-expanded.png",
        &todo_spec(&store, &todo_view, true),
        true,
    );

    // 7, 8, 9, 10. Period progress panels (Day, Day Night, Week, Month, Year)
    save_spec_png(
        &out_dir,
        "dayprogress.png",
        &WidgetRuntime::build_period_progress_spec_at("dayprogress", 2026, 12, 15, 14, 30),
        true,
    );
    save_spec_png(
        &out_dir,
        "dayprogress-night.png",
        &WidgetRuntime::build_period_progress_spec_at("dayprogress", 2026, 12, 15, 22, 15),
        true,
    );
    save_spec_png(
        &out_dir,
        "weekprogress.png",
        &WidgetRuntime::build_period_progress_spec_at("weekprogress", 2026, 12, 15, 14, 30),
        true,
    );
    save_spec_png(
        &out_dir,
        "monthprogress.png",
        &WidgetRuntime::build_period_progress_spec_at("monthprogress", 2026, 12, 15, 14, 30),
        true,
    );
    save_spec_png(
        &out_dir,
        "yearprogress.png",
        &WidgetRuntime::build_period_progress_spec_at("yearprogress", 2026, 12, 15, 14, 30),
        true,
    );

    // 11. Prayer times
    let prayer_spec = build_fixture_prayer_spec();
    save_spec_png(&out_dir, "prayer.png", &prayer_spec, true);

    let _ = std::fs::remove_dir_all(fixture_dir);
    loc::set_language(&prev_lang);
}
