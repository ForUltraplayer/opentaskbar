use super::*;

#[test]
fn snapshot_outlives_the_poll_gate() {
    // WIDGET-12: the TTL must be strictly longer than the 1 s poll gate, or it
    // expires exactly when the next poll is accepted and never dedupes.
    assert!(SNAPSHOT_TTL > POLL_TTL);
    let now = Instant::now();
    let snap = WidgetPollSnapshot::with_samples(Vec::new(), "TR".to_owned(), now);
    assert!(snap.is_fresh(now));
    assert!(snap.is_fresh(now + Duration::from_millis(999)));
    // Still fresh at the poll gate: the next accepted poll reuses the sample.
    assert!(snap.is_fresh(now + POLL_TTL));
    assert!(!snap.is_fresh(now + SNAPSHOT_TTL));
}

#[test]
fn empty_snapshot_is_never_fresh() {
    assert!(!WidgetPollSnapshot::default().is_fresh(Instant::now()));
}

#[test]
fn stale_gated_refresh_reuses_a_fresh_sample() {
    let now = Instant::now();
    let mut snap = WidgetPollSnapshot::with_samples(Vec::new(), "EN".to_owned(), now);
    snap.refresh_if_stale(true, false);
    assert_eq!(snap.sampled_at(), Some(now), "fresh sample is reused");

    let expired_at = now.checked_sub(SNAPSHOT_TTL).expect("instant arithmetic");
    let mut expired = WidgetPollSnapshot::with_samples(Vec::new(), "EN".to_owned(), expired_at);
    expired.refresh_if_stale(true, false);
    assert!(
        expired.sampled_at().is_some_and(|at| at > expired_at),
        "an expired sample is renewed"
    );
}

#[test]
fn releasing_readings_invalidates_the_sample() {
    let now = Instant::now();
    let mut snap = WidgetPollSnapshot::with_samples(
        vec![DriveSpace {
            letter: 'C',
            free_gb: 1.0,
            total_gb: 2.0,
        }],
        "EN".to_owned(),
        now,
    );
    snap.release_unused(false, true);
    assert!(
        !snap.is_fresh(now),
        "a cleared reading must not stay cached"
    );
    // Nothing retained means nothing to invalidate.
    let mut snap = WidgetPollSnapshot::with_samples(Vec::new(), "EN".to_owned(), now);
    snap.release_unused(true, true);
    assert!(snap.is_fresh(now));
}

#[test]
fn gated_refresh_skips_unneeded_inputs_and_releases_readings() {
    let now = Instant::now();
    let mut snap = WidgetPollSnapshot::with_samples(Vec::new(), "EN".to_owned(), now);
    snap.refresh_for(false, false);
    assert_eq!(snap.drives.len(), 0);
    assert_eq!(snap.fixed_drives().len(), 0);
    assert_eq!(snap.keyboard_code, "");
    assert!(
        snap.is_fresh(Instant::now()),
        "still stamped so tick stays gated"
    );
}

#[test]
fn refresh_stamps_the_snapshot() {
    let mut snap = WidgetPollSnapshot::default();
    snap.refresh();
    assert!(snap.is_fresh(Instant::now()));
    assert!(snap.sampled_at().is_some());
}

#[test]
fn shared_refresh_reuses_fresh_inputs_and_keeps_unrequested_ones() {
    let now = Instant::now();
    let mut snap = WidgetPollSnapshot::with_samples(
        vec![DriveSpace {
            letter: 'Q',
            free_gb: 3.0,
            total_gb: 9.0,
        }],
        "TR".to_owned(),
        now,
    );
    let letters = |snap: &WidgetPollSnapshot| {
        snap.drives
            .iter()
            .map(|drive| drive.letter)
            .collect::<Vec<_>>()
    };

    // Within the TTL another dock reuses the reading instead of resampling it.
    snap.refresh_shared_for(true, true, now + Duration::from_millis(500));
    assert_eq!(letters(&snap), ['Q']);
    assert_eq!(snap.keyboard_code, "TR");
    assert_eq!(snap.sampled_at(), Some(now));

    // A dock that needs neither input never erases the shared reading, even after the TTL.
    snap.refresh_shared_for(false, false, now + Duration::from_secs(5));
    assert_eq!(letters(&snap), ['Q']);
    assert_eq!(snap.keyboard_code, "TR");
    assert_eq!(snap.sampled_at(), Some(now));
}

#[test]
fn shared_refresh_samples_a_stale_input_once() {
    let now = Instant::now();
    let mut snap = WidgetPollSnapshot::with_samples(Vec::new(), String::new(), now);
    let later = now + POLL_TTL;

    // Keyboard sampling is synchronous: the first caller refreshes, the second
    // one reuses that sample.
    snap.refresh_shared_for(false, true, later);
    assert_eq!(snap.sampled_at(), Some(later));
    snap.refresh_shared_for(false, true, later + Duration::from_millis(200));
    assert_eq!(snap.sampled_at(), Some(later));
}

#[test]
fn shared_refresh_copies_the_published_drive_listing() {
    let now = Instant::now();
    let mut snap = WidgetPollSnapshot::with_samples(Vec::new(), String::new(), now);
    // The shared refresh never scans drives itself: it takes the worker's
    // published generation. Simulate one having been published.
    if let Ok(mut sample) = DRIVE_SAMPLE.lock() {
        sample.generation = sample.generation.wrapping_add(1);
    }

    snap.refresh_shared_for(true, false, now + POLL_TTL);
    assert_eq!(snap.sampled_at(), Some(now + POLL_TTL));
    snap.refresh_shared_for(true, false, now + POLL_TTL + Duration::from_millis(200));
    assert_eq!(snap.sampled_at(), Some(now + POLL_TTL));
}

#[test]
fn request_drive_scan_coalesces_while_a_scan_is_queued_or_running() {
    let in_flight = AtomicBool::new(false);
    let sends = std::cell::Cell::new(0);
    let send = || {
        sends.set(sends.get() + 1);
        true
    };
    assert!(request_drive_scan_with(&in_flight, send));
    assert!(!request_drive_scan_with(&in_flight, send));
    assert_eq!(sends.get(), 1, "one scan serves every request meanwhile");
    in_flight.store(false, Ordering::Release);
    assert!(request_drive_scan_with(&in_flight, send));
    assert_eq!(sends.get(), 2);
}

#[test]
fn failed_drive_scan_spawn_releases_the_slot_for_a_retry() {
    let in_flight = AtomicBool::new(false);
    assert!(request_drive_scan_with(&in_flight, || false));
    assert!(
        !in_flight.load(Ordering::Acquire),
        "a failed send must leave the slot free for the next tick"
    );
    assert!(request_drive_scan_with(&in_flight, || true));
    assert!(in_flight.load(Ordering::Acquire));
}

#[test]
fn published_drive_listing_replaces_the_snapshot_once_per_generation() {
    let now = Instant::now();
    let mut snap = WidgetPollSnapshot::with_samples(Vec::new(), "EN".to_owned(), now);
    let space = |letter: char, total: f64| DriveSpace {
        letter,
        free_gb: total / 2.0,
        total_gb: total,
    };
    let sample = DriveSample {
        drives: vec![space('C', 500.0), space('D', 1000.0)],
        fixed_ready: vec![space('C', 500.0)],
        generation: 7,
    };
    assert!(snap.apply_drive_sample(&sample));
    assert_eq!(snap.drives.len(), 2);
    // The worker's fixed+ready filter is authoritative; it is not recomputed here.
    assert_eq!(snap.fixed_drives().len(), 1);

    // The same generation is not copied again.
    let mut updated = sample.clone();
    updated.drives[0].free_gb = 1.0;
    assert!(!snap.apply_drive_sample(&updated));
    assert_eq!(snap.drives[0].free_gb, 250.0);

    updated.generation = 8;
    assert!(snap.apply_drive_sample(&updated));
    assert_eq!(snap.drives[0].free_gb, 1.0);
}
