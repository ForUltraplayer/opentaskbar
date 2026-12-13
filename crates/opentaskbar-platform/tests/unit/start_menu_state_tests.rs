#![allow(clippy::unchecked_time_subtraction)]
use super::*;
use std::time::Duration;

#[test]
fn press_grace_covers_dismissal_window_only() {
    let press = Instant::now();
    assert!(was_open_at_press_impl(true, false, None, press));
    assert!(was_open_at_press_impl(false, true, None, press));
    assert!(!was_open_at_press_impl(false, false, None, press));
    assert!(within_grace(press + Duration::from_millis(60), press));
    assert!(within_grace(press + Duration::from_millis(150), press));
    assert!(!within_grace(press + Duration::from_millis(151), press));
    assert!(within_grace(press - Duration::from_millis(60), press));
    assert!(!within_grace(press - Duration::from_millis(61), press));
    assert_eq!(
        closed_delta_ms(press + Duration::from_millis(10), press),
        10
    );
    assert_eq!(
        closed_delta_ms(press - Duration::from_millis(10), press),
        -10
    );
}

#[test]
fn press_gesture_uses_note_time_only_while_fresh() {
    let down = Instant::now();
    let up = down + Duration::from_millis(120);
    assert_eq!(resolve_press_at(Some(down), up), down);
    assert_eq!(resolve_press_at(Some(down), down + PRESS_GESTURE_MAX), down);
    let stale_now = down + PRESS_GESTURE_MAX + Duration::from_millis(1);
    assert_eq!(resolve_press_at(Some(down), stale_now), stale_now);
    assert_eq!(resolve_press_at(None, up), up);
    // A press recorded after the queried instant cannot belong to it.
    assert_eq!(resolve_press_at(Some(up), down), down);
}

#[test]
fn start_host_exe_matching_is_path_based() {
    assert_eq!(
        host_kind_from_exe(
            r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"
        ),
        HostKind::StartExperience
    );
    assert_eq!(
        host_kind_from_exe(
            r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe"
        ),
        HostKind::ShellExperience
    );
    assert_eq!(
        host_kind_from_exe(r"C:\Temp\STARTMENUEXPERIENCEHOST.EXE"),
        HostKind::StartExperience
    );
    assert_eq!(
        host_kind_from_exe(r"C:\Temp\evilstartmenuexperiencehost.exe"),
        HostKind::None
    );
    assert_eq!(host_kind_from_exe(r"C:\Temp\notepad.exe"), HostKind::None);
    assert_eq!(host_kind_from_exe("notepad.exe"), HostKind::None);
    assert_eq!(exe_file_name(r"C:\a\b\App.exe"), "App.exe");
}

#[test]
fn cloak_state_machine_is_authoritative_and_stamps_every_close() {
    let now = Instant::now();

    // UNCLOAKED accepts a tiny rect and clears any pending grace.
    let (open, closed_at) = opened_state();
    assert!(open);
    assert_eq!(closed_at, None);

    // CLOAKED without another visible window closes and always stamps.
    let (open, closed_at) = cloak_transition(now, false);
    assert!(!open);
    assert_eq!(closed_at, Some(now));
    assert_eq!(
        closed_state(now + Duration::from_millis(20)).1,
        Some(now + Duration::from_millis(20))
    );
    assert!(was_open_at_press_impl(false, false, closed_at, now));

    // A repeated cloak on an already closed state must refresh the stamp.
    let refreshed = now + Duration::from_millis(40);
    let (open, closed_at) = cloak_transition(refreshed, false);
    assert!(!open);
    assert_eq!(closed_at, Some(refreshed));

    // A second visible Start window on the same PID keeps the menu open.
    let (open, closed_at) = cloak_transition(refreshed + Duration::from_millis(5), true);
    assert!(open);
    assert_eq!(closed_at, None);
    assert!(!was_open_at_press_impl(false, false, closed_at, refreshed));
}

#[test]
fn cloak_clears_shell_anchor_only_on_genuine_close() {
    use std::cell::Cell;
    let now = Instant::now();
    let shell_cleanups = Cell::new(0);

    let (open, closed_at) = cloak_transition_with(now, false, || {
        shell_cleanups.set(shell_cleanups.get() + 1);
    });
    assert!(!open);
    assert_eq!(closed_at, Some(now));
    assert_eq!(
        shell_cleanups.get(),
        1,
        "real cloak must clear shell anchor"
    );

    // A second visible Start window keeps the flyout open and anchored.
    let (open, closed_at) = cloak_transition_with(now, true, || {
        shell_cleanups.set(shell_cleanups.get() + 1);
    });
    assert!(open);
    assert_eq!(closed_at, None);
    assert_eq!(
        shell_cleanups.get(),
        1,
        "no anchor clear while Start is still visible"
    );
}

#[test]
fn foreground_change_does_not_stamp_close_grace() {
    let cloak_at = Instant::now();
    let (_, cloak_stamp) = cloak_transition(cloak_at, false);
    let press = cloak_at + Duration::from_millis(40);

    // Losing foreground preserves the real cloak stamp: the press still
    // belongs to the dismissal instead of a freshly faked close.
    let (open, closed_at) = foreground_closed_state(cloak_stamp);
    assert!(!open);
    assert_eq!(closed_at, Some(cloak_at));
    assert!(was_open_at_press_impl(false, false, closed_at, press));

    // Without a real cloak there is no grace window at all.
    let (open, closed_at) = foreground_closed_state(None);
    assert!(!open);
    assert_eq!(closed_at, None);
    assert!(!was_open_at_press_impl(false, false, closed_at, press));
}

#[test]
fn reset_clears_cached_start_window() {
    let now = Instant::now();
    let mut inner = Inner {
        is_open: true,
        closed_at: Some(now),
        pressed_at: Some(now),
        start_window: 0x1234,
        closed_windows: DismissedWindows([0x1234, 0, 0, 0]),
    };
    reset_inner(&mut inner);
    assert!(!inner.is_open);
    assert_eq!(inner.closed_at, None);
    assert_eq!(inner.pressed_at, None);
    assert_eq!(inner.start_window, 0);
    assert_eq!(inner.closed_windows, DismissedWindows::NONE);
}

#[test]
fn shell_overlay_host_exe_validation_rejects_arbitrary_uwp_apps() {
    assert!(is_shell_overlay_host_exe(
        r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"
    ));
    assert!(is_shell_overlay_host_exe(
        r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe"
    ));
    assert!(!is_shell_overlay_host_exe(
        r"C:\Windows\SystemApps\Microsoft.WindowsCalculator_8wekyb3d8bbwe\Calculator.exe"
    ));
    assert!(!is_shell_overlay_host_exe(r"C:\Temp\notepad.exe"));
    assert_eq!(host_kind_for_pid(0), HostKind::None);
}

#[test]
fn host_cache_expires_after_two_seconds() {
    use std::cell::Cell;
    assert_eq!(HOST_CACHE_TTL, Duration::from_secs(2));
    let pid = 4_000_000_123u32; // test-only PID, never a real host process
    let base = Instant::now();
    let calls = Cell::new(0);
    let exe = r"C:\Windows\SystemApps\StartMenuExperienceHost.exe".to_owned();

    assert_eq!(
        cached_host_kind_with(pid, base, |_| {
            calls.set(calls.get() + 1);
            Some(exe.clone())
        }),
        HostKind::StartExperience
    );
    assert_eq!(calls.get(), 1);

    // Still fresh: no OpenProcess / QueryFullProcessImageNameW on the hook.
    assert_eq!(
        cached_host_kind_with(pid, base + Duration::from_millis(1999), |_| {
            calls.set(calls.get() + 1);
            None
        }),
        HostKind::StartExperience
    );
    assert_eq!(calls.get(), 1);

    // Expired: one fresh lookup, and the failure is cached as None too.
    let expired = base + HOST_CACHE_TTL;
    assert_eq!(
        cached_host_kind_with(pid, expired, |_| {
            calls.set(calls.get() + 1);
            None
        }),
        HostKind::None
    );
    assert_eq!(calls.get(), 2);
    assert_eq!(
        cached_host_kind_with(pid, expired + Duration::from_millis(1), |_| {
            calls.set(calls.get() + 1);
            Some(exe)
        }),
        HostKind::None
    );
    assert_eq!(calls.get(), 2);
    let _ = HOST_CACHE.lock().map(|mut cache| cache.remove(&pid));
}

#[test]
fn cloaked_live_window_counts_as_open_until_dismissed() {
    let hwnd = 0x42usize;
    let none = DismissedWindows::NONE;
    let mut this_one = DismissedWindows::NONE;
    this_one.insert(hwnd);
    // On-screen Start counts in both the strict hook and the live query.
    assert!(window_counts_as_open(
        hwnd, none, true, true, false, false, true
    ));
    assert!(window_counts_as_open(
        hwnd, none, true, true, false, true, true
    ));
    // Cloaked but alive: only the live query counts it (Alt+Tab).
    assert!(!window_counts_as_open(
        hwnd, none, true, true, true, false, true
    ));
    assert!(window_counts_as_open(
        hwnd, none, true, true, true, true, true
    ));
    // A real CLOAKED dismissal excludes that same handle from live checks.
    assert!(!window_counts_as_open(
        hwnd, this_one, true, true, true, true, true
    ));
    // Dead / hidden / unrelated-process windows never count.
    assert!(!window_counts_as_open(
        hwnd, none, false, true, true, true, true
    ));
    assert!(!window_counts_as_open(
        hwnd, none, true, false, true, true, true
    ));
    assert!(!window_counts_as_open(
        hwnd, none, true, true, true, true, false
    ));
    assert!(!window_counts_as_open(
        0, none, true, true, true, true, true
    ));
}

#[test]
fn dock_activation_refresh_preserves_the_close_grace() {
    let cloak_at = Instant::now();
    let stamp = Some(cloak_at);
    // A still-open Start keeps the cached flag; no grace stamp is created.
    assert_eq!(refresh_without_enumeration(true, None), (true, None));
    // Losing Start without a cloak clears the flag but keeps the real stamp.
    let (open, closed_at) = refresh_without_enumeration(false, stamp);
    assert!(!open);
    assert_eq!(closed_at, stamp);
    assert!(was_open_at_press_impl(
        false,
        false,
        closed_at,
        cloak_at + Duration::from_millis(20)
    ));
}

#[test]
fn was_open_at_press_public_api_stays_available_for_ws8() {
    let now = Instant::now();
    // Must remain callable from the dock without a live-query parameter.
    let _ = was_open_at_press(now);
    assert!(was_open_at_press_with(true, now));
    assert!(!was_open_at_press_with(false, now));
}

#[test]
fn opened_notifications_are_coalesced_for_the_entire_session() {
    let mut last = None;
    assert!(should_notify_opened(&mut last, 0x1001));
    // Foreground and uncloak can arrive in either order, even far apart.
    assert!(!should_notify_opened(&mut last, 0x1001));
    // A distinct Start window must still be eligible.
    assert!(should_notify_opened(&mut last, 0x2002));
    assert!(!should_notify_opened(&mut last, 0x2002));
    // A genuine dismissal clears the session before reopening the same HWND.
    last = None;
    assert!(should_notify_opened(&mut last, 0x2002));
}

#[test]
fn stale_press_origin_is_not_reused_for_a_keyboard_open() {
    let now = Instant::now();
    assert!(!press_origin_is_fresh(None, now));
    assert!(press_origin_is_fresh(Some(now), now));
    assert!(press_origin_is_fresh(Some(now), now + PRESS_GESTURE_MAX));
    assert!(!press_origin_is_fresh(
        Some(now),
        now + PRESS_GESTURE_MAX + Duration::from_millis(1)
    ));
}

#[test]
fn search_hosts_are_classified_separately_from_start_hosts() {
    for exe in [
        r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe",
        r"C:\Windows\SystemApps\Microsoft.Windows.Search_cw5n1h2txyewy\SearchApp.exe",
        r"C:\Windows\SystemApps\Microsoft.Windows.Cortana_cw5n1h2txyewy\SearchUI.exe",
    ] {
        assert_eq!(host_kind_from_exe(exe), HostKind::SearchHost);
        assert!(!is_shell_overlay_host_exe(exe));
        assert!(!is_start_host_exe(exe));
    }
}

static GLOBAL_START_STATE_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn mark_closed_window_clears_open_state_and_excludes_cloaked_handle() {
    let _guard = GLOBAL_START_STATE_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reset();
    let hwnd = 0x00b5_05deusize;
    if let Ok(mut state) = STATE.lock() {
        state.is_open = true;
        state.start_window = hwnd;
        state.closed_windows = DismissedWindows::NONE;
    }
    assert!(is_open());

    mark_closed_window(hwnd);

    assert!(!is_open());
    let (closed_windows, has_closed_at) = STATE
        .lock()
        .map(|s| (s.closed_windows, s.closed_at.is_some()))
        .unwrap_or((DismissedWindows::NONE, false));
    assert!(closed_windows.contains(hwnd));
    assert!(has_closed_at);
    // A dismissed cloaked handle must no longer count as open.
    assert!(!window_counts_as_open(
        hwnd,
        closed_windows,
        true,
        true,
        true,
        true,
        true
    ));
    reset();
}

#[test]
fn auxiliary_empty_rect_window_does_not_replace_real_start_window_while_open() {
    // While Start is open with a real non-empty window, an auxiliary 0x0 window
    // must not overwrite the cached handle.
    assert!(!should_replace_start_window(true, true, false));
    // A fresh open or a real window replacing an earlier auxiliary window is allowed.
    assert!(should_replace_start_window(false, true, false));
    assert!(should_replace_start_window(true, false, true));
    assert!(should_replace_start_window(true, true, true));
    assert!(should_replace_start_window(true, false, false));
}

#[test]
fn state_change_notifications_are_edge_triggered_and_handle_aware() {
    // Genuine open and close transitions always notify.
    assert!(should_notify_state_changed(false, true, 0, 0x1001));
    assert!(should_notify_state_changed(true, false, 0x1001, 0));
    // Repeated closed events (spurious auxiliary cloaks) must NOT notify.
    assert!(!should_notify_state_changed(false, false, 0, 0));
    assert!(!should_notify_state_changed(false, false, 0x1001, 0));
    // Repeated open on the same HWND is deduplicated.
    assert!(!should_notify_state_changed(true, true, 0x1001, 0x1001));
    // A distinct non-zero Start HWND replacing an auxiliary window notifies.
    assert!(should_notify_state_changed(true, true, 0x1001, 0x2002));
    // Zero next HWND while staying open does not spuriously notify.
    assert!(!should_notify_state_changed(true, true, 0x1001, 0));
}

#[test]
fn win_key_reveal_is_suppressed_briefly_after_cloak_close() {
    let closed = Instant::now();
    assert!(!closed_within(None, closed, WIN_KEY_CLOSE_SUPPRESS_MS));
    assert!(closed_within(
        Some(closed),
        closed,
        WIN_KEY_CLOSE_SUPPRESS_MS
    ));
    assert!(closed_within(
        Some(closed),
        closed + Duration::from_millis(100),
        WIN_KEY_CLOSE_SUPPRESS_MS
    ));
    assert!(closed_within(
        Some(closed),
        closed + Duration::from_millis(WIN_KEY_CLOSE_SUPPRESS_MS - 1),
        WIN_KEY_CLOSE_SUPPRESS_MS
    ));
    assert!(!closed_within(
        Some(closed),
        closed + Duration::from_millis(WIN_KEY_CLOSE_SUPPRESS_MS),
        WIN_KEY_CLOSE_SUPPRESS_MS
    ));
    assert!(!closed_within(
        Some(closed),
        closed + Duration::from_millis(500),
        WIN_KEY_CLOSE_SUPPRESS_MS
    ));
}

#[test]
fn state_change_callback_swallows_panics_across_winevent_boundary() {
    let _guard = GLOBAL_START_STATE_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    fn panicking_subscriber(_open: bool, _hwnd: usize) {
        panic!("simulated subscriber panic");
    }

    on_state_changed(panicking_subscriber);
    notify_state_changed(true, 0x1234);
    if let Ok(mut slot) = ON_STATE_CHANGED.lock() {
        *slot = None;
    }
}

#[test]
fn every_window_cloaked_by_one_close_stays_dismissed() {
    // Windows 11 cloaks three Start windows per close; an earlier one must not
    // read as "open" once a later one is recorded, or the next click is lost.
    let windows = [0x1027e_usize, 0x10280, 0x304b8];
    let mut dismissed = DismissedWindows::NONE;
    for hwnd in windows {
        dismissed.insert(hwnd);
    }
    for hwnd in windows {
        assert!(dismissed.contains(hwnd));
        assert!(!window_counts_as_open(
            hwnd, dismissed, true, true, true, true, true
        ));
    }
    assert!(window_counts_as_open(
        0x999, dismissed, true, true, true, true, true
    ));
    assert!(!dismissed.contains(0));
}

#[test]
fn dismissed_windows_are_bounded_and_deduplicated() {
    let mut dismissed = DismissedWindows::NONE;
    dismissed.insert(1);
    dismissed.insert(1);
    dismissed.insert(0);
    assert_eq!(dismissed, DismissedWindows([1, 0, 0, 0]));
    for hwnd in 2..=5 {
        dismissed.insert(hwnd);
    }
    // The oldest handle makes room for the newest.
    assert!(!dismissed.contains(1));
    assert!((2..=5).all(|hwnd| dismissed.contains(hwnd)));
}
