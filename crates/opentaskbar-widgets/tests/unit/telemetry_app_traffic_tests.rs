use std::time::{Duration, Instant};

use super::*;

fn named(pid: u32) -> AppIdentity {
    let name = match pid {
        1 | 2 => "Browser",
        3 => "browser",
        4 => "Torrent",
        _ => "Other",
    };
    AppIdentity {
        name: name.to_owned(),
        exe_path: Some(format!(r"C:\Apps\{name}.exe")),
    }
}

fn at(start: Instant, seconds: u64) -> Instant {
    start + Duration::from_secs(seconds)
}

fn row(name: &str, received: f64, sent: f64) -> AppTrafficRow {
    AppTrafficRow {
        name: name.to_owned(),
        exe_path: Some(format!(r"C:\Apps\{name}.exe")),
        received,
        sent,
    }
}

#[test]
fn the_first_sample_is_only_a_baseline() {
    let start = Instant::now();
    let mut tracker = AppTrafficTracker::default();
    tracker.update(start, &[(4, 1_000_000, 5_000)], named);
    assert_eq!(tracker.rows(TrafficWindow::Now, 5), []);
    assert_eq!(tracker.rows(TrafficWindow::LastHour, 5), []);
    assert_eq!(tracker.active_count(), 0);
}

#[test]
fn rates_are_the_counter_growth_per_second() {
    let start = Instant::now();
    let mut tracker = AppTrafficTracker::default();
    tracker.update(start, &[(4, 1_000, 100)], named);
    tracker.update(at(start, 2), &[(4, 5_000, 300)], named);
    assert_eq!(
        tracker.rows(TrafficWindow::Now, 5),
        [row("Torrent", 2_000.0, 100.0)]
    );
    assert_eq!(
        tracker.rows(TrafficWindow::LastHour, 5),
        [row("Torrent", 4_000.0, 200.0)]
    );
    assert_eq!(tracker.active_count(), 1);
}

#[test]
fn processes_of_one_executable_count_as_one_application() {
    let start = Instant::now();
    let mut tracker = AppTrafficTracker::default();
    tracker.update(start, &[(1, 0, 0), (2, 0, 0)], named);
    // Pid 3 starts after the baseline: all of its traffic is new.
    tracker.update(at(start, 1), &[(1, 100, 0), (2, 50, 10), (3, 25, 0)], named);
    assert_eq!(
        tracker.rows(TrafficWindow::Now, 5),
        [row("Browser", 175.0, 10.0)]
    );
}

#[test]
fn a_counter_that_went_down_counts_in_full() {
    let start = Instant::now();
    let mut tracker = AppTrafficTracker::default();
    tracker.update(start, &[(4, 10_000, 0)], named);
    tracker.update(at(start, 1), &[(4, 300, 0)], named);
    assert_eq!(
        tracker.rows(TrafficWindow::Now, 5),
        [row("Torrent", 300.0, 0.0)]
    );
}

#[test]
fn an_idle_application_drops_out_of_now_but_stays_in_the_hour() {
    let start = Instant::now();
    let mut tracker = AppTrafficTracker::default();
    tracker.update(start, &[(4, 0, 0)], named);
    tracker.update(at(start, 1), &[(4, 600, 0)], named);
    tracker.update(at(start, 2), &[(4, 600, 0)], named);
    assert_eq!(tracker.rows(TrafficWindow::Now, 5), []);
    assert_eq!(
        tracker.rows(TrafficWindow::LastHour, 5),
        [row("Torrent", 600.0, 0.0)]
    );
    // After the process exits its traffic stays until it leaves the hour.
    tracker.update(at(start, 30 * 60), &[], named);
    assert_eq!(
        tracker.rows(TrafficWindow::LastHour, 5),
        [row("Torrent", 600.0, 0.0)]
    );
    tracker.update(at(start, 61 * 60), &[], named);
    assert_eq!(tracker.rows(TrafficWindow::LastHour, 5), []);
}

#[test]
fn the_hour_keeps_only_the_latest_sixty_minutes() {
    let start = Instant::now();
    let mut tracker = AppTrafficTracker::default();
    tracker.update(start, &[(4, 0, 0)], named);
    tracker.update(at(start, 10), &[(4, 100, 0)], named);
    tracker.update(at(start, 59 * 60), &[(4, 300, 0)], named);
    assert_eq!(
        tracker.rows(TrafficWindow::LastHour, 5),
        [row("Torrent", 300.0, 0.0)]
    );
    tracker.update(at(start, 60 * 60), &[(4, 300, 0)], named);
    assert_eq!(
        tracker.rows(TrafficWindow::LastHour, 5),
        [row("Torrent", 200.0, 0.0)]
    );
}

#[test]
fn rows_are_busiest_first_and_limited() {
    let start = Instant::now();
    let mut tracker = AppTrafficTracker::default();
    tracker.update(start, &[(1, 0, 0), (4, 0, 0), (9, 0, 0)], named);
    tracker.update(at(start, 1), &[(1, 10, 0), (4, 500, 0), (9, 10, 0)], named);
    let rows = tracker.rows(TrafficWindow::Now, 2);
    assert_eq!(
        rows,
        [row("Torrent", 500.0, 0.0), row("Browser", 10.0, 0.0)]
    );
}

#[test]
fn pre_resolved_identities_drive_the_same_accounting() {
    let start = Instant::now();
    let mut tracker = AppTrafficTracker::default();
    tracker.update_with_identities(start, &[(4, 1_000, 100)], &[named(4)]);
    tracker.update_with_identities(at(start, 2), &[(4, 5_000, 300)], &[named(4)]);
    assert_eq!(
        tracker.rows(TrafficWindow::Now, 5),
        [row("Torrent", 2_000.0, 100.0)]
    );
}

#[test]
fn a_reused_pid_with_another_executable_starts_a_fresh_application() {
    let start = Instant::now();
    let mut tracker = AppTrafficTracker::default();
    tracker.update_with_identities(start, &[(4, 100, 0)], &[named(4)]);
    tracker.update_with_identities(at(start, 1), &[(4, 200, 0)], &[named(3)]);
    assert_eq!(
        tracker.rows(TrafficWindow::Now, 5),
        [row("browser", 100.0, 0.0)]
    );
    assert_eq!(
        tracker.rows(TrafficWindow::LastHour, 5),
        [row("browser", 100.0, 0.0)]
    );
}

#[test]
fn process_names_drop_folders_and_the_exe_extension() {
    assert_eq!(
        process_name_from_path(r"C:\Program Files\App\Brave.exe"),
        "Brave"
    );
    assert_eq!(process_name_from_path("C:/tools/CURL.EXE"), "CURL");
    assert_eq!(process_name_from_path("svchost"), "svchost");
}

fn process(name: &str, cpu_time: u64) -> TopProcess {
    TopProcess {
        name: name.to_owned(),
        exe_path: None,
        bytes: 0,
        cpu_time,
        gpu_percent: None,
    }
}

#[test]
fn cpu_ranking_breaks_ties_by_name_before_truncation() {
    let previous = HashMap::from([("B".to_owned(), 0), ("A".to_owned(), 0)]);
    let current = [process("B", 10), process("A", 10)];
    assert_eq!(
        rank_processes_by_cpu(&previous, &current, 100, 1, 1),
        [(1, 10.0)]
    );
}

#[test]
fn cpu_ranking_uses_deltas_and_skips_new_or_shrunk_processes() {
    let previous: HashMap<String, u64> = [("Chrome", 1_000), ("Code", 500), ("Exited", 900)]
        .into_iter()
        .map(|(name, time)| (name.to_owned(), time))
        .collect();
    let current = [
        process("Chrome", 1_000 + 400),
        process("Code", 500 + 100),
        process("Exited", 100),
        process("New", 5_000),
        process("Idle", 0),
    ];
    // 1 000 units of wall time on 2 logical CPUs = 2 000 units of capacity.
    let ranked = rank_processes_by_cpu(&previous, &current, 1_000, 2, 5);
    assert_eq!(ranked.len(), 2);
    assert_eq!(ranked[0].0, 0);
    assert!((ranked[0].1 - 20.0).abs() < 0.01);
    assert_eq!(ranked[1].0, 1);
    assert!((ranked[1].1 - 5.0).abs() < 0.01);
    assert_eq!(
        rank_processes_by_cpu(&previous, &current, 1_000, 2, 1).len(),
        1
    );
    assert_eq!(
        rank_processes_by_cpu(&previous, &current, 0, 2, 5),
        Vec::new()
    );
}
