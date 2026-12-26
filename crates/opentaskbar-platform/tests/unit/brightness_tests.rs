use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::*;

fn mon(
    id: &str,
    name: &str,
    device_name: &str,
    is_primary: bool,
    is_internal: bool,
    level: u8,
    source: BrightnessSource,
) -> MonitorBrightness {
    MonitorBrightness {
        id: id.to_owned(),
        name: name.to_owned(),
        device_name: device_name.to_owned(),
        is_primary,
        is_internal,
        level,
        min_raw: 0,
        max_raw: if source == BrightnessSource::Unsupported {
            0
        } else {
            100
        },
        source,
    }
}

fn wait_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    predicate()
}

// ---------------------------------------------------------------------------
// Pure helper tests
// ---------------------------------------------------------------------------

#[test]
fn raw_and_percent_conversion_bounds_and_roundtrip() {
    assert_eq!(raw_to_percent(50, 0, 100), 50);
    assert_eq!(raw_to_percent(0, 0, 100), 0);
    assert_eq!(raw_to_percent(100, 0, 100), 100);
    assert_eq!(raw_to_percent(35, 10, 60), 50);
    // Clamping outside [min, max].
    assert_eq!(raw_to_percent(5, 10, 60), 0);
    assert_eq!(raw_to_percent(999, 10, 60), 100);
    // Degenerate ranges (max <= min).
    assert_eq!(raw_to_percent(50, 50, 50), 0);
    assert_eq!(raw_to_percent(50, 80, 20), 0);
    assert_eq!(percent_to_raw(50, 50, 50), 50);
    assert_eq!(percent_to_raw(50, 80, 20), 80);

    // Percent clamping above 100.
    assert_eq!(percent_to_raw(150, 10, 60), 60);
    assert_eq!(percent_to_raw(0, 10, 60), 10);
    assert_eq!(percent_to_raw(50, 0, 255), 128);

    // Exact round-trip for ranges with >= 100 steps.
    for (min, max) in [(0, 100), (0, 255), (20, 220), (0, 1000)] {
        for pct in 0..=100u8 {
            let raw = percent_to_raw(pct, min, max);
            assert!((min..=max).contains(&raw));
            assert_eq!(raw_to_percent(raw, min, max), pct);
        }
    }
}

#[test]
fn order_monitors_places_primary_then_internal_then_natural_gdi() {
    let mut monitors = vec![
        mon(
            r"\\.\display10",
            "Ext 10",
            r"\\.\DISPLAY10",
            false,
            false,
            50,
            BrightnessSource::ExternalDdcCi,
        ),
        mon(
            r"\\.\display2#1",
            "Ext 2B",
            r"\\.\DISPLAY2",
            false,
            false,
            50,
            BrightnessSource::ExternalDdcCi,
        ),
        mon(
            r"\\.\display2#0",
            "Ext 2A",
            r"\\.\DISPLAY2",
            false,
            false,
            50,
            BrightnessSource::ExternalDdcCi,
        ),
        mon(
            r"\\.\display3",
            "Laptop Panel",
            r"\\.\DISPLAY3",
            false,
            true,
            60,
            BrightnessSource::InternalWmi,
        ),
        mon(
            r"\\.\display4",
            "Primary External",
            r"\\.\DISPLAY4",
            true,
            false,
            80,
            BrightnessSource::ExternalDdcCi,
        ),
    ];

    order_monitors(&mut monitors);

    let ordered_ids: Vec<&str> = monitors.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ordered_ids,
        vec![
            r"\\.\display4",
            r"\\.\display3",
            r"\\.\display2#0",
            r"\\.\display2#1",
            r"\\.\display10",
        ]
    );
}

#[test]
fn wmi_matches_ccd_path_handles_case_suffix_and_boundaries() {
    let ccd = r"\\?\DISPLAY#BOE08F3#4&1a2b3c&0&UID8388688#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
    assert!(wmi_matches_ccd_path(
        r"DISPLAY\BOE08F3\4&1a2b3c&0&UID8388688_0",
        ccd
    ));
    assert!(wmi_matches_ccd_path(
        r"display\boe08f3\4&1A2B3C&0&uid8388688",
        ccd
    ));
    // Boundary safety: UID25 must not falsely match UID256_0.
    assert!(!wmi_matches_ccd_path(
        r"DISPLAY\BOE08F3\4&1a2b3c&0&UID256_0",
        r"\\?\DISPLAY#BOE08F3#4&1a2b3c&0&UID25#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}"
    ));
    assert!(!wmi_matches_ccd_path(
        r"DISPLAY\OTHER\4&1a2b3c&0&UID8388688_0",
        ccd
    ));
    assert!(!wmi_matches_ccd_path("", ccd));
    assert!(!wmi_matches_ccd_path(
        r"DISPLAY\BOE08F3\4&1a2b3c&0&UID8388688_0",
        ""
    ));
}

#[test]
fn resolve_monitor_name_follows_priority_and_skips_generic_labels() {
    // 1. CCD EDID friendly name wins over everything.
    assert_eq!(
        resolve_monitor_name(
            Some("  Dell U2723QE  "),
            Some("Generic PnP Monitor"),
            r"\\.\DISPLAY1",
            1
        ),
        "Dell U2723QE"
    );
    // 2. Non-generic physical monitor description used when CCD name is absent/blank.
    assert_eq!(
        resolve_monitor_name(Some("   "), Some("LG UltraGear"), r"\\.\DISPLAY2", 2),
        "LG UltraGear"
    );
    // 3. Generic physical descriptions fall back to cleaned GDI display number.
    assert_eq!(
        resolve_monitor_name(None, Some("Generic PnP Monitor"), r"\\.\DISPLAY2", 5),
        "Display 2"
    );
    assert_eq!(
        resolve_monitor_name(None, Some("Generic Non-PnP Monitor"), r"\\.\DISPLAY11", 1),
        "Display 11"
    );
    // 4. Empty/non-numeric GDI falls back to 1-based fallback index (0 -> 1).
    assert_eq!(resolve_monitor_name(None, None, "", 0), "Display 1");
    assert_eq!(
        resolve_monitor_name(None, None, "wmi:panel", 3),
        "Display 3"
    );
}

#[test]
fn escape_wql_string_escapes_backslashes_and_quotes() {
    assert_eq!(
        escape_wql_string(r"DISPLAY\BOE'08F3\4&1a2b_0"),
        r"DISPLAY\\BOE\'08F3\\4&1a2b_0"
    );
}

#[test]
fn apply_unison_delta_preserves_relative_offsets_and_clamps() {
    let mut monitors = vec![
        mon(
            r"\\.\display1",
            "Laptop",
            r"\\.\DISPLAY1",
            true,
            true,
            60,
            BrightnessSource::InternalWmi,
        ),
        mon(
            r"\\.\display2",
            "External",
            r"\\.\DISPLAY2",
            false,
            false,
            80,
            BrightnessSource::ExternalDdcCi,
        ),
        mon(
            r"\\.\display3",
            "No DDC",
            r"\\.\DISPLAY3",
            false,
            false,
            0,
            BrightnessSource::Unsupported,
        ),
    ];

    // Drag external +10 (80 -> 90) => laptop 60 -> 70, unsupported untouched.
    let changed = apply_unison_delta(&mut monitors, r"\\.\display2", 90);
    assert_eq!(
        changed,
        vec![
            (r"\\.\display1".to_owned(), 70),
            (r"\\.\display2".to_owned(), 90),
        ]
    );
    assert_eq!(monitors[0].level, 70);
    assert_eq!(monitors[1].level, 90);
    assert_eq!(monitors[2].level, 0);

    // Drag laptop +20 (70 -> 90) => external clamps at 100.
    let changed = apply_unison_delta(&mut monitors, r"\\.\display1", 90);
    assert_eq!(
        changed,
        vec![
            (r"\\.\display1".to_owned(), 90),
            (r"\\.\display2".to_owned(), 100),
        ]
    );

    // Drag laptop down by 90 (90 -> 0) => external drops to 10.
    let changed = apply_unison_delta(&mut monitors, r"\\.\display1", 0);
    assert_eq!(
        changed,
        vec![
            (r"\\.\display1".to_owned(), 0),
            (r"\\.\display2".to_owned(), 10),
        ]
    );

    // Missing or unsupported anchor yields no changes.
    assert_eq!(
        apply_unison_delta(&mut monitors, r"\\.\display3", 50),
        vec![]
    );
    assert_eq!(
        apply_unison_delta(&mut monitors, r"\\.\display99", 50),
        vec![]
    );
    // Zero delta yields no changes.
    assert_eq!(
        apply_unison_delta(&mut monitors, r"\\.\display1", 0),
        vec![]
    );
}

#[test]
fn apply_step_handles_preferred_device_unison_and_fallbacks() {
    let mut monitors = vec![
        mon(
            r"\\.\display1",
            "Primary",
            r"\\.\DISPLAY1",
            true,
            true,
            50,
            BrightnessSource::InternalWmi,
        ),
        mon(
            r"\\.\display2",
            "Secondary",
            r"\\.\DISPLAY2",
            false,
            false,
            95,
            BrightnessSource::ExternalDdcCi,
        ),
        mon(
            r"\\.\display3",
            "Unsupported",
            r"\\.\DISPLAY3",
            false,
            false,
            0,
            BrightnessSource::Unsupported,
        ),
    ];

    // Single-monitor step targeting DISPLAY2.
    let (changed, display_pct) = apply_step(&mut monitors, Some(r"\\.\DISPLAY2"), 10, false);
    assert_eq!(changed, vec![(r"\\.\display2".to_owned(), 100)]);
    assert_eq!(display_pct, Some(100));
    assert_eq!(monitors[0].level, 50);

    // Stepping an already-clamped monitor produces no write but still returns Some(100) for HUD.
    let (changed, display_pct) = apply_step(&mut monitors, Some(r"\\.\DISPLAY2"), 5, false);
    assert_eq!(changed, vec![]);
    assert_eq!(display_pct, Some(100));

    // Preferred device is unsupported -> falls back to primary supported monitor.
    let (changed, display_pct) = apply_step(&mut monitors, Some(r"\\.\DISPLAY3"), -10, false);
    assert_eq!(changed, vec![(r"\\.\display1".to_owned(), 40)]);
    assert_eq!(display_pct, Some(40));

    // Unison step updates all supported monitors and reports preferred device level.
    let (changed, display_pct) = apply_step(&mut monitors, Some(r"\\.\DISPLAY2"), -15, true);
    assert_eq!(
        changed,
        vec![
            (r"\\.\display1".to_owned(), 25),
            (r"\\.\display2".to_owned(), 85),
        ]
    );
    assert_eq!(display_pct, Some(85));

    // All unsupported -> (empty, None).
    let mut none_supported = vec![mon(
        r"\\.\display1",
        "No DDC",
        r"\\.\DISPLAY1",
        true,
        false,
        0,
        BrightnessSource::Unsupported,
    )];
    assert_eq!(
        apply_step(&mut none_supported, None, 5, false),
        (vec![], None)
    );
}

#[test]
fn error_display_and_monitor_support_flag() {
    assert_ne!(BrightnessError::DdcUnavailable.to_string(), "");
    assert_ne!(BrightnessError::WmiUnavailable.to_string(), "");
    assert_ne!(BrightnessError::MonitorNotFound.to_string(), "");
    assert!(
        BrightnessError::IoFailed("nack".to_owned())
            .to_string()
            .contains("nack")
    );

    assert!(mon("a", "A", "A", true, true, 50, BrightnessSource::InternalWmi).is_supported());
    assert!(
        mon(
            "b",
            "B",
            "B",
            false,
            false,
            50,
            BrightnessSource::ExternalDdcCi
        )
        .is_supported()
    );
    assert!(
        !mon(
            "c",
            "C",
            "C",
            false,
            false,
            0,
            BrightnessSource::Unsupported
        )
        .is_supported()
    );
}

#[test]
fn wmi_brightness_retry_refreshes_stale_instance_name() {
    use std::cell::{Cell, RefCell};

    // A first-write success never refreshes and writes exactly once.
    let writes: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let refreshes = Cell::new(0);
    let result = set_wmi_brightness_with_retry(
        "old",
        40,
        |name, level| {
            writes.borrow_mut().push(name.to_owned());
            assert_eq!(level, 40);
            Ok(())
        },
        || {
            refreshes.set(refreshes.get() + 1);
            Some("new".to_owned())
        },
    );
    assert!(result.is_ok());
    assert_eq!(*writes.borrow(), vec!["old".to_owned()]);
    assert_eq!(refreshes.get(), 0);

    // A stale instance name fails the first write; the refresh yields a fresh
    // name and the retry succeeds, so the join is recovered.
    let writes: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let refreshes = Cell::new(0);
    let result = set_wmi_brightness_with_retry(
        "stale",
        55,
        |name, _level| {
            writes.borrow_mut().push(name.to_owned());
            if name == "stale" {
                Err(BrightnessError::IoFailed("WBEM_E_NOT_FOUND".to_owned()))
            } else {
                Ok(())
            }
        },
        || {
            refreshes.set(refreshes.get() + 1);
            Some("fresh".to_owned())
        },
    );
    assert!(result.is_ok());
    assert_eq!(
        *writes.borrow(),
        vec!["stale".to_owned(), "fresh".to_owned()]
    );
    assert_eq!(refreshes.get(), 1);

    // When the display no longer maps to an instance, the original error is
    // preserved and no retry is attempted.
    let writes: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let refreshes = Cell::new(0);
    let result = set_wmi_brightness_with_retry(
        "gone",
        10,
        |name, _level| {
            writes.borrow_mut().push(name.to_owned());
            Err(BrightnessError::IoFailed("WBEM_E_NOT_FOUND".to_owned()))
        },
        || {
            refreshes.set(refreshes.get() + 1);
            None
        },
    );
    assert_eq!(
        result,
        Err(BrightnessError::IoFailed("WBEM_E_NOT_FOUND".to_owned()))
    );
    assert_eq!(*writes.borrow(), vec!["gone".to_owned()]);
    assert_eq!(refreshes.get(), 1);

    // When the refresh yields a name but the retry still fails, the retry's
    // error is the one surfaced.
    let result = set_wmi_brightness_with_retry(
        "a",
        1,
        |name, _level| Err(BrightnessError::IoFailed(format!("fail:{name}"))),
        || Some("b".to_owned()),
    );
    assert_eq!(result, Err(BrightnessError::IoFailed("fail:b".to_owned())));
}

// ---------------------------------------------------------------------------
// BrightnessController tests (hardware-free via MockBrightnessBackend)
// ---------------------------------------------------------------------------

#[test]
fn controller_is_lazy_until_first_use_and_shutdown_cleans_up() {
    let backend = Arc::new(MockBrightnessBackend::new(vec![mon(
        r"\\.\display1",
        "Built-in Display",
        r"\\.\DISPLAY1",
        true,
        true,
        70,
        BrightnessSource::InternalWmi,
    )]));
    let controller = BrightnessController::with_backend(backend.clone(), Duration::ZERO);

    // Zero threads spawned on construction.
    assert!(!controller.has_live_worker());
    let initial = controller.snapshot();
    assert!(!initial.initialized);
    assert!(!initial.loading);
    assert_eq!(initial.monitors, vec![]);

    let done = Arc::new(AtomicUsize::new(0));
    let done_cb = Arc::clone(&done);
    controller.refresh_async(
        false,
        Some(Arc::new(move || {
            done_cb.fetch_add(1, Ordering::SeqCst);
        })),
    );
    assert!(wait_until(Duration::from_secs(2), || {
        done.load(Ordering::SeqCst) == 1 && controller.snapshot().initialized
    }));
    assert!(controller.has_live_worker());

    let snap = controller.snapshot();
    assert!(snap.initialized);
    assert!(!snap.loading);
    assert_eq!(snap.monitors.len(), 1);
    assert_eq!(snap.monitors[0].level, 70);
    assert_eq!(backend.enumerate_count(), 1);

    // Shutdown stops the worker and clears cached state.
    controller.shutdown();
    assert!(!controller.has_live_worker());
    let cleared = controller.snapshot();
    assert!(!cleared.initialized);
    assert_eq!(cleared.monitors, vec![]);

    // Subsequent refresh cleanly restarts a fresh worker.
    controller.refresh_async(false, None);
    assert!(wait_until(Duration::from_secs(2), || {
        controller.snapshot().initialized
    }));
    assert_eq!(backend.enumerate_count(), 2);
    controller.shutdown();
}

#[test]
fn controller_optimistic_updates_and_write_coalescing() {
    let backend = Arc::new(MockBrightnessBackend::new(vec![
        mon(
            r"\\.\display1",
            "Laptop",
            r"\\.\DISPLAY1",
            true,
            true,
            50,
            BrightnessSource::InternalWmi,
        ),
        mon(
            r"\\.\display2",
            "Dell",
            r"\\.\DISPLAY2",
            false,
            false,
            70,
            BrightnessSource::ExternalDdcCi,
        ),
    ]));
    // Use a 60 ms debounce window so a rapid burst reliably coalesces into a single write.
    let controller = BrightnessController::with_backend(backend.clone(), Duration::from_millis(60));
    controller.refresh_async(true, None);
    assert!(wait_until(Duration::from_secs(2), || {
        controller.snapshot().initialized
    }));

    let rev_before = controller.snapshot().revision;
    for lvl in 51..=75u8 {
        let out = controller.set_monitor_brightness(r"\\.\display1", lvl, false);
        assert_eq!(out, Some(lvl));
    }

    // Optimistic snapshot reflects the final value immediately before the worker flushes.
    let snap = controller.snapshot();
    assert_eq!(snap.monitors[0].level, 75);
    assert_eq!(snap.monitors[1].level, 70);
    assert!(snap.revision > rev_before);

    // Wait for the debounced flush and verify all 25 calls coalesced into one write.
    assert!(wait_until(Duration::from_secs(2), || {
        !backend.write_log().is_empty()
    }));
    thread::sleep(Duration::from_millis(40));
    assert_eq!(backend.write_log(), vec![(r"\\.\display1".to_owned(), 75)]);

    // Test unison step_brightness.
    backend.clear_write_log();
    let stepped = controller.step_brightness(Some(r"\\.\DISPLAY2"), 10, true);
    assert_eq!(stepped, Some(80));
    let snap = controller.snapshot();
    assert_eq!(snap.monitors[0].level, 85);
    assert_eq!(snap.monitors[1].level, 80);

    assert!(wait_until(Duration::from_secs(2), || {
        backend.write_log().len() == 2
    }));
    assert_eq!(
        backend.write_log(),
        vec![
            (r"\\.\display1".to_owned(), 85),
            (r"\\.\display2".to_owned(), 80),
        ]
    );
    controller.shutdown();
}

#[test]
fn stepping_a_missing_monitor_id_writes_nothing() {
    let backend = Arc::new(MockBrightnessBackend::new(vec![mon(
        "monitor-1",
        "Display",
        r"\\.\DISPLAY1",
        true,
        false,
        50,
        BrightnessSource::ExternalDdcCi,
    )]));
    let controller = BrightnessController::with_backend(backend, Duration::ZERO);
    controller.refresh_async(true, None);
    assert!(wait_until(Duration::from_secs(2), || controller
        .snapshot()
        .initialized));

    assert_eq!(controller.step_monitor_brightness("gone", 10, false), None);
    assert_eq!(controller.snapshot().monitors[0].level, 50);
    assert_eq!(
        controller.step_monitor_brightness("monitor-1", 10, false),
        Some(60)
    );
    // Untargeted chip and island steps keep their fallback.
    assert_eq!(controller.step_brightness(Some("gone"), 5, false), Some(65));
}

#[test]
fn controller_echo_suppression_preserves_optimistic_level_until_forced_refresh() {
    let backend = Arc::new(MockBrightnessBackend::new(vec![mon(
        r"\\.\display1",
        "Slow DDC",
        r"\\.\DISPLAY1",
        true,
        false,
        40,
        BrightnessSource::ExternalDdcCi,
    )]));
    // Short refresh cooldown (0 ms) + long echo suppression (1500 ms) to test echo suppression cleanly.
    let controller = BrightnessController::with_timings(
        backend.clone(),
        Duration::ZERO,
        Duration::from_millis(40),
        Duration::from_millis(1500),
        Duration::ZERO,
    );

    controller.refresh_async(true, None);
    assert!(wait_until(Duration::from_secs(2), || {
        controller.snapshot().initialized
    }));
    assert_eq!(controller.snapshot().monitors[0].level, 40);

    // User drags slider to 80%.
    assert_eq!(
        controller.set_monitor_brightness(r"\\.\display1", 80, false),
        Some(80)
    );
    assert!(wait_until(Duration::from_secs(2), || {
        backend.write_log() == vec![(r"\\.\display1".to_owned(), 80)]
    }));

    // Simulate slow DDC/CI firmware still reporting stale 40%.
    backend.set_monitors(vec![mon(
        r"\\.\display1",
        "Slow DDC",
        r"\\.\DISPLAY1",
        true,
        false,
        40,
        BrightnessSource::ExternalDdcCi,
    )]);

    // Automatic background refresh (force == false) MUST preserve optimistic 80%.
    let bg_done = Arc::new(AtomicUsize::new(0));
    let bg_cb = Arc::clone(&bg_done);
    controller.refresh_async(
        false,
        Some(Arc::new(move || {
            bg_cb.fetch_add(1, Ordering::SeqCst);
        })),
    );
    assert!(wait_until(Duration::from_secs(2), || {
        bg_done.load(Ordering::SeqCst) == 1
    }));
    assert_eq!(controller.snapshot().monitors[0].level, 80);

    // Explicit manual refresh (force == true) clears echo suppression and reads true hardware 40%.
    let force_done = Arc::new(AtomicUsize::new(0));
    let force_cb = Arc::clone(&force_done);
    controller.refresh_async(
        true,
        Some(Arc::new(move || {
            force_cb.fetch_add(1, Ordering::SeqCst);
        })),
    );
    assert!(wait_until(Duration::from_secs(2), || {
        force_done.load(Ordering::SeqCst) == 1
    }));
    assert_eq!(controller.snapshot().monitors[0].level, 40);

    controller.shutdown();
}

#[test]
fn controller_respects_cooldown_and_debounces_display_change_bursts() {
    let backend = Arc::new(MockBrightnessBackend::new(vec![mon(
        r"\\.\display1",
        "Primary",
        r"\\.\DISPLAY1",
        true,
        true,
        65,
        BrightnessSource::InternalWmi,
    )]));
    let controller = BrightnessController::with_timings(
        backend.clone(),
        Duration::ZERO,
        Duration::from_millis(60),
        Duration::from_millis(1500),
        Duration::from_secs(30),
    );

    controller.refresh_async(false, None);
    assert!(wait_until(Duration::from_secs(2), || {
        controller.snapshot().initialized
    }));
    assert_eq!(backend.enumerate_count(), 1);

    // Second non-forced refresh within 30 s cooldown is skipped.
    controller.refresh_async(false, None);
    thread::sleep(Duration::from_millis(40));
    assert_eq!(backend.enumerate_count(), 1);

    // Burst of 5 display-change notifications coalesces into a single re-probe.
    let done = Arc::new(AtomicUsize::new(0));
    for _ in 0..5 {
        let cb_counter = Arc::clone(&done);
        controller.schedule_display_change_refresh(Some(Arc::new(move || {
            cb_counter.fetch_add(1, Ordering::SeqCst);
        })));
        thread::sleep(Duration::from_millis(10));
    }

    assert!(wait_until(Duration::from_secs(2), || {
        backend.enumerate_count() == 2 && done.load(Ordering::SeqCst) == 5
    }));
    thread::sleep(Duration::from_millis(50));
    assert_eq!(backend.enumerate_count(), 2);

    controller.shutdown();
}

#[test]
fn cached_service_reconnects_only_after_a_failed_operation() {
    let mut slot: Option<u32> = None;
    let connects = std::cell::Cell::new(0);
    let connect = || {
        connects.set(connects.get() + 1);
        Ok::<u32, &'static str>(connects.get())
    };
    // Consecutive successful operations reuse one connection.
    assert_eq!(
        with_cached(&mut slot, connect, |id| Ok::<_, &'static str>(*id * 2)),
        Ok(2)
    );
    assert_eq!(
        with_cached(&mut slot, connect, |id| Ok::<_, &'static str>(*id * 2)),
        Ok(2)
    );
    assert_eq!(connects.get(), 1);
    // A failed operation discards it, so the next one reconnects.
    assert_eq!(
        with_cached(&mut slot, connect, |_| Err::<(), &'static str>("broken")),
        Err("broken")
    );
    assert!(slot.is_none());
    assert_eq!(
        with_cached(&mut slot, connect, |id| Ok::<_, &'static str>(*id)),
        Ok(2)
    );
    assert_eq!(connects.get(), 2);
}

#[test]
fn disambiguate_monitor_names_suffixes_duplicates_only() {
    let mut monitors = vec![
        mon(
            "d1",
            "Dell U2723QE",
            r"\\.\DISPLAY1",
            true,
            false,
            70,
            BrightnessSource::ExternalDdcCi,
        ),
        mon(
            "d2",
            "Built-in Display",
            r"\\.\DISPLAY2",
            false,
            true,
            60,
            BrightnessSource::InternalWmi,
        ),
        mon(
            "d3",
            "dell u2723qe",
            r"\\.\DISPLAY3",
            false,
            false,
            80,
            BrightnessSource::ExternalDdcCi,
        ),
    ];
    disambiguate_monitor_names(&mut monitors);
    assert_eq!(monitors[0].name, "Dell U2723QE (1)");
    assert_eq!(monitors[1].name, "Built-in Display");
    assert_eq!(monitors[2].name, "dell u2723qe (2)");
}
