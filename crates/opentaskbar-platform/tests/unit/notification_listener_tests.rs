use super::*;

// The queue guard must stay held while the thread panics so the mutex is poisoned.
#[allow(clippy::significant_drop_tightening)]
#[test]
fn pending_queue_recovers_from_poison_and_reports_contention() {
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    let poisoner = Arc::clone(&queue);
    let _ = std::thread::spawn(move || {
        let mut guard = poisoner.lock().unwrap();
        guard.push_back(IslandNotification {
            prayer_reminder: false,
            id: 0,
            app_name: "app".to_owned(),
            title: "t".to_owned(),
            body: String::new(),
            timestamp_unix: 0,
            target_hwnd: 0,
        });
        panic!("poison the queue");
    })
    .join();
    let mut guard = try_lock_pending(&queue).expect("poison is recovered");
    assert_eq!(guard.drain(..).count(), 1);
    assert!(try_lock_pending(&queue).is_none(), "held lock is contended");
    drop(guard);
}
fn enabled_settings() -> DockSettings {
    let mut settings = DockSettings::default();
    settings.set_island_notifications_enabled(true);
    settings
}

fn mirror() -> NotificationMirror {
    NotificationMirror::with_mode(NotificationMirrorMode::ShellAlertFallback)
}

#[test]
fn ring_buffer_never_exceeds_cap() {
    let settings = enabled_settings();
    let mut mirror = mirror();
    let now = Instant::now();
    for i in 0..40 {
        let pushed = mirror.push_shell_alert_at(
            "Chat".to_owned(),
            format!("Message {i}"),
            0x100,
            &settings,
            false,
            now,
        );
        assert!(pushed.is_some());
        assert!(mirror.recent().len() <= MAX_NOTIFICATIONS);
    }
    assert_eq!(mirror.recent().len(), MAX_NOTIFICATIONS);
    assert_eq!(mirror.recent().back().unwrap().title, "Message 39");
    assert!(mirror.cooldowns.len() <= MAX_COOLDOWN_ENTRIES);
    mirror.clear();
    assert_eq!(mirror.recent().len(), 0);
}

#[test]
fn body_is_truncated_to_cap() {
    let settings = enabled_settings();
    let mut mirror = mirror();
    let accepted = mirror
        .accept(
            Candidate {
                app_name: "Mail".to_owned(),
                title: "Report".to_owned(),
                body: "ğ".repeat(1000),
                timestamp_unix: 1,
                target_hwnd: 0,
            },
            &settings,
            Instant::now(),
        )
        .expect("accepted");
    assert!(accepted.body.chars().count() <= MAX_BODY_CHARS);
    assert!(accepted.body.ends_with('\u{2026}'));
    assert!(accepted.title.chars().count() <= MAX_TITLE_CHARS);
}

#[test]
fn focus_mode_suppresses_when_respected() {
    let mut settings = enabled_settings();
    let mut mirror = mirror();
    assert_eq!(
        mirror.push_shell_alert("App".to_owned(), "Hi".to_owned(), 1, &settings, true),
        None
    );
    assert_eq!(mirror.poll_msix(&settings, true), None);
    // An MSIX notification collected while Focus Mode is active must be
    // discarded rather than replayed in a burst once Focus Mode ends.
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let shared = Arc::new(MsixWorkerShared {
        in_flight: AtomicBool::new(false),
        fallback_to_shell: AtomicBool::new(false),
        event_driven: AtomicBool::new(true),
        pending: Mutex::new(VecDeque::new()),
    });
    shared
        .pending
        .lock()
        .unwrap()
        .push_back(IslandNotification {
            prayer_reminder: false,
            id: 0,
            app_name: "Mail".to_owned(),
            title: "During Focus".to_owned(),
            body: "Should be discarded".to_owned(),
            timestamp_unix: now_unix + 1,
            target_hwnd: 0,
        });
    mirror.mode = NotificationMirrorMode::MsixNative;
    mirror.worker = Some(MsixWorker {
        tx: None,
        shared: Arc::clone(&shared),
        join: None,
    });
    assert_eq!(mirror.poll_msix(&settings, true), None);
    assert!(shared.pending.lock().unwrap().is_empty());
    assert_eq!(mirror.drain_worker_pending(&settings, Instant::now()), None);
    mirror.worker = None;
    mirror.mode = NotificationMirrorMode::ShellAlertFallback;
    settings.set_island_notifications_respect_focus(false);
    assert!(
        mirror
            .push_shell_alert("App".to_owned(), "Hi".to_owned(), 1, &settings, true)
            .is_some()
    );
}

#[test]
fn disabled_feature_returns_none() {
    let mut settings = DockSettings::default();
    settings.set_island_notifications_enabled(false);
    let mut mirror = mirror();
    assert_eq!(
        mirror.push_shell_alert("App".to_owned(), "Hi".to_owned(), 1, &settings, false),
        None
    );
    assert_eq!(mirror.poll_msix(&settings, false), None);
    assert_eq!(mirror.recent().len(), 0);
}

#[test]
fn unpackaged_poll_never_uses_winrt() {
    let settings = enabled_settings();
    let mut mirror = mirror();
    assert_eq!(mirror.poll_msix(&settings, false), None);
    assert!(mirror.worker.is_none());
    assert_eq!(mirror.mode(), NotificationMirrorMode::ShellAlertFallback);
}

#[test]
fn msix_worker_is_never_spawned_when_unpackaged_or_disabled() {
    let mut disabled = DockSettings::default();
    disabled.set_island_notifications_enabled(false);
    let mut native = NotificationMirror::with_mode(NotificationMirrorMode::MsixNative);
    assert_eq!(native.poll_msix(&disabled, false), None);
    assert!(native.worker.is_none());

    // Even with notifications enabled, unpackaged test processes must not spawn a worker.
    let enabled = enabled_settings();
    assert!(!NotificationMirror::is_msix_packaged());
    assert_eq!(native.poll_msix(&enabled, false), None);
    assert!(native.worker.is_none());
}

#[test]
fn drain_worker_pending_is_non_blocking_and_respects_filters() {
    let mut settings = enabled_settings();
    settings.set_island_notifications_muted_apps(vec!["MutedApp".to_owned()]);
    let (tx, _rx) = sync_channel::<()>(1);
    let shared = Arc::new(MsixWorkerShared {
        in_flight: AtomicBool::new(false),
        fallback_to_shell: AtomicBool::new(false),
        event_driven: AtomicBool::new(false),
        pending: Mutex::new(VecDeque::from([
            IslandNotification {
                prayer_reminder: false,
                id: 0,
                app_name: "MutedApp".to_owned(),
                title: "Ignored".to_owned(),
                body: String::new(),
                timestamp_unix: 10,
                target_hwnd: 0,
            },
            IslandNotification {
                prayer_reminder: false,
                id: 0,
                app_name: "Mail".to_owned(),
                title: "Invoice".to_owned(),
                body: "Ready".to_owned(),
                timestamp_unix: 11,
                target_hwnd: 0,
            },
        ])),
    });
    let mut mirror = NotificationMirror::with_mode(NotificationMirrorMode::MsixNative);
    mirror.worker = Some(MsixWorker {
        tx: Some(Arc::new(tx)),
        shared,
        join: None,
    });

    let drained = mirror
        .drain_worker_pending(&settings, Instant::now())
        .expect("unmuted item");
    assert_eq!(drained.app_name, "Mail");
    assert_eq!(drained.title, "Invoice");
    assert_eq!(drained.id, 1);
    assert_eq!(mirror.recent().len(), 1);
}

#[test]
fn muted_apps_are_filtered() {
    let mut settings = enabled_settings();
    settings.set_island_notifications_muted_apps(vec!["Slack".to_owned()]);
    let mut mirror = mirror();
    assert_eq!(
        mirror.push_shell_alert("slack".to_owned(), "Ping".to_owned(), 1, &settings, false),
        None
    );
    assert!(
        mirror
            .push_shell_alert("Teams".to_owned(), "Ping".to_owned(), 1, &settings, false)
            .is_some()
    );

    settings.set_island_notifications_muted_apps(vec!["Teams".to_owned(), "Discord".to_owned()]);
    assert_eq!(
        mirror.push_shell_alert("discord".to_owned(), "Ping".to_owned(), 1, &settings, false),
        None
    );
}

#[test]
fn duplicate_alerts_respect_cooldown() {
    let settings = enabled_settings();
    let mut mirror = mirror();
    let start = Instant::now();
    let push = |mirror: &mut NotificationMirror, title: &str, at: Instant| {
        mirror.push_shell_alert_at("App".to_owned(), title.to_owned(), 7, &settings, false, at)
    };
    assert!(push(&mut mirror, "Download done", start).is_some());
    assert_eq!(
        push(&mut mirror, "Download done", start + Duration::from_secs(3)),
        None
    );
    assert!(push(&mut mirror, "Other", start + Duration::from_secs(3)).is_some());
    assert!(
        push(
            &mut mirror,
            "Download done",
            start + Duration::from_secs(11)
        )
        .is_some()
    );
    assert_eq!(mirror.recent().len(), 3);
}

#[test]
fn poll_interval_backs_off_when_idle() {
    assert_eq!(
        NotificationMirror::msix_poll_interval(true, false),
        MSIX_POLL_INTERVAL
    );
    assert_eq!(
        NotificationMirror::msix_poll_interval(false, false),
        MSIX_POLL_IDLE_INTERVAL
    );
    // Event-driven detection only needs the slower safety net while idle.
    assert_eq!(
        NotificationMirror::msix_poll_interval(false, true),
        MSIX_POLL_EVENT_FALLBACK
    );
    assert_eq!(
        NotificationMirror::msix_poll_interval(true, true),
        MSIX_POLL_INTERVAL
    );
    // While a toast is inside the island's display window the fast cadence holds.
    let settings = enabled_settings();
    let mut mirror = mirror();
    assert!(!mirror.is_presenting(&settings, Instant::now()));
    let now = Instant::now();
    assert!(
        mirror
            .accept(
                Candidate {
                    app_name: "Mail".to_owned(),
                    title: "Report".to_owned(),
                    body: String::new(),
                    timestamp_unix: 1,
                    target_hwnd: 0,
                },
                &settings,
                now,
            )
            .is_some()
    );
    assert!(mirror.is_presenting(&settings, now));
    let past_display =
        now + NotificationMirror::display_duration(&settings) + Duration::from_secs(1);
    assert!(!mirror.is_presenting(&settings, past_display));
}

#[test]
fn helpers_are_bounded() {
    assert_eq!(truncate_chars("  abc  ", 10), "abc");
    assert_eq!(truncate_chars("abcdef", 4).chars().count(), 4);
    assert_eq!(filetime_ticks_to_unix(0), 0);
    assert_eq!(
        filetime_ticks_to_unix((FILETIME_UNIX_OFFSET_SECS + 42) * 10_000_000),
        42
    );
    let mut seen_ids: VecDeque<u32> = VecDeque::new();
    for id in 0..500 {
        remember_seen_id(&mut seen_ids, id);
    }
    assert!(seen_ids.len() <= SEEN_ID_CAP);
    // FIFO eviction: the newest ids survive, the oldest are dropped first
    // (a wholesale clear would resurrect every still-visible toast).
    assert!(seen_ids.contains(&499));
    assert!(!seen_ids.contains(&0));
}

#[test]
fn suspend_keeps_the_worker_and_its_baseline() {
    let (tx, _rx) = sync_channel::<()>(1);
    let shared = Arc::new(MsixWorkerShared {
        in_flight: AtomicBool::new(false),
        fallback_to_shell: AtomicBool::new(false),
        event_driven: AtomicBool::new(false),
        pending: Mutex::new(VecDeque::new()),
    });
    let mut mirror = NotificationMirror::with_mode(NotificationMirrorMode::MsixNative);
    mirror.worker = Some(MsixWorker {
        tx: Some(Arc::new(tx)),
        shared: Arc::clone(&shared),
        join: None,
    });
    mirror.last_msix_poll = Some(Instant::now());
    mirror.recent.push_back(IslandNotification {
        prayer_reminder: false,
        id: 7,
        app_name: "App".to_owned(),
        title: "Old".to_owned(),
        body: String::new(),
        timestamp_unix: 0,
        target_hwnd: 0,
    });

    mirror.suspend();

    // The seen IDs live in the worker thread: the same worker must survive, or the first poll
    // after resuming would seed itself with the toasts that arrived meanwhile.
    let worker = mirror.worker.as_ref().expect("worker survives a suspend");
    assert!(Arc::ptr_eq(&worker.shared, &shared));
    assert!(mirror.recent().is_empty());
    assert!(mirror.last_msix_poll.is_none(), "resume polls at once");
}

#[test]
fn after_resume_only_recent_toasts_get_a_pill() {
    let settings = enabled_settings();
    let (tx, _rx) = sync_channel::<()>(1);
    let shared = Arc::new(MsixWorkerShared {
        in_flight: AtomicBool::new(false),
        fallback_to_shell: AtomicBool::new(false),
        event_driven: AtomicBool::new(false),
        pending: Mutex::new(VecDeque::new()),
    });
    let mut mirror = NotificationMirror::with_mode(NotificationMirrorMode::MsixNative);
    mirror.worker = Some(MsixWorker {
        tx: Some(Arc::new(tx)),
        shared: Arc::clone(&shared),
        join: None,
    });
    let queue = |title: &str, timestamp_unix: u64| {
        shared
            .pending
            .lock()
            .unwrap()
            .push_back(IslandNotification {
                prayer_reminder: false,
                id: 0,
                app_name: "App".to_owned(),
                title: title.to_owned(),
                body: String::new(),
                timestamp_unix,
                target_hwnd: 0,
            });
    };
    let titles = |mirror: &NotificationMirror| {
        let titles: Vec<String> = mirror.recent().iter().map(|n| n.title.clone()).collect();
        titles
    };

    mirror.suspend();
    mirror.resume_at(10_000);

    queue("an hour ago", 6_400);
    queue("just too old", 9_994);
    assert!(
        mirror
            .drain_worker_pending(&settings, Instant::now())
            .is_none()
    );
    assert_eq!(titles(&mirror), ["an hour ago", "just too old"]);
    assert!(
        mirror.last_accept.is_none(),
        "history does not start the fast cadence"
    );

    queue("during unlock", 9_995);
    queue("still older", 9_000);
    let pill = mirror.drain_worker_pending(&settings, Instant::now());
    assert_eq!(pill.map(|n| n.title).as_deref(), Some("during unlock"));
    assert_eq!(mirror.recent().len(), 4);
    assert!(mirror.last_accept.is_some());
}
