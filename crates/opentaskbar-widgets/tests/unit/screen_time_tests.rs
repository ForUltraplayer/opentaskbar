use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::*;

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempStore {
    directory: PathBuf,
}

impl TempStore {
    fn new(tag: &str) -> Self {
        for _ in 0..1000 {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let directory = std::env::temp_dir().join(format!(
                "otb-screen-time-test-{tag}-{}-{n}",
                std::process::id()
            ));
            match fs::create_dir(&directory) {
                Ok(()) => return Self { directory },
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot create isolated screen time test directory: {error}"),
            }
        }
        panic!("cannot allocate an isolated screen time test directory");
    }

    fn path(&self) -> PathBuf {
        self.directory.join("store.json")
    }
}

impl Drop for TempStore {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn app(key: &str, name: &str) -> ForegroundApp {
    ForegroundApp {
        exe_key: key.to_ascii_lowercase(),
        exe_path: key.to_owned(),
        display_name: name.to_owned(),
        icon_spec: None,
    }
}

#[test]
fn civil_date_roundtrips_leap_years_and_weekdays() {
    let leap = CivilDate::new(2024, 2, 29);
    assert_eq!(CivilDate::from_days(leap.to_days()), leap);
    assert_eq!(leap.next_day(), CivilDate::new(2024, 3, 1));
    assert_eq!(leap.prev_day(), CivilDate::new(2024, 2, 28));
    assert_eq!(CivilDate::parse_iso("2024-02-29"), Some(leap));
    assert_eq!(CivilDate::parse_iso("2026-02-29"), None);
    // 2026-11-26 is Thursday (4 in 0=Sun..6=Sat).
    assert_eq!(CivilDate::new(2026, 11, 26).weekday_sun0(), 4);
    assert_eq!(CivilDate::new(2026, 12, 19).weekday_sun0(), 6);
}

#[test]
fn foreground_switches_accumulate_and_group_by_executable() {
    let fixture = TempStore::new("group");
    let path = fixture.path();
    let day = CivilDate::new(2026, 11, 26);
    let t0 = Instant::now();
    let mut tracker = ScreenTimeTracker::open_at(path.clone(), day);

    tracker.on_foreground_change(
        Some(app(r"C:\Apps\Editor.exe", "Editor")),
        t0,
        day,
        36_000,
        0,
    );
    tracker.on_foreground_change(
        Some(app(r"C:\Apps\Browser.exe", "Browser")),
        t0 + Duration::from_secs(90),
        day,
        36_090,
        200,
    );
    tracker.on_foreground_change(
        Some(app(r"c:\apps\editor.exe", "Editor")),
        t0 + Duration::from_secs(150),
        day,
        36_150,
        100,
    );
    tracker.observe_activity(t0 + Duration::from_secs(210), day, 36_210, 50);

    assert_eq!(tracker.store().day_total_secs(day), 210);
    let top = tracker.store().top_apps_for_day(day, 5);
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].display_name, "Editor");
    assert_eq!(top[0].seconds, 150);
    assert_eq!(top[1].display_name, "Browser");
    assert_eq!(top[1].seconds, 60);
}

#[test]
fn idle_time_is_not_counted_and_tail_rolls_back() {
    let fixture = TempStore::new("idle");
    let path = fixture.path();
    let day = CivilDate::new(2026, 11, 26);
    let t0 = Instant::now();
    let mut tracker = ScreenTimeTracker::open_at(path.clone(), day);

    // 60 seconds of genuine active use.
    tracker.on_foreground_change(
        Some(app(r"C:\Apps\Editor.exe", "Editor")),
        t0,
        day,
        36_000,
        0,
    );
    tracker.observe_activity(t0 + Duration::from_secs(60), day, 36_060, 100);
    assert_eq!(tracker.store().day_total_secs(day), 60);

    // User stops touching mouse/keyboard at t0+60s; ticks observe growing idle age.
    tracker.observe_activity(t0 + Duration::from_secs(180), day, 36_180, 120_000);
    tracker.observe_activity(t0 + Duration::from_secs(300), day, 36_300, 240_000);
    // Crossing the 5-minute idle threshold rolls back the unconfirmed idle tail.
    tracker.observe_activity(t0 + Duration::from_secs(365), day, 36_365, 305_000);
    assert!(tracker.is_paused());
    assert_eq!(tracker.store().day_total_secs(day), 60);

    // Additional 10 minutes while still idle count 0 seconds.
    tracker.observe_activity(t0 + Duration::from_secs(965), day, 36_965, 905_000);
    assert_eq!(tracker.store().day_total_secs(day), 60);

    // User returns with fresh input; counting resumes from the return instant.
    tracker.observe_activity(t0 + Duration::from_secs(1_000), day, 37_000, 50);
    assert!(!tracker.is_paused());
    tracker.observe_activity(t0 + Duration::from_secs(1_030), day, 37_030, 50);
    assert_eq!(tracker.store().day_total_secs(day), 90);
}

#[test]
fn lock_display_off_and_suspend_pause_and_flush() {
    let fixture = TempStore::new("pause");
    let path = fixture.path();
    let day = CivilDate::new(2026, 11, 26);
    let t0 = Instant::now();
    let mut tracker = ScreenTimeTracker::open_at(path.clone(), day);

    tracker.on_foreground_change(
        Some(app(r"C:\Apps\Editor.exe", "Editor")),
        t0,
        day,
        40_000,
        0,
    );
    // Lock after 45s -> commits 45s and flushes immediately despite < FLUSH_INTERVAL.
    tracker.set_locked(true, t0 + Duration::from_secs(45), day, 40_045, 0);
    assert!(tracker.is_paused());
    assert!(!tracker.is_dirty());
    assert!(path.is_file());
    assert_eq!(load_from(&path).unwrap().day_total_secs(day), 45);

    // 5 minutes locked -> 0s added.
    tracker.observe_activity(t0 + Duration::from_secs(345), day, 40_345, 0);
    assert_eq!(tracker.store().day_total_secs(day), 45);

    // Unlock and use for 30s, then display off.
    tracker.set_locked(false, t0 + Duration::from_secs(345), day, 40_345, 0);
    tracker.set_display_off(true, t0 + Duration::from_secs(375), day, 40_375, 0);
    assert_eq!(tracker.store().day_total_secs(day), 75);
    assert!(!tracker.is_dirty());

    // 2 minutes display off -> 0s added.
    tracker.observe_activity(t0 + Duration::from_secs(495), day, 40_495, 0);
    assert_eq!(tracker.store().day_total_secs(day), 75);

    // Display back on, 20s active, then system suspend flushes immediately.
    tracker.set_display_off(false, t0 + Duration::from_secs(495), day, 40_495, 0);
    tracker.on_suspend(t0 + Duration::from_secs(515), day, 40_515, 0);
    assert_eq!(load_from(&path).unwrap().day_total_secs(day), 95);
    tracker.on_resume(t0 + Duration::from_secs(4_000), day);
    assert_eq!(tracker.store().day_total_secs(day), 95);
}

#[test]
fn midnight_rollover_splits_span_and_prunes_older_than_seven_days() {
    let fixture = TempStore::new("midnight");
    let path = fixture.path();
    let day1 = CivilDate::new(2026, 11, 20);
    let day7 = CivilDate::new(2026, 11, 26);
    let day8 = CivilDate::new(2026, 11, 27);
    let t0 = Instant::now();

    let mut tracker = ScreenTimeTracker::open_at(path.clone(), day7);
    // Seed an entry 6 days earlier (still in 7-day window for day7, pruned on day8).
    tracker.store.apps.insert(
        r"c:\apps\old.exe".to_owned(),
        StoredAppMeta {
            p: r"C:\Apps\Old.exe".to_owned(),
            n: "Old".to_owned(),
            i: None,
        },
    );
    tracker.store.add_seconds(day1, r"c:\apps\old.exe", 600);

    // Active 20 seconds before midnight (23:59:40), observed 35 seconds after midnight (00:00:35).
    tracker.on_foreground_change(
        Some(app(r"C:\Apps\Editor.exe", "Editor")),
        t0,
        day7,
        86_380,
        0,
    );
    tracker.observe_activity(t0 + Duration::from_secs(55), day8, 35, 0);

    assert_eq!(tracker.store().day_total_secs(day7), 20);
    assert_eq!(tracker.store().day_total_secs(day8), 35);
    // Day 1 (Nov 20) is outside [Nov 21..=Nov 27] and must be pruned along with its app meta.
    assert_eq!(tracker.store().day_total_secs(day1), 0);
    assert!(!tracker.store().apps.contains_key(r"c:\apps\old.exe"));
}

#[test]
fn clock_change_uses_monotonic_duration_never_inflated_or_negative() {
    let fixture = TempStore::new("clock");
    let path = fixture.path();
    let day = CivilDate::new(2026, 11, 26);
    let t0 = Instant::now();
    let mut tracker = ScreenTimeTracker::open_at(path.clone(), day);

    tracker.on_foreground_change(
        Some(app(r"C:\Apps\Editor.exe", "Editor")),
        t0,
        day,
        36_000,
        0,
    );
    // Wall clock jumps +3 hours (DST / manual change), while only 15 monotonic seconds passed.
    tracker.on_clock_change(t0 + Duration::from_secs(15), day, 46_815, 0);
    assert_eq!(tracker.store().day_total_secs(day), 15);

    // Wall clock jumps backward by 3 days; monotonic duration stays 10s, no panic/negative.
    let earlier = CivilDate::new(2026, 11, 23);
    tracker.on_clock_change(t0 + Duration::from_secs(25), earlier, 1_000, 0);
    assert_eq!(tracker.store().day_total_secs(earlier), 10);
}

#[test]
fn writes_are_batched_until_flush_interval_and_external_clear_syncs() {
    let fixture = TempStore::new("batch");
    let path = fixture.path();
    let day = CivilDate::new(2026, 11, 26);
    let t0 = Instant::now();
    let mut tracker = ScreenTimeTracker::open_at(path.clone(), day);

    tracker.on_foreground_change(
        Some(app(r"C:\Apps\Editor.exe", "Editor")),
        t0,
        day,
        36_000,
        0,
    );
    // 10s and 40s later: dirty in memory, NOT yet written to disk (writes are batched).
    tracker.observe_activity(t0 + Duration::from_secs(10), day, 36_010, 0);
    assert!(tracker.is_dirty());
    assert!(!path.is_file());

    tracker.observe_activity(t0 + Duration::from_secs(40), day, 36_040, 0);
    assert!(tracker.is_dirty());
    assert!(!path.is_file());

    // Past FLUSH_INTERVAL from dirty_since (t0 + 10s): batched write commits to disk.
    tracker.observe_activity(
        t0 + Duration::from_secs(10) + FLUSH_INTERVAL,
        day,
        36_130,
        0,
    );
    assert!(!tracker.is_dirty());
    assert_eq!(load_from(&path).unwrap().day_total_secs(day), 130);

    // Simulate Settings process clearing history on disk.
    let seq = clear_at(&path).unwrap();
    assert_eq!(seq, 1);
    assert!(tracker.sync_external_clear(t0 + Duration::from_secs(200), day));
    assert_eq!(tracker.store().day_total_secs(day), 0);
    assert_eq!(tracker.store().top_apps_for_day(day, 5).len(), 0);
}

#[test]
fn seven_day_average_and_pill_revision_only_bump_on_visible_minute() {
    let fixture = TempStore::new("avg");
    let path = fixture.path();
    let today = CivilDate::new(2026, 11, 26);
    let t0 = Instant::now();
    let mut tracker = ScreenTimeTracker::open_at(path.clone(), today);

    // Populate 7 days with known totals (average = 3600s).
    for offset in 0..7i64 {
        let d = today.add_days(-offset);
        tracker.store.add_seconds(d, r"c:\apps\editor.exe", 3_600);
    }
    assert_eq!(tracker.store().seven_day_average_secs(today), 3_600);

    // Adding 10 seconds inside the same minute must NOT bump pill_revision.
    tracker.on_foreground_change(
        Some(app(r"C:\Apps\Editor.exe", "Editor")),
        t0,
        today,
        50_000,
        0,
    );
    let rev_before = tracker.pill_revision();
    let pill_changed = tracker.observe_activity(t0 + Duration::from_secs(10), today, 50_010, 0);
    assert!(!pill_changed);
    assert_eq!(tracker.pill_revision(), rev_before);

    // Crossing the next minute boundary bumps pill_revision once.
    let pill_changed = tracker.observe_activity(t0 + Duration::from_secs(65), today, 50_065, 0);
    assert!(pill_changed);
    assert_ne!(tracker.pill_revision(), rev_before);
}

#[test]
fn inactive_tail_follows_the_original_app_across_midnight_and_focus_changes() {
    let fixture = TempStore::new("night");
    let path = fixture.path();
    let date = CivilDate::new(2026, 1, 31);
    let next = date.next_day();
    let start = Instant::now();
    let mut tracker = ScreenTimeTracker::open_at(path.clone(), date);
    tracker.on_foreground_change(Some(app("a.exe", "A")), start, date, 86_380, 0);
    // Last input was 10 s before midnight, before the background focus steal.
    tracker.on_foreground_change(
        Some(app("b.exe", "B")),
        start + Duration::from_secs(30),
        next,
        10,
        20_000,
    );
    tracker.observe_activity(start + Duration::from_secs(60), next, 40, 50_000);
    tracker.observe_activity(start + Duration::from_secs(311), next, 291, 301_000);
    assert_eq!(tracker.store().day_total_secs(date), 10);
    assert_eq!(tracker.store().day_total_secs(next), 0);
    drop(tracker);
}

#[test]
fn clearing_before_a_batched_save_keeps_only_new_usage_with_the_original_name() {
    let fixture = TempStore::new("clear");
    let path = fixture.path();
    let date = CivilDate::new(2026, 12, 1);
    let start = Instant::now();
    let mut tracker = ScreenTimeTracker::open_at(path.clone(), date);
    tracker.on_foreground_change(Some(app("a.exe", "Text Editor")), start, date, 0, 0);
    tracker.observe_activity(start + Duration::from_secs(80), date, 80, 0);
    clear_at(&path).unwrap();
    tracker.flush_now(start + Duration::from_secs(81)).unwrap();
    assert_eq!(load_from(&path).unwrap().day_total_secs(date), 0);
    tracker.observe_activity(start + Duration::from_secs(151), date, 151, 0);
    tracker.flush_now(start + Duration::from_secs(151)).unwrap();
    let saved = load_from(&path).unwrap();
    assert_eq!(saved.day_total_secs(date), 70);
    assert_eq!(saved.seven_day_average_secs(date), 10);
    assert_eq!(
        saved.top_apps_for_day(date, 1)[0].display_name,
        "Text Editor"
    );
}
