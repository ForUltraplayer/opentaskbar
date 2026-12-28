use super::*;

#[test]
fn failed_appbar_removal_keeps_the_owner_for_a_later_attempt() {
    let registration = AtomicUsize::new(42);
    assert!(!remove_registration(&registration, |hwnd| {
        assert_eq!(hwnd, 42);
        false
    }));
    assert_eq!(registration.load(Ordering::SeqCst), 42);
    assert!(remove_registration(&registration, |hwnd| hwnd == 42));
    assert_eq!(registration.load(Ordering::SeqCst), 0);
    assert!(remove_registration(&registration, |_| unreachable!()));
}

#[test]
fn failed_removal_does_not_overwrite_a_newer_owner() {
    let registration = AtomicUsize::new(42);
    assert!(!remove_registration(&registration, |_| {
        registration.store(73, Ordering::SeqCst);
        false
    }));
    assert_eq!(registration.load(Ordering::SeqCst), 73);
}

#[test]
fn native_taskbar_height_is_normalized_to_logical_dips() {
    assert_eq!(taskbar_height_dips(72, 144), Some(48.0));
    assert_eq!(taskbar_height_dips(48, 96), Some(48.0));
    assert_eq!(taskbar_height_dips(0, 96), None);
    assert_eq!(taskbar_height_dips(48, 0), None);
    // Auto-hidden taskbar edge strip (2 px) and implausibly large measurements are rejected.
    assert_eq!(taskbar_height_dips(2, 96), None);
    assert_eq!(taskbar_height_dips(2, 144), None);
    assert_eq!(taskbar_height_dips(300, 96), None);
}

#[test]
fn replacement_does_not_start_if_recovery_journal_write_fails() {
    let started = std::cell::Cell::new(false);
    let result =
        run_after_recovery_journal(false, || Err("journal unavailable"), || started.set(true));
    assert!(result.is_err());
    assert!(!started.get());
}

#[test]
fn valid_recovery_journal_is_preserved_before_replacement() {
    let started = std::cell::Cell::new(false);
    let result = run_after_recovery_journal(
        true,
        || Err("unexpected journal overwrite"),
        || started.set(true),
    );
    assert!(result.is_ok());
    assert!(started.get());
}

#[test]
fn search_shortcut_waits_for_modifiers_and_skips_chord_when_still_held() {
    let polls = std::cell::Cell::new(0);
    let verified = try_search_chord(
        || {
            poll_search_condition(Duration::from_millis(250), || {
                polls.set(polls.get() + 1);
                polls.get() == 2
            })
        },
        || true,
        || true,
    );
    assert!(verified);
    assert_eq!(polls.get(), 2);
    assert!(!try_search_chord(
        || poll_search_condition(Duration::ZERO, || false),
        || unreachable!("do not inject while modifiers are held"),
        || unreachable!("nothing was injected"),
    ));
}

#[test]
fn search_shortcut_requires_visible_window_to_skip_fallback() {
    assert!(!try_search_chord(
        || true,
        || false,
        || unreachable!("injection failed"),
    ));
    assert!(!try_search_chord(|| true, || true, || false));
    assert!(try_search_chord(|| true, || true, || true));
}

#[test]
fn empty_chord_is_rejected_without_injecting_keys() {
    assert!(!send_chord(&[]));
}

#[test]
fn win_key_is_marked_extended() {
    assert!(is_extended_key(VK_LWIN));
    assert!(is_extended_key(VK_RWIN));
    assert!(!is_extended_key(u16::from(b'S')));
    assert!(!is_extended_key(VK_TAB));
}

#[test]
fn key_input_sets_scan_codes_and_extended_and_keyup_flags() {
    let down = key_input(VK_LWIN, false, true);
    let up = key_input(VK_LWIN, true, true);
    let plain = key_input(u16::from(b'S'), false, false);
    // SAFETY: these INPUT unions were just built by `key_input` with the
    // keyboard variant active, so reading `ki` is well defined.
    unsafe {
        assert_eq!(down.Anonymous.ki.dwFlags, KEYEVENTF_EXTENDEDKEY);
        assert_eq!(
            up.Anonymous.ki.dwFlags,
            KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP
        );
        assert_eq!(down.Anonymous.ki.wVk, VK_LWIN);
        assert_ne!(down.Anonymous.ki.wScan, 0);
        assert_eq!(up.Anonymous.ki.wScan, down.Anonymous.ki.wScan);
        assert_ne!(plain.Anonymous.ki.wScan, 0);
        assert_eq!(plain.Anonymous.ki.dwFlags, 0);
    }
}

#[test]
fn restore_broadcast_is_tagged_and_own_broadcast_is_not() {
    assert_eq!(broadcast_wparam("restore"), 2);
    assert_eq!(broadcast_wparam("RESTORE"), 2);
    assert_eq!(broadcast_wparam("self"), 1);
    assert_eq!(broadcast_wparam(""), 1);
    assert_eq!(SELF_BROADCAST_WPARAM, 1);
    assert_eq!(RESTORE_BROADCAST_WPARAM, 2);
}

#[test]
fn hide_observation_distinguishes_missing_hidden_and_visible_trays() {
    use session::HideObservation;
    assert_eq!(
        classify_hide_observation(false, false, false),
        HideObservation::MissingTaskbar
    );
    assert_eq!(
        classify_hide_observation(true, false, false),
        HideObservation::AlreadyHidden
    );
    assert_eq!(
        classify_hide_observation(true, true, true),
        HideObservation::HidVisible
    );
    assert_eq!(
        classify_hide_observation(true, true, false),
        HideObservation::StillVisible
    );
}

// Policy test: guards the stale-reservation healing invariant in `update_appbar_height`
// because the live AppBar commit requires an interactive Explorer shell.
#[test]
fn appbar_height_update_heals_stale_reservations() {
    let src = include_str!("../../src/taskbar.rs");
    let start = src
        .find("pub fn update_appbar_height(")
        .expect("update_appbar_height function");
    let end = src
        .find("pub fn new_desktop()")
        .expect("next function boundary");
    let body = &src[start..end];
    assert!(
        body.contains("clear_appbar_registration()"),
        "auto-hide must zero a stale bottom reservation"
    );
    assert!(
        body.contains("commit_bottom_appbar("),
        "the rectangle must be reasserted even when Explorer's state already matches"
    );
    assert!(
        !body.contains("if get_taskbar_state() !="),
        "state match must not skip reservation healing"
    );

    let commit_start = src
        .find("fn commit_bottom_appbar(")
        .expect("commit_bottom_appbar helper");
    let commit_end = src
        .find("pub fn register_bottom_appbar(")
        .expect("public registration wrapper");
    let commit = &src[commit_start..commit_end];
    let compact: String = commit.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(
        !compact.contains("REGISTERED_APPBAR.load(Ordering::SeqCst)==dock_hwnd{return;"),
        "an already-registered HWND must still get a fresh SETPOS"
    );
}

// Policy test: guards the teardown-before-restore ordering in `finish_replacement`.
#[test]
fn end_replacement_order_tears_down_session_before_restore() {
    let src = include_str!("../../src/taskbar.rs");
    let finish_start = src
        .find("fn finish_replacement(wait_for_workers: bool, final_shutdown: bool)")
        .expect("shared replacement finalizer");
    let finish_end = src[finish_start..]
        .find("pub fn end_replacement()")
        .map_or(src.len(), |offset| finish_start + offset);
    let body = &src[finish_start..finish_end];
    let teardown = body
        .find("session::end_replacement_session()")
        .expect("blocking session teardown call");
    let abort = body
        .find("session::abort_replacement_session()")
        .expect("non-blocking session abort call");
    let guard = body
        .find("END_REPLACEMENT_DONE.swap(true")
        .expect("idempotent guard");
    let restore = body
        .find("restore_from_journal()")
        .expect("restore_from_journal call");
    let clean = body
        .find("watchdog::notify_clean_exit()")
        .expect("notify_clean_exit call");
    assert!(teardown < guard);
    assert!(abort < guard);
    assert!(guard < restore);
    assert!(restore < clean);
    let src_compact: String = src.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(src_compact.contains("pubfnend_replacement(){finish_replacement(true,true);}"));
    assert!(
        src_compact.contains("pub(crate)fnabort_replacement(){finish_replacement(false,false);}")
    );
}

#[test]
fn restore_settle_needs_two_consecutive_observations_of_the_saved_state() {
    use std::time::{Duration, Instant};

    let settles = |saved: u32, states: [Option<u32>; 3]| {
        let mut states = states.into_iter();
        session::verify_settled(
            session::RESTORE_SETTLE_ATTEMPTS,
            Duration::ZERO,
            Instant::now() + Duration::from_secs(5),
            || Some(appbar::state_verified(saved, states.next().unwrap())),
        )
    };
    // The tray and its children can still be visible after auto-hide returns.
    assert!(!settles(2, [Some(2), Some(3), Some(2)]));
    assert!(!settles(2, [Some(0); 3]));
    assert!(!settles(0, [Some(0), None, Some(0)]));
    assert!(settles(0, [None, Some(0), Some(0)]));
    assert!(settles(3, [Some(2), Some(3), Some(0x83)]));
}

#[test]
fn restore_keeps_the_journal_until_the_reveal_free_settle_check() {
    let src = include_str!("../../src/taskbar.rs");
    let start = src
        .find("pub(crate) fn restore_from_journal_owned(")
        .expect("restore entry point");
    let end = src[start..]
        .find("fn broadcast_taskbar_created(")
        .map_or(src.len(), |offset| start + offset);
    let body = &src[start..end];
    let settle = body.find("let settle_started").expect("settle gate");
    let unstable = body
        .find("\"Restore/Unstable\"")
        .expect("unstable diagnostic");
    let clear = body.find("journal::clear()").expect("journal clear");
    let authorize = body
        .find("LAST_RESTORE_VERIFIED.store(true")
        .expect("clean/final exit authorization");
    assert!(settle < unstable);
    assert!(
        unstable < clear,
        "ambiguity must return before the journal is cleared"
    );
    assert!(
        unstable < authorize,
        "ambiguity must not authorize the watchdog clean/final exit"
    );
    assert!(
        body[unstable..clear].contains("return;"),
        "the ambiguity branch must return before the journal is cleared"
    );

    // The settle gate re-observes without revealing and re-checks presented state.
    let settle_end = body.find("if !settled").expect("settle failure branch");
    let gate = &body[settle..settle_end];
    assert!(gate.contains("primary_content(&lease, 0)"));
    assert!(!gate.contains("primary_content(&lease, content)"));
    assert!(gate.contains("tray_is_presented(&lease)"));
    assert!(gate.contains("content_is_restored(content, Some(bits))"));
    assert!(
        gate.contains("session::secondary_trays_presented()"),
        "every clean sample must still account for secondary taskbars"
    );
    assert!(
        gate.contains("appbar::try_get_state(") && gate.contains("appbar::state_verified("),
        "a clean sample must still observe the requested AppBar state"
    );
    assert!(!gate.contains("set_taskbar_state("));
    assert!(
        !gate.contains("ShowWindow") && !gate.contains("SetWindowPos"),
        "the settle gate must only observe, never reveal"
    );
    // The commit policy itself is table-tested in session_tests; the restore
    // path must consume it instead of open-coding journal/exit decisions.
    assert!(body.contains("restore_commit("));
    assert!(body.contains("verified && settled"));
}

#[test]
fn restore_repeats_a_removal_the_shell_did_not_take() {
    // Regression: one failed probe before the first round left the dock's strip
    // reserved, because the bounded restore rounds never asked again.
    let src = include_str!("../../src/taskbar.rs");
    let start = src
        .find("pub(crate) fn restore_from_journal_owned(")
        .expect("restore entry point");
    let body = &src[start..];
    let rounds = body
        .find("session::verify_restored_content_with(")
        .expect("bounded restore rounds");
    let retry = body
        .find("appbar_removed = appbar_removed || unregister_appbar();")
        .expect("removal retry");
    let gate = body
        .find("let ok = appbar_removed")
        .expect("removal gates the verified restore");
    assert!(rounds < retry && retry < gate);
}

#[test]
fn intermediate_teardown_keeps_shell_hooks_for_next_begin() {
    // Regression: an intermediate end (height-0 transition or a failed
    // begin/apply rollback) uninstalled the WinEvent watcher and
    // `begin_replacement` never reinstalled it, so Explorer-restart
    // reconcile was lost for the rest of the process lifetime. Only the
    // real-shutdown path may uninstall the hooks.
    let src = include_str!("../../src/taskbar.rs");
    assert!(
        src.contains("fn teardown_replacement() {\n    finish_replacement(true, false);"),
        "intermediate teardown must not be the final-shutdown path"
    );
    let finish_start = src
        .find("fn finish_replacement(wait_for_workers: bool, final_shutdown: bool)")
        .expect("shared replacement finalizer");
    let finish_end = src[finish_start..]
        .find("pub fn end_replacement()")
        .map_or(src.len(), |offset| finish_start + offset);
    let body = &src[finish_start..finish_end];
    let shutdown = body
        .find("session::shutdown_shell_hooks()")
        .expect("hook shutdown call");
    let guard = body
        .find("END_REPLACEMENT_DONE.swap(true")
        .expect("idempotent guard");
    assert!(
        body.contains("if final_shutdown {"),
        "hook uninstall must stay behind the real-shutdown flag"
    );
    assert!(
        body.find("session::end_replacement_session()")
            .expect("session teardown")
            < shutdown
    );
    assert!(shutdown < guard);
    // Intermediate internal callers route through teardown, not the
    // final-shutdown entry point.
    let begin_start = src
        .find("pub fn begin_replacement(")
        .expect("begin_replacement");
    let begin_end = src[begin_start..]
        .find("fn restore_from_journal")
        .map_or(src.len(), |offset| begin_start + offset);
    let begin_body = &src[begin_start..begin_end];
    assert!(begin_body.contains("teardown_replacement();"));
    assert!(
        begin_body.contains("if !session::ensure_shell_hooks_installed()"),
        "a failed hook install must be observed and logged by begin_replacement, not discarded"
    );
    assert!(
        !begin_body.contains("let _ = session::ensure_shell_hooks_installed()"),
        "the ensure result must not be silently dropped"
    );
    assert!(!begin_body.contains("\n        end_replacement();"));
}

#[test]
fn failed_appbar_remove_keeps_tracking_so_recommit_skips_abm_new() {
    // Regression (live incident): one stray TaskbarCreated reconcile zeroed
    // the reserved strip, its ABM_REMOVE did not land, and every later
    // ABM_NEW then failed against Explorer's stale registration, the
    // degraded loop exhausted its budget with the work area stranded at
    // zero thickness until the dock restarted. The commit path must fall
    // through ABM_NEW failure to QUERYPOS/SETPOS and re-track on success,
    // and clearing must restore tracking when REMOVE fails.
    let src = include_str!("../../src/taskbar.rs");
    let commit_start = src
        .find("fn commit_bottom_appbar(")
        .expect("bottom appbar commit path");
    let commit_end = src[commit_start..]
        .find("pub fn register_bottom_appbar(")
        .map_or(src.len(), |offset| commit_start + offset);
    let commit_body = &src[commit_start..commit_end];
    assert!(
        commit_body.contains("appbar::send(appbar::ABM_NEW"),
        "commit path must attempt ABM_NEW"
    );
    assert!(
        !commit_body.contains("ABM_NEW, &mut abd, \"Register\") == 0"),
        "ABM_NEW failure must fall through to QUERYPOS/SETPOS, not abort the commit"
    );
    let setpos = commit_body
        .find("Register/SETPOS")
        .expect("commit path must SETPOS the strip");
    let retrack = commit_body[setpos..]
        .find("REGISTERED_APPBAR.store(dock_hwnd")
        .expect("successful SETPOS must re-track the dock HWND");
    assert!(retrack > 0);

    let clear_start = src
        .find("pub fn clear_appbar_registration()")
        .expect("clear registration path");
    let clear_end = src[clear_start..]
        .find("/// Pure classification")
        .map_or(src.len(), |offset| clear_start + offset);
    let clear_body = &src[clear_start..clear_end];
    let remove = clear_body
        .find("ClearRegistration/REMOVE")
        .expect("clear path must ABM_REMOVE");
    let restore = clear_body[remove..]
        .find("REGISTERED_APPBAR.compare_exchange(0, hwnd")
        .expect("failed ABM_REMOVE must restore tracking without overwriting a newer registration");
    assert!(restore > 0);
}

#[test]
fn a_session_baseline_beats_the_dock_own_auto_hide() {
    // The dock's ABS_AUTOHIDE (1) seen on a visible tray must not replace the
    // normal taskbar (0) this session recorded when it started.
    assert_eq!(restore_target(Some(0), Some(1), Some(1), true), Some(0));
    assert_eq!(restore_target(Some(3), Some(0), None, false), Some(3));
    assert_eq!(restore_target(None, Some(1), None, true), Some(1));
    assert_eq!(restore_target(None, Some(1), Some(0), true), Some(0));
    assert_eq!(restore_target(None, Some(1), Some(0), false), Some(1));
    // The next process must undo the auto-hide its predecessor left behind.
    assert_eq!(restore_target(None, Some(0), Some(1), true), Some(0));
    assert_eq!(restore_target(None, None, None, true), None);
}

#[test]
fn notifications_chord_falls_back_to_win_a_on_windows_10() {
    assert_eq!(notifications_chord(true), [VK_LWIN, u16::from(b'N')]);
    assert_eq!(notifications_chord(false), [VK_LWIN, u16::from(b'A')]);
}

#[test]
fn verified_final_shutdown_skips_redundant_restores_while_journal_stays_for_watchdog() {
    // First call always runs regardless of journal state.
    assert!(!should_skip_redundant_finish(
        false,
        FinishKind::FinalShutdown,
        false,
        true
    ));
    assert!(!should_skip_redundant_finish(
        false,
        FinishKind::Intermediate,
        false,
        true
    ));

    // Once final shutdown has verified the restore, later shutdown calls must
    // skip even though `taskbar-state.txt` intentionally stays for the watchdog.
    assert!(should_skip_redundant_finish(
        true,
        FinishKind::FinalShutdown,
        true,
        true
    ));
    assert!(should_skip_redundant_finish(
        true,
        FinishKind::FinalShutdown,
        true,
        false
    ));

    // If an intermediate teardown or first shutdown attempt left the journal
    // pending without verification, final shutdown still gets a fresh retry.
    assert!(!should_skip_redundant_finish(
        true,
        FinishKind::FinalShutdown,
        false,
        true
    ));

    // Non-final duplicate calls or shutdowns with no pending journal stay skipped.
    assert!(should_skip_redundant_finish(
        true,
        FinishKind::Intermediate,
        false,
        true
    ));
    assert!(should_skip_redundant_finish(
        true,
        FinishKind::FinalShutdown,
        false,
        false
    ));
}

#[test]
fn shutdown_marker_clears_after_verified_final_shutdown_even_with_watchdog_journal() {
    // Verified final shutdown clears `shutdown-in-progress.txt` even while
    // `taskbar-state.txt` remains on disk for the watchdog's post-exit check.
    assert!(should_clear_shutdown_marker(true, true));
    // Clean shutdown when no journal is pending (e.g. replacement disabled).
    assert!(should_clear_shutdown_marker(false, false));
    assert!(should_clear_shutdown_marker(false, true));
    // Unverified shutdown with a pending recovery journal keeps the marker.
    assert!(!should_clear_shutdown_marker(true, false));
}
