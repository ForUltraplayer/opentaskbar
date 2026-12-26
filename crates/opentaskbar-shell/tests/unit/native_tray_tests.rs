use super::*;

#[test]
#[ignore = "requires an interactive Windows 11 desktop with a visible XAML taskbar"]
fn interactive_native_start_is_recognized() {
    let lease = try_acquire().expect("native taskbar");
    assert!(query_xaml_start(lease), "UIA query did not recognize Start");
    assert!(
        xaml_start_present(&lease),
        "bounded query did not recognize Start"
    );
    let content = primary_content(&lease, 0).expect("primary tray");
    assert!(
        content_is_ready_for_replacement(content),
        "content mask: {content}"
    );
}

#[test]
fn visible_tray_does_not_verify_missing_recorded_content() {
    let expected = START_CONTENT | TASK_LIST_CONTENT | TASK_BAND_CONTENT;
    assert!(!content_is_restored(expected, Some(START_CONTENT)));
    assert!(!content_is_restored(expected, Some(TASK_LIST_CONTENT)));
    assert!(!content_is_restored(0, None));
    assert!(content_is_restored(expected, Some(expected)));
    assert!(!content_is_restored(0, Some(0)));
    assert!(!content_is_restored(0, Some(START_CONTENT)));
    assert!(!content_is_restored(START_CONTENT, Some(START_CONTENT)));
    assert!(content_is_restored(
        0,
        Some(START_CONTENT | TASK_BAND_CONTENT)
    ));
    assert!(!content_is_restored(
        XAML_START_CONTENT | TASK_BAND_CONTENT,
        Some(TASK_BAND_CONTENT)
    ));
    assert!(content_is_restored(
        XAML_START_CONTENT | TASK_BAND_CONTENT,
        Some(XAML_START_CONTENT | TASK_BAND_CONTENT)
    ));
}

#[test]
fn restored_start_can_change_its_shell_representation() {
    assert!(content_is_restored(
        START_CONTENT | TASK_BAND_CONTENT,
        Some(XAML_START_CONTENT | TASK_BAND_CONTENT)
    ));
    assert!(content_is_restored(
        XAML_START_CONTENT | TASK_BAND_CONTENT,
        Some(START_CONTENT | TASK_BAND_CONTENT)
    ));
    assert!(!content_is_restored(
        START_CONTENT | TASK_BAND_CONTENT,
        Some(XAML_START_CONTENT | TASK_LIST_CONTENT)
    ));
}

#[test]
fn replacement_requires_start_and_task_content() {
    assert!(!content_is_ready_for_replacement(0));
    assert!(!content_is_ready_for_replacement(START_CONTENT));
    assert!(!content_is_ready_for_replacement(
        TASK_LIST_CONTENT | TASK_BAND_CONTENT
    ));
    assert!(content_is_ready_for_replacement(
        START_CONTENT | TASK_LIST_CONTENT
    ));
    assert!(content_is_ready_for_replacement(
        START_CONTENT | TASK_BAND_CONTENT
    ));
    assert!(!content_is_ready_for_replacement(XAML_START_CONTENT));
    assert!(content_is_ready_for_replacement(
        XAML_START_CONTENT | TASK_BAND_CONTENT
    ));
}

#[test]
fn slid_away_auto_hide_taskbar_is_ready_without_reviving_classic_children() {
    let present = START_CONTENT | TASK_LIST_CONTENT | TASK_BAND_CONTENT | XAML_START_CONTENT;
    let content = auto_hidden_content(TASK_BAND_CONTENT, present);
    assert_eq!(content, XAML_START_CONTENT | TASK_BAND_CONTENT);
    assert!(content_is_ready_for_replacement(content));
    // Explorer has not built its Start host or its task band yet.
    assert!(!content_is_ready_for_replacement(auto_hidden_content(
        TASK_BAND_CONTENT,
        TASK_BAND_CONTENT
    )));
    assert!(!content_is_ready_for_replacement(auto_hidden_content(
        0, present
    )));
}

#[test]
fn lease_rejects_our_own_process_and_null_handles() {
    let ours = TaskbarLease {
        hwnd: 1,
        pid: std::process::id(),
    };
    assert!(!ours.is_valid());
    let null = TaskbarLease { hwnd: 0, pid: 4 };
    assert!(!null.is_valid());
}

#[test]
fn tray_class_identity_rejects_recycled_windows() {
    // A recycled HWND inherits nothing from the destroyed tray: liveness and
    // PID checks alone would pass for another Explorer window of the same
    // process, so the class must match a real tray class (case-insensitive).
    assert!(is_tray_class("Shell_TrayWnd"));
    assert!(is_tray_class("shell_traywnd"));
    assert!(is_tray_class("Shell_SecondaryTrayWnd"));
    assert!(!is_tray_class("Progman"));
    assert!(!is_tray_class("Shell_TrayWnd2"));
    assert!(!is_tray_class(""));
    // A secondary HWND reused for the primary is still a tray, but it
    // cannot satisfy both roles in the same recovery observation.
    let secondary = Some(SECONDARY_TRAY_WINDOW_CLASS);
    assert!(matches_tray_class("shell_secondarytraywnd", secondary));
    assert!(!matches_tray_class("Shell_TrayWnd", secondary));
    // A bogus lease never validates as the primary tray either.
    let bogus = TaskbarLease {
        hwnd: 0xDEAD,
        pid: 999_999,
    };
    assert!(!bogus.is_valid_primary());
    assert!(!bogus.is_valid_secondary());
}

#[test]
fn only_the_shell_process_owns_the_taskbar() {
    assert!(is_shell_owned(2564, 2564));
    // A fake tray in a test or a second dock process is not the taskbar.
    assert!(!is_shell_owned(3188, 2564));
    // No shell running: nothing qualifies.
    assert!(!is_shell_owned(2564, 0));
    assert!(!is_shell_owned(0, 0));
}

fn lease(hwnd: usize, pid: u32) -> TaskbarLease {
    TaskbarLease { hwnd, pid }
}

#[test]
fn discovery_cache_reuses_entries_that_still_validate() {
    let mut cache = ValidatedCache::<TaskbarLease>::default();
    let mut discoveries = 0;
    let shell_pid = 4242;
    for _ in 0..3 {
        let entries = cache.resolve(
            0,
            |entry| entry.hwnd != 0 && entry.pid == shell_pid,
            || {
                discoveries += 1;
                vec![lease(0x100, shell_pid), lease(0x200, shell_pid)]
            },
        );
        assert_eq!(entries.len(), 2);
    }
    // Three lookups, one enumeration: the validated leases were reused.
    assert_eq!(discoveries, 1);
}

#[test]
fn restore_rediscovers_secondary_trays_that_return_in_stages() {
    let mut cache = ValidatedCache::<TaskbarLease>::default();
    let mut discoveries = [vec![lease(10, 42)], vec![lease(10, 42), lease(20, 42)]].into_iter();
    // The first tray remains valid as Explorer creates the second one.
    // Once both are back, the next sample can reuse the complete result.
    for count in [1, 2, 2] {
        let trays = cache.resolve(
            2,
            |entry| entry.pid == 42,
            || discoveries.next().expect("unexpected extra enumeration"),
        );
        assert_eq!(trays.len(), count);
    }
}

#[test]
fn discovery_cache_rediscovers_after_explorer_restart() {
    let mut cache = ValidatedCache::<TaskbarLease>::default();
    let mut discoveries = 0;
    let first_shell = 1000;
    let restarted_shell = 2000;
    let first = cache.resolve(
        0,
        |entry| entry.pid == first_shell,
        || {
            discoveries += 1;
            vec![lease(0x100, first_shell)]
        },
    );
    assert_eq!(first[0].pid, first_shell);
    // Explorer restarted: the cached HWND now belongs to the old shell (or is
    // gone), so the cache must not be served and the new instance is queried.
    let second = cache.resolve(
        0,
        |entry| entry.pid == restarted_shell,
        || {
            discoveries += 1;
            vec![lease(0x300, restarted_shell)]
        },
    );
    assert_eq!(second[0].hwnd, 0x300);
    assert_eq!(second[0].pid, restarted_shell);
    assert_eq!(discoveries, 2);
}

#[test]
fn discovery_cache_rediscovers_when_a_cached_handle_dies() {
    use std::cell::Cell;
    let alive = Cell::new(0x100usize);
    let discoveries = Cell::new(0u32);
    let mut cache = ValidatedCache::<TaskbarLease>::default();
    let resolve = |cache: &mut ValidatedCache<TaskbarLease>| {
        cache.resolve(
            0,
            |entry| entry.hwnd == alive.get(),
            || {
                discoveries.set(discoveries.get() + 1);
                vec![lease(alive.get(), 4242)]
            },
        )
    };
    assert_eq!(resolve(&mut cache)[0].hwnd, 0x100);
    assert_eq!(resolve(&mut cache)[0].hwnd, 0x100);
    assert_eq!(discoveries.get(), 1);
    // The tray was destroyed and its handle recycled to a different window.
    alive.set(0x300);
    assert_eq!(resolve(&mut cache)[0].hwnd, 0x300);
    assert_eq!(discoveries.get(), 2);
}

#[test]
fn primary_cache_reuses_a_valid_lease_and_rediscovers_a_stale_one() {
    let mut cache = ValidatedCache::<TaskbarLease>::default();
    let mut discoveries = 0;
    let first = cache.resolve_one(
        |entry| entry.hwnd == 0x100,
        || {
            discoveries += 1;
            Some(lease(0x100, 4242))
        },
    );
    assert_eq!(first.map(|entry| entry.hwnd), Some(0x100));
    let again = cache.resolve_one(
        |entry| entry.hwnd == 0x100,
        || {
            discoveries += 1;
            Some(lease(0x100, 4242))
        },
    );
    assert_eq!(again.map(|entry| entry.hwnd), Some(0x100));
    assert_eq!(discoveries, 1);
    // The cached HWND was recycled: validation fails and discovery runs again.
    let replaced = cache.resolve_one(
        |entry| entry.hwnd == 0x300,
        || {
            discoveries += 1;
            Some(lease(0x300, 4242))
        },
    );
    assert_eq!(replaced.map(|entry| entry.hwnd), Some(0x300));
    assert_eq!(discoveries, 2);
}

#[test]
fn discovery_cache_retries_an_empty_shell() {
    // Explorer restarting: no tray exists yet. An empty discovery must not be
    // cached as "no trays", or every later lookup would keep returning none.
    let mut cache = ValidatedCache::<TaskbarLease>::default();
    let mut discoveries = 0;
    for _ in 0..2 {
        let found = cache.resolve(
            0,
            |_| false,
            || {
                discoveries += 1;
                Vec::new()
            },
        );
        assert!(found.is_empty());
    }
    assert_eq!(discoveries, 2);
}

#[test]
fn discovery_cache_invalidation_forces_rediscovery() {
    fn resolve(cache: &mut ValidatedCache<TaskbarLease>, discoveries: &mut u32) -> usize {
        cache
            .resolve(
                0,
                |_| true,
                || {
                    *discoveries += 1;
                    vec![lease(0x100, 4242)]
                },
            )
            .len()
    }

    let mut cache = ValidatedCache::<TaskbarLease>::default();
    let mut discoveries = 0;
    assert_eq!(resolve(&mut cache, &mut discoveries), 1);
    assert_eq!(resolve(&mut cache, &mut discoveries), 1);
    assert_eq!(discoveries, 1);
    // TaskbarCreated / display change / session change: even a lease that
    // would still validate must be dropped in favour of fresh discovery.
    cache.invalidate();
    assert_eq!(resolve(&mut cache, &mut discoveries), 1);
    assert_eq!(discoveries, 2);
}

#[test]
fn structure_readiness_requires_start_and_task_content() {
    assert!(!structure_is_initialized(0));
    assert!(!structure_is_initialized(START_CONTENT));
    assert!(!structure_is_initialized(
        TASK_LIST_CONTENT | TASK_BAND_CONTENT
    ));
    assert!(structure_is_initialized(START_CONTENT | TASK_LIST_CONTENT));
    assert!(structure_is_initialized(START_CONTENT | TASK_BAND_CONTENT));
    assert!(structure_is_initialized(
        XAML_START_CONTENT | TASK_BAND_CONTENT
    ));
}

#[test]
#[ignore = "requires an interactive Windows desktop with a running Explorer taskbar"]
fn interactive_shell_structure_is_initialized() {
    let lease = try_acquire().expect("native taskbar");
    let present = primary_structure(&lease).expect("primary tray");
    assert!(
        structure_is_initialized(present),
        "structure mask: {present}"
    );
    assert!(is_shell_initialized());
}

#[test]
fn filetime_age_handles_valid_pre_epoch_and_skew() {
    use std::time::Duration;
    let base = 116_444_736_000_000_000_u64 + 10_000_000 * 1_700_000_000;
    assert_eq!(
        filetime_age(base, Duration::from_secs(1_700_000_012)),
        Some(Duration::from_secs(12))
    );
    // Clock moved slightly backwards: clamp cleanly to zero.
    assert_eq!(
        filetime_age(base, Duration::from_secs(1_699_999_995)),
        Some(Duration::ZERO)
    );
    assert_eq!(filetime_age(0, Duration::from_secs(1_700_000_000)), None);
    assert_eq!(filetime_age(100, Duration::from_secs(1_700_000_000)), None);
}

#[test]
fn startup_settle_remaining_waits_only_while_explorer_is_young() {
    use std::time::Duration;
    let target = Duration::from_secs(15);
    assert_eq!(
        startup_settle_remaining(Some(Duration::from_secs(3)), target, true),
        Duration::from_secs(12)
    );
    assert_eq!(
        startup_settle_remaining(Some(Duration::from_secs(15)), target, true),
        Duration::ZERO
    );
    assert_eq!(
        startup_settle_remaining(Some(Duration::from_secs(120)), target, true),
        Duration::ZERO
    );
    assert_eq!(startup_settle_remaining(None, target, true), target);
    assert_eq!(
        startup_settle_remaining(None, target, false),
        Duration::ZERO
    );
}

const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

const fn bar(edge: u32, thickness_px: i32) -> Option<NativeBar> {
    Some(NativeBar { edge, thickness_px })
}

#[test]
fn native_bar_is_measured_on_every_edge() {
    let screen = rect(0, 0, 1920, 1080);
    for (window, expected) in [
        (rect(0, 1032, 1920, 1080), bar(ABE_BOTTOM, 48)),
        (rect(0, 0, 1920, 48), bar(ABE_TOP, 48)),
        (rect(0, 0, 62, 1080), bar(ABE_LEFT, 62)),
        (rect(1858, 0, 1920, 1080), bar(ABE_RIGHT, 62)),
        // Floating 6 px above the edge: the gap below it is taken as well.
        (rect(200, 1026, 1720, 1074), bar(ABE_BOTTOM, 54)),
        (rect(0, 0, 0, 0), None),
        (rect(0, 0, 1920, 1080), None),
    ] {
        assert_eq!(native_bar_from_rects(window, screen), expected);
    }
}

#[test]
fn an_auto_hidden_bar_measures_the_same_in_every_phase() {
    let left = rect(-2560, -200, 0, 1240);
    for top in [1192, 1200, 1215, 1238] {
        assert_eq!(
            native_bar_from_rects(rect(-2560, top, 0, top + 48), left),
            bar(ABE_BOTTOM, 48),
            "bar top {top}"
        );
    }
    for x in [-2560, -2590, -2620] {
        assert_eq!(
            native_bar_from_rects(rect(x, -200, x + 62, 1240), left),
            bar(ABE_LEFT, 62),
            "bar left {x}"
        );
    }
}

#[test]
fn a_stale_position_during_a_display_change_keeps_the_real_thickness() {
    // The display grew from 1080 to 1440 lines before Explorer moved its bar.
    assert_eq!(
        native_bar_from_rects(rect(0, 1032, 1920, 1080), rect(0, 0, 2560, 1440)),
        bar(ABE_BOTTOM, 48)
    );
}

#[test]
#[ignore = "requires an interactive desktop with a visible taskbar; read-only"]
fn interactive_native_bar_is_measured_on_its_display() {
    let lease = try_acquire().expect("native taskbar");
    let measured = native_bar_on_monitor(tray_monitor(&lease)).expect("visible taskbar");
    println!("{measured:?}");
    assert!(measured.is_some());
}
