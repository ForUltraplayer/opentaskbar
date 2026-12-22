use super::*;
use std::sync::atomic::AtomicUsize;
use std::time::Instant;

static TEST_ID: AtomicUsize = AtomicUsize::new(0);
static GATE_SERIAL: Mutex<()> = Mutex::new(());

#[test]
fn watchdog_copy_uses_the_shared_appdata_folder() {
    let path = opentaskbar_core::paths::watchdog_path();
    assert_eq!(path.file_name().unwrap(), "OpenTaskbarWatchdog.exe");
    assert_eq!(
        path.parent(),
        Some(opentaskbar_core::paths::shared_app_data_dir().as_path())
    );
}

fn test_event(tag: &str, manual_reset: bool) -> EventHandle {
    let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
    let name = format!(
        r"Local\OpenTaskbar.WatchdogTest.{tag}.{}.{id}",
        std::process::id()
    );
    create_event(&name, manual_reset).expect("named test event must be created")
}

fn is_signalled(event: &EventHandle) -> bool {
    // SAFETY: owned event handle; zero timeout never blocks.
    unsafe { WaitForSingleObject(event.raw, 0) == WAIT_OBJECT_0 }
}

fn wait_signalled(event: &EventHandle, timeout: Duration) -> bool {
    // SAFETY: owned event handle; bounded wait.
    unsafe {
        WaitForSingleObject(
            event.raw,
            timeout.as_millis().min(u128::from(u32::MAX)) as u32,
        ) == WAIT_OBJECT_0
    }
}

fn reset_event(event: &EventHandle) -> bool {
    // SAFETY: manual-reset event owned for the lifetime of this value.
    unsafe { ResetEvent(event.raw) != 0 }
}

#[test]
fn parses_only_well_formed_watchdog_arguments() {
    let arg = watchdog_arg(4242, "0f3a9c1122334455");
    assert_eq!(arg, "--watchdog=4242:0f3a9c1122334455");
    assert_eq!(
        parse_watchdog_arg(&arg),
        Some((4242, "0f3a9c1122334455".to_owned()))
    );
    // reference Guid.NewGuid().ToString("N") must be accepted too.
    let guid = "0f3a9c1122334455aabbccddeeff0011";
    assert!(is_reference_guid_token(guid));
    assert_eq!(
        parse_watchdog_arg(&watchdog_arg(99, guid)),
        Some((99, guid.to_owned()))
    );
    assert!(!is_reference_guid_token(&guid[..31]));
    assert!(!is_reference_guid_token(&format!("{guid}0")));
    // Accepts upper/lower-case hex, but nothing else.
    assert!(parse_watchdog_arg("--watchdog=1:ABCDEF0123456789").is_some());
    assert!(parse_watchdog_arg("--watchdog=4294967295:ABCDEF0123456789").is_some());
    // The C parser accepts the same two lengths and character class.
    for bad in [
        "",
        "--watchdog=",
        "watchdog=1:abc",
        "--watchdog=0:abcdef0123456789",
        "--watchdog=pid:abcdef0123456789",
        "--watchdog=1:",
        "--watchdog=1:ABCDEF",
        "--watchdog=1:abcdef012345678901234567890123456789",
        "--watchdog=1:zzzzzzzzzzzzzzzz",
        "--watchdog=1:2:3",
        "--watchdog=4294967296:abcdef",
        "--watchdog=-1:abcdef",
        "--other=1:abcdef",
    ] {
        assert_eq!(parse_watchdog_arg(bad), None, "must reject {bad:?}");
    }
}

#[test]
fn clean_exit_is_manual_reset_but_heartbeat_is_auto_reset() {
    let manual = test_event("manual", true);
    assert!(!is_signalled(&manual));
    assert!(manual.signal());
    assert!(is_signalled(&manual));
    assert!(is_signalled(&manual), "manual event stays signalled");
    assert!(reset_event(&manual));
    assert!(!is_signalled(&manual));

    let auto = test_event("auto", false);
    assert!(!is_signalled(&auto));
    assert!(auto.signal());
    assert!(wait_signalled(&auto, Duration::from_millis(20)));
    // Auto-reset is consumed by the wait: a second wait times out. The C
    // watchdog relies on this to detect missed heartbeats.
    assert!(!wait_signalled(&auto, Duration::from_millis(20)));
    assert!(auto.signal());
    assert!(is_signalled(&auto));
    assert!(!is_signalled(&auto), "consumed by the liveness check");
}

#[cfg(not(feature = "store"))]
#[test]
fn watchdog_binary_refresh_is_byte_exact_and_app_dir_wins() {
    assert!(needs_watchdog_refresh(None, WATCHDOG_BYTES));
    assert!(!needs_watchdog_refresh(
        Some(WATCHDOG_BYTES),
        WATCHDOG_BYTES
    ));
    let mut same_length = WATCHDOG_BYTES.to_vec();
    if let Some(byte) = same_length.first_mut() {
        *byte ^= 0xFF;
    }
    assert!(needs_watchdog_refresh(Some(&same_length), WATCHDOG_BYTES));

    let unique = format!(
        "ot-watchdog-select-{}",
        TEST_ID.fetch_add(1, Ordering::Relaxed)
    );
    let app_exe = std::env::temp_dir().join(format!("{unique}-app.exe"));
    let stale_exe = std::env::temp_dir().join(format!("{unique}-stale.exe"));
    let missing = std::env::temp_dir().join(format!("{unique}-missing.exe"));
    let data_exe = std::env::temp_dir().join(format!("{unique}-data.exe"));
    fs::write(&app_exe, WATCHDOG_BYTES).expect("temp app-dir exe must be writable");
    fs::write(&stale_exe, b"stale").expect("temp stale exe must be writable");
    assert_eq!(
        select_watchdog_path(Some(app_exe.clone()), data_exe.clone()),
        app_exe
    );
    // A missing or non-identical app-dir binary falls back to the
    // materialized copy instead of silently running wrong code.
    assert_eq!(
        select_watchdog_path(Some(missing), data_exe.clone()),
        data_exe
    );
    assert_eq!(
        select_watchdog_path(Some(stale_exe.clone()), data_exe.clone()),
        data_exe
    );
    let _ = fs::remove_file(&app_exe);
    let _ = fs::remove_file(&stale_exe);
}

#[cfg(feature = "store")]
#[test]
fn store_watchdog_uses_packaged_side_by_side_binary_only() {
    let unique = format!(
        "ot-watchdog-store-{}",
        TEST_ID.fetch_add(1, Ordering::Relaxed)
    );
    let packaged = std::env::temp_dir().join(format!("{unique}-packaged.exe"));
    let missing = std::env::temp_dir().join(format!("{unique}-missing.exe"));
    std::fs::write(&packaged, b"MZ").expect("temp packaged exe must be writable");

    assert_eq!(
        select_packaged_watchdog_path(Some(packaged.clone())),
        Some(packaged.clone())
    );
    assert_eq!(select_packaged_watchdog_path(Some(missing)), None);
    assert_eq!(select_packaged_watchdog_path(None), None);

    let _ = std::fs::remove_file(&packaged);
}

#[test]
fn heartbeat_thread_pulses_until_stopped() {
    let heartbeat = test_event("heartbeat", false);
    let stop = HeartbeatStop::default();
    let thread = spawn_heartbeat(
        heartbeat.clone(),
        stop.clone(),
        Duration::from_millis(20),
        None,
    )
    .expect("heartbeat thread must spawn");

    assert!(
        wait_signalled(&heartbeat, Duration::from_secs(5)),
        "heartbeat must signal the named event"
    );
    // Auto-reset: the C watchdog's timeout loop sees a fresh pulse each time.
    assert!(!is_signalled(&heartbeat), "pulse was consumed by the wait");
    stop.request();
    thread.join().expect("heartbeat thread must stop cleanly");

    thread::sleep(Duration::from_millis(80));
    assert!(!is_signalled(&heartbeat), "no pulse after stop");
}

#[test]
fn heartbeat_requires_a_fresh_ui_tick() {
    let heartbeat = test_event("ui-heartbeat", false);
    let stop = HeartbeatStop::default();
    let ui_pulse = Arc::new(AtomicBool::new(false));
    let thread = spawn_heartbeat(
        heartbeat.clone(),
        stop.clone(),
        Duration::from_millis(10),
        Some(Arc::clone(&ui_pulse)),
    )
    .expect("heartbeat thread must spawn");
    assert!(!wait_signalled(&heartbeat, Duration::from_millis(50)));
    ui_pulse.store(true, Ordering::Release);
    assert!(wait_signalled(&heartbeat, Duration::from_secs(5)));
    assert!(!wait_signalled(&heartbeat, Duration::from_millis(50)));
    stop.request();
    thread.join().expect("heartbeat thread must stop");
}

#[test]
fn heartbeat_wakes_immediately_on_stop() {
    let heartbeat = test_event("fast-stop-hb", false);
    let stop = HeartbeatStop::default();
    let thread = spawn_heartbeat(
        heartbeat.clone(),
        stop.clone(),
        Duration::from_secs(10),
        None,
    )
    .expect("heartbeat thread must spawn");
    assert!(wait_signalled(&heartbeat, Duration::from_secs(5)));
    let started = Instant::now();
    stop.request();
    thread.join().expect("heartbeat thread must stop quickly");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "condvar stop must wake heartbeat without sleeping out the 10 s interval"
    );
}

/// A briefly-lived real child (`ping -n 5` ≈ 4 s) used where a test needs a
/// genuinely running watchdog process; output is discarded.
fn live_child() -> Child {
    Command::new("ping")
        .args(["-n", "5", "127.0.0.1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("ping must spawn as a stand-in watchdog child")
}

/// A real child that exits almost immediately (`ping -n 1`), for dead-child
/// liveness checks.
fn exited_child() -> Child {
    Command::new("ping")
        .args(["-n", "1", "127.0.0.1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("ping must spawn as a short-lived stand-in watchdog child")
}

#[test]
fn clean_exit_stops_heartbeat_before_signalling() {
    let heartbeat = test_event("clean-hb", false);
    let clean_exit = test_event("clean-exit", true);
    let stop = HeartbeatStop::default();
    let thread = spawn_heartbeat(
        heartbeat.clone(),
        stop.clone(),
        Duration::from_millis(20),
        None,
    );
    let mut state = WatchdogState {
        clean_exit: clean_exit.clone(),
        final_exit: test_event("stop-final", true),
        _heartbeat: heartbeat,
        ui_pulse: Arc::new(AtomicBool::new(true)),
        stop: stop.clone(),
        pulse_thread: thread,
        child: None,
    };

    assert!(!is_signalled(&clean_exit));
    assert!(stop_heartbeat_and_signal(&mut state));
    assert!(stop.is_stopped(), "heartbeat stop flag set");
    assert!(state.pulse_thread.is_none(), "thread joined and taken");
    assert!(is_signalled(&clean_exit), "clean-exit event signalled");
}

#[test]
fn clean_exit_signal_waits_for_verified_restore() {
    let _serial = GATE_SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let clean_exit = test_event("gate-clean", true);
    let heartbeat = test_event("gate-heartbeat", false);
    let stop = HeartbeatStop::default();
    let pulse_thread = spawn_heartbeat(
        heartbeat.clone(),
        stop.clone(),
        Duration::from_millis(20),
        None,
    );
    *WATCHDOG
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(WatchdogState {
        clean_exit: clean_exit.clone(),
        final_exit: test_event("gate-final", true),
        _heartbeat: heartbeat,
        ui_pulse: Arc::new(AtomicBool::new(true)),
        stop,
        pulse_thread,
        child: Some(live_child()),
    });

    // The legacy call in main.rs runs before restoration: it must not
    // consume the watchdog or signal a clean exit.
    set_restore_verified(false);
    assert!(!clean_exit_permitted(false));
    notify_clean_exit();
    assert!(is_armed(), "watchdog must remain armed before verification");
    assert!(!is_signalled(&clean_exit));

    // end_replacement verifies first; only then may the signal be sent.
    set_restore_verified(true);
    assert!(clean_exit_permitted(true));
    notify_clean_exit();
    assert!(is_signalled(&clean_exit));
    assert!(
        !is_armed(),
        "verified clean exit consumes the watchdog slot"
    );

    // A later failed restore must not leave a stale authorization behind.
    set_restore_verified(false);
    assert!(!is_restore_verified());
}

#[test]
fn final_exit_hands_recovery_to_the_watchdog_after_process_exit() {
    let _serial = GATE_SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let clean_exit = test_event("final-clean", true);
    let final_exit = test_event("final-handoff", true);
    *WATCHDOG
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(WatchdogState {
        clean_exit: clean_exit.clone(),
        final_exit: final_exit.clone(),
        _heartbeat: test_event("final-heartbeat", false),
        ui_pulse: Arc::new(AtomicBool::new(true)),
        stop: HeartbeatStop::default(),
        pulse_thread: None,
        child: None,
    });
    set_restore_verified(false);
    notify_final_exit();
    assert!(!is_signalled(&final_exit));
    assert!(!is_signalled(&clean_exit));
    set_restore_verified(true);
    notify_final_exit();
    assert!(is_signalled(&final_exit));
    assert!(is_signalled(&clean_exit));
    set_restore_verified(false);
}

#[test]
fn dead_child_or_dead_pulse_is_not_armed() {
    // Regression: `is_armed()` used to be a bare `slot.is_some()`, so a slot
    // whose C watchdog process had died (or whose pulse thread never ran —
    // including the `pulse_thread: None` spawn-failure path) still passed the
    // fail-closed gate in `begin_replacement`, and the occupied slot stopped
    // `arm()` from ever respawning a watchdog.
    let _serial = GATE_SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    // Running child + running pulse: live.
    let heartbeat = test_event("live-hb", false);
    let stop = HeartbeatStop::default();
    let mut live = WatchdogState {
        clean_exit: test_event("live-clean", true),
        final_exit: test_event("live-final", true),
        _heartbeat: heartbeat.clone(),
        ui_pulse: Arc::new(AtomicBool::new(true)),
        stop: stop.clone(),
        pulse_thread: spawn_heartbeat(heartbeat, stop.clone(), Duration::from_millis(20), None),
        child: Some(live_child()),
    };
    assert!(watchdog_state_is_live(&mut live), "both halves running");
    discard_watchdog_state(&mut live);

    // Running child + finished pulse thread: not live.
    let mut dead_pulse = WatchdogState {
        clean_exit: test_event("deadpulse-clean", true),
        final_exit: test_event("deadpulse-final", true),
        _heartbeat: test_event("deadpulse-hb", false),
        ui_pulse: Arc::new(AtomicBool::new(true)),
        stop: HeartbeatStop::default(),
        pulse_thread: Some(thread::spawn(|| {})),
        child: Some(live_child()),
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while watchdog_state_is_live(&mut dead_pulse) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !watchdog_state_is_live(&mut dead_pulse),
        "a finished pulse thread must not count as armed"
    );
    discard_watchdog_state(&mut dead_pulse);

    // Exited child + running pulse, installed in the real slot: not armed,
    // and discarding the stale slot leaves nothing armed behind.
    let heartbeat = test_event("deadchild-hb", false);
    let stop = HeartbeatStop::default();
    {
        let mut slot = WATCHDOG
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = Some(WatchdogState {
            clean_exit: test_event("deadchild-clean", true),
            final_exit: test_event("deadchild-final", true),
            _heartbeat: heartbeat.clone(),
            ui_pulse: Arc::new(AtomicBool::new(true)),
            stop: stop.clone(),
            pulse_thread: spawn_heartbeat(heartbeat, stop.clone(), Duration::from_millis(20), None),
            child: Some(exited_child()),
        });
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while is_armed() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !is_armed(),
        "an exited watchdog child must not count as armed"
    );
    // Take the stale state out and drop the lock *before* discarding it:
    // holding the guard across the final `is_armed()` below would deadlock
    // this thread on the non-reentrant mutex.
    let stale = {
        let mut slot = WATCHDOG
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.take()
    };
    if let Some(mut stale) = stale {
        discard_watchdog_state(&mut stale);
    }
    assert!(
        !is_armed(),
        "discarding the stale slot enables a fresh arm()"
    );
}

#[test]
fn heartbeat_loop_gives_up_on_a_broken_event_handle() {
    // A null handle makes `SetEvent` fail every time; the loop must stop
    // (ending the pulse thread, which liveness then reports as not armed)
    // instead of silently signalling nothing forever.
    let broken = EventHandle {
        raw: std::ptr::null_mut(),
        _owner: Arc::new(EventOwner::new(std::ptr::null_mut())),
    };
    let stop = HeartbeatStop::default();
    let thread = thread::spawn(move || {
        heartbeat_loop(broken, stop, Duration::from_millis(1), None);
    });
    thread
        .join()
        .expect("heartbeat loop must give up after repeated signal failures");
}

#[test]
fn native_watchdog_restores_a_hidden_taskbar_without_a_journal() {
    let source = include_str!("../../../../tools/watchdog/watchdog.c");
    let restore = source
        .split("static BOOL RestoreNativeTaskbars")
        .nth(1)
        .expect("RestoreNativeTaskbars must exist");
    let fallback = restore
        .split("if (!journalLoaded)")
        .nth(1)
        .expect("a missing journal must have an explicit fallback");
    let visible_check = fallback
        .find("IsWindowVisible(hPrimary)")
        .expect("the fallback must check whether the taskbar is hidden");
    let default_state = fallback
        .find("state = 0;")
        .expect("a hidden taskbar is restored with the default state");
    assert!(visible_check < default_state);
    // The restore loop (ABM_SETSTATE + SW_SHOW) runs after the fallback.
    let show = restore.find("ShowWindow(hPrimary, SW_SHOW)").unwrap();
    assert!(restore.find("if (!journalLoaded)").unwrap() < show);
}

/// A stand-in for a verified image: the preparation state machine only owns
/// and hands the handle around, so an ordinary open file is enough.
fn test_image(tag: &str) -> WatchdogImage {
    let path = std::env::temp_dir().join(format!(
        "ot-watchdog-preparation-{tag}-{}.exe",
        TEST_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let handle = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .expect("temp image file must be creatable");
    WatchdogImage {
        path,
        _handle: handle,
        _directory_guards: Vec::new(),
    }
}

/// Blocks until the shared gate is opened; stands in for the slow image
/// preparation so tests can observe the `Preparing` phase deterministically.
fn wait_until_released(gate: &(Mutex<bool>, Condvar)) {
    let (lock, condvar) = gate;
    let mut released = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while !*released {
        released = condvar
            .wait(released)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
    drop(released);
}

fn release(gate: &(Mutex<bool>, Condvar)) {
    let (lock, condvar) = gate;
    *lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
    condvar.notify_all();
}

#[test]
fn preparation_is_single_flight_and_take_joins_it() {
    let preparation = Arc::new(Preparation::new());
    let runs = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let work = |tag: &'static str| {
        let runs = Arc::clone(&runs);
        let gate = Arc::clone(&gate);
        let started = started_tx.clone();
        move || {
            runs.fetch_add(1, Ordering::SeqCst);
            let _ = started.send(());
            wait_until_released(&gate);
            Some(test_image(tag))
        }
    };
    preparation.start(work("first"));
    // A second request (second monitor, re-arm, another thread) joins the
    // in-flight preparation instead of duplicating it.
    preparation.start(work("second"));
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("preparation worker must start");
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "only one preparation may run"
    );

    // `take` waits for the worker instead of returning early.
    let taker = Arc::clone(&preparation);
    let handle = thread::spawn(move || taker.take());
    thread::sleep(Duration::from_millis(50));
    assert!(
        !handle.is_finished(),
        "take must join the in-flight preparation"
    );
    release(&gate);
    let image = handle
        .join()
        .expect("taker thread must finish")
        .expect("prepared image");
    let path = image.path.clone();
    drop(image);
    assert!(
        preparation.take().is_none(),
        "the image is handed out exactly once"
    );
    let _ = fs::remove_file(path);
}

#[test]
fn preparation_failure_yields_no_image_and_a_later_attempt_retries() {
    let preparation = Preparation::new();
    preparation.start(|| None);
    assert!(
        preparation.take().is_none(),
        "a failed preparation yields no image and arm() falls back"
    );
    // A failed attempt must not block a later one.
    preparation.start(|| Some(test_image("retry")));
    preparation.wait_settled();
    // A repeated request must keep the prepared image, not replace it.
    preparation.start(|| panic!("a prepared image must not be prepared again"));
    let image = preparation
        .take()
        .expect("the retained image must be handed out");
    let path = image.path.clone();
    drop(image);
    let _ = fs::remove_file(path);
    assert!(
        preparation.take().is_none(),
        "nothing else is prepared after the image was consumed"
    );
}

#[test]
fn cancel_discards_ready_and_in_flight_images() {
    // A ready image is dropped and never handed out.
    let preparation = Preparation::new();
    preparation.start(|| Some(test_image("cancel-ready")));
    preparation.wait_settled();
    preparation.cancel();
    assert!(
        preparation.take().is_none(),
        "a cancelled image must not be handed out"
    );

    // An in-flight worker discards its result when it was cancelled.
    let preparation = Preparation::new();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let worker_gate = Arc::clone(&gate);
    preparation.start(move || {
        wait_until_released(&worker_gate);
        Some(test_image("cancel-in-flight"))
    });
    preparation.cancel();
    release(&gate);
    assert!(
        preparation.take().is_none(),
        "a cancelled in-flight result must be discarded"
    );
}
