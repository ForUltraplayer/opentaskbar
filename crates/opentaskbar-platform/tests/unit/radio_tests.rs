#![allow(clippy::redundant_closure_for_method_calls)]
use super::*;

#[test]
fn radio_kind_strings_are_normalized() {
    assert_eq!(normalize_kind(" Wi-Fi "), Some(RADIO_KIND_WIFI));
    assert_eq!(normalize_kind("wlan"), Some(RADIO_KIND_WIFI));
    assert_eq!(normalize_kind("BT"), Some(RADIO_KIND_BLUETOOTH));
    assert_eq!(normalize_kind("nightlight"), None);
    assert_eq!(RADIO_STATE_ON, 1);
    assert_eq!(RADIO_STATE_OFF, 2);
    assert_eq!(RADIO_KIND_BLUETOOTH, 3);
    assert_eq!(ASYNC_STATUS_COMPLETED, 1);
}

#[test]
fn winrt_radio_refresh_completes_without_crashing() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // Exercises the real combase.dll WinRT activation, QueryInterface(IAsyncInfo),
    // and IAsyncOperation::GetResults path that previously faulted with 0xC0000005.
    let _ = refresh_cache();
    let _ = state("wifi");
    let _ = state("bluetooth");
}

fn wait_for_last_set_failure() -> Option<&'static str> {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(error) = take_last_set_failure() {
            return Some(error);
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn set_is_non_blocking_and_rolls_back_optimistic_cache_on_failure() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // Tests must never flip the developer's actual Wi-Fi adapter.
    TEST_SUPPRESS_WRITES.store(true, Ordering::Relaxed);
    TEST_SUPPRESS_REFRESH.store(true, Ordering::Relaxed);
    assert!(!set("nightlight", true), "unknown kinds must be rejected");
    assert_eq!(take_last_set_failure(), Some("RadioUnknownKind"));

    WIFI_STATE.store(-1, Ordering::Relaxed);
    assert!(set("wifi", true), "a valid toggle must not report failure");
    assert_eq!(WIFI_STATE.load(Ordering::Relaxed), 1, "chip flips at once");
    assert_eq!(
        wait_for_last_set_failure(),
        Some("RadioWriteFailed"),
        "a denied WinRT write must reach the caller"
    );
    assert_eq!(
        WIFI_STATE.load(Ordering::Relaxed),
        -1,
        "a failed write must not leave a false 'on' in the cache"
    );

    assert!(set("wi-fi", false));
    assert_eq!(wait_for_last_set_failure(), Some("RadioWriteFailed"));
    WIFI_STATE.store(-1, Ordering::Relaxed);
    assert!(!set_blocking("nightlight", true));
    TEST_SUPPRESS_WRITES.store(false, Ordering::Relaxed);
    TEST_SUPPRESS_REFRESH.store(false, Ordering::Relaxed);
}

#[test]
fn refresh_flag_is_cleared_when_the_worker_panics() {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while REFRESH_IN_FLIGHT.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!REFRESH_IN_FLIGHT.load(Ordering::Acquire));
    TEST_REFRESH_PANIC.store(true, Ordering::Relaxed);
    refresh_async();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while REFRESH_IN_FLIGHT.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !REFRESH_IN_FLIGHT.load(Ordering::Acquire),
        "a panicking refresh worker must not block all future refreshes"
    );
}

#[test]
fn monitor_stop_flag_can_be_raised_and_reset() {
    stop_state_monitor();
    assert!(*MONITOR_STOP.lock().unwrap());
    // The interval wait returns immediately once a stop is requested.
    let started = std::time::Instant::now();
    assert!(monitor_wait_interval());
    assert!(started.elapsed() < Duration::from_secs(1));
    reset_monitor_stop();
    assert!(!*MONITOR_STOP.lock().unwrap());
}

#[test]
fn state_reads_cache_only_without_refresh_or_join() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = REFRESH_CALLS.load(Ordering::Relaxed);

    // Cached values are returned without touching COM or spawning a worker.
    WIFI_STATE.store(1, Ordering::Relaxed);
    BLUETOOTH_STATE.store(0, Ordering::Relaxed);
    assert!(state("wifi"));
    assert!(!state("bluetooth"));
    assert!(!state("nightlight"));

    // A cold (-1) cache is reported as false; the monitor thread refreshes it.
    WIFI_STATE.store(-1, Ordering::Relaxed);
    BLUETOOTH_STATE.store(-1, Ordering::Relaxed);
    assert!(!state("wifi"));
    assert!(!state("bluetooth"));

    assert_eq!(
        REFRESH_CALLS.load(Ordering::Relaxed),
        before,
        "state() must never call refresh_cache() (spawn + join) on the UI path"
    );
}
