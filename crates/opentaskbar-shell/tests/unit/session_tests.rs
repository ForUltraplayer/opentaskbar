use super::*;

/// The runtime config/identity cache is process-wide; tests that touch it
/// must not overlap with the shell-hook callback test.
static TEST_SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    TEST_SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn final_shutdown_rejects_a_late_dock_rebuild() {
    let _serial = serial();
    assert!(configure_replacement(0x1234, false, 64));
    let token = replacement_generation();
    begin_shutdown();
    assert!(!session_token_still_current(token));
    assert!(!configure_replacement(0x5678, false, 64));
    stop_replacement_session(false);
    // Other tests share the process-wide runtime; production never clears this flag.
    runtime().shutting_down = false;
}

#[test]
fn only_the_last_stale_writer_owns_the_restore() {
    let mut state = RuntimeState::new();
    state.generation = 2;
    state.shell_operations = 2;
    assert!(!state.finish_shell_operation(1, false));
    assert!(!state.restoring);
    assert!(state.finish_shell_operation(1, false));
    assert_eq!(state.shell_operations, 0);
    assert!(state.restoring);

    state.restoring = false;
    state.shell_operations = 1;
    assert!(!state.finish_shell_operation(2, true));
    assert!(!state.restoring);

    state.restoring = true;
    state.shell_operations = 1;
    assert!(!state.finish_shell_operation(1, false));
    assert!(
        state.restore_pending,
        "the active restore must retry after the last writer"
    );
}

#[test]
fn degraded_budget_covers_45_attempts_then_exhausts() {
    for attempt in 1..=45 {
        let decision = evaluate_degraded_reconcile_retry(attempt);
        assert!(decision.should_retry, "attempt {attempt}");
        assert!(!decision.exhausted);
    }
    let exhausted = evaluate_degraded_reconcile_retry(46);
    assert!(!exhausted.should_retry);
    assert!(exhausted.exhausted);
    assert_eq!(evaluate_degraded_reconcile_retry(1).delay_ms, 500);
    assert_eq!(evaluate_degraded_reconcile_retry(11).delay_ms, 1000);
    assert_eq!(evaluate_degraded_reconcile_retry(26).delay_ms, 2000);
}

#[test]
fn hide_retry_requires_consecutive_clean_passes() {
    let first = evaluate_hide_retry_step(HideObservation::AlreadyHidden, 1, 0, false);
    assert!(!first.stop_timer);
    assert_eq!(first.next_consecutive_clean, 1);
    let second = evaluate_hide_retry_step(HideObservation::AlreadyHidden, 2, 1, false);
    assert!(second.stop_timer && second.settled);

    let startup = evaluate_hide_retry_step(HideObservation::AlreadyHidden, 1, 8, true);
    assert!(!startup.stop_timer);
    let startup = evaluate_hide_retry_step(HideObservation::AlreadyHidden, 2, 9, true);
    assert!(startup.stop_timer && startup.settled);

    let reset = evaluate_hide_retry_step(HideObservation::StillVisible, 3, 9, true);
    assert_eq!(reset.next_consecutive_clean, 0);
    assert!(!reset.settled);

    let missing = evaluate_hide_retry_step(HideObservation::MissingTaskbar, 1, 0, false);
    assert!(missing.needs_degraded_reconcile && missing.stop_timer);
}

#[test]
fn side_reservation_pins_the_requested_edge() {
    assert_eq!(
        compute_side_reservation(1, 1920, 72),
        SideReservation {
            edge: 1,
            coordinate: 0,
            width: 72,
        }
    );
    assert_eq!(compute_side_reservation(2, 1920, 72).coordinate, 1848);
    assert_eq!(
        compute_side_reservation(2, 1920, 0),
        SideReservation::default()
    );
}

#[test]
fn appbar_registration_requires_verified_native_state() {
    assert!(may_register_appbar(false, true, 1, 48));
    assert!(!may_register_appbar(false, false, 1, 48));
    assert!(!may_register_appbar(true, true, 1, 48));
    assert!(!may_register_appbar(false, true, 0, 48));
    assert!(!may_register_appbar(false, true, 1, 0));
}

#[test]
fn taskbar_re_registration_detects_replaced_window_or_pid() {
    assert!(should_re_register_taskbar(false, 0, 0, 1, 2));
    assert!(!should_re_register_taskbar(true, 1, 2, 1, 2));
    assert!(should_re_register_taskbar(true, 1, 2, 1, 3));
    assert!(!should_re_register_taskbar(true, 0, 2, 1, 3));
}

static CALLBACK_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn counting_callback() {
    CALLBACK_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

fn panicking_callback() {
    panic!("shell callback must never unwind across the WinEvent boundary");
}

#[test]
fn shell_hook_install_failure_keeps_the_flag_false_and_retryable() {
    let _serial = serial();
    FORCE_HOOK_FAILURE.store(true, Ordering::SeqCst);
    assert!(!install_win_event_hook());
    assert!(
        !are_shell_hooks_installed(),
        "a failed SetWinEventHook must not be reported as installed"
    );
    FORCE_HOOK_FAILURE.store(false, Ordering::SeqCst);
}

#[test]
fn shell_hook_install_retry_is_bounded_with_backoff() {
    // Pure budget: two backoff delays, then exhausted, never an open loop.
    assert_eq!(SHELL_HOOK_INSTALL_MAX_ATTEMPTS, 3);
    assert_eq!(shell_hook_install_retry_delay_ms(1), Some(50));
    assert_eq!(shell_hook_install_retry_delay_ms(2), Some(150));
    assert_eq!(shell_hook_install_retry_delay_ms(3), None);
    assert_eq!(shell_hook_install_retry_delay_ms(4), None);
    assert_eq!(shell_hook_install_retry_delay_ms(u32::MAX), None);
}

#[test]
fn ensure_shell_hooks_installed_retries_boundedly_and_stays_retryable_on_failure() {
    let _serial = serial();
    // Native-Tray / runtime state is not touched by a failed install.
    FORCE_HOOK_FAILURE.store(true, Ordering::SeqCst);
    assert!(!ensure_shell_hooks_installed());
    assert!(
        !are_shell_hooks_installed(),
        "a failed install must not be reported as installed"
    );
    assert!(
        !HOOK_INSTALL_PENDING.load(Ordering::SeqCst),
        "a spent retry budget must leave the next begin_replacement free to retry"
    );
    FORCE_HOOK_FAILURE.store(false, Ordering::SeqCst);
}

#[test]
fn shutdown_joins_the_shell_event_pump() {
    let _serial = serial();
    // Leave no pump from an earlier test.
    shutdown_shell_hooks();
    // The pump exits right after start, so shutdown's bounded wait observes a
    // finished thread and must join it instead of leaving the handle behind.
    FORCE_HOOK_FAILURE.store(true, Ordering::SeqCst);
    assert!(spawn_shell_hook_thread_once());
    shutdown_shell_hooks();
    FORCE_HOOK_FAILURE.store(false, Ordering::SeqCst);
    assert!(!SHELL_HOOK_RUNNING.load(Ordering::Acquire));
    assert!(
        SHELL_HOOK_JOIN.lock().is_ok_and(|slot| slot.is_none()),
        "shutdown must consume the pump's join handle"
    );
}

#[test]
fn end_replacement_session_preserves_hook_registration_for_next_begin() {
    let _serial = serial();
    CALLBACK_CALLS.store(0, std::sync::atomic::Ordering::SeqCst);
    set_shell_change_callback(Some(counting_callback));

    configure_replacement(0x1234, false, 64);
    end_replacement_session();

    assert!(!replacement_active());
    assert!(
        registered_shell_change_callback().is_some(),
        "the app callback must survive an intermediate teardown so the next \
         begin_replacement reinstalls the same watcher"
    );
    invoke_shell_change_callback();
    assert_eq!(CALLBACK_CALLS.load(std::sync::atomic::Ordering::SeqCst), 1);
    set_shell_change_callback(None);
}

#[test]
fn shell_hook_callback_runs_and_its_panic_is_contained() {
    let _serial = serial();
    CALLBACK_CALLS.store(0, std::sync::atomic::Ordering::SeqCst);

    set_shell_change_callback(Some(counting_callback));
    invoke_shell_change_callback();
    invoke_shell_change_callback();
    assert_eq!(CALLBACK_CALLS.load(std::sync::atomic::Ordering::SeqCst), 2);

    // The callback is stored as Option<fn()>; None disables it.
    set_shell_change_callback(None);
    invoke_shell_change_callback();
    assert_eq!(CALLBACK_CALLS.load(std::sync::atomic::Ordering::SeqCst), 2);

    // A panicking callback must be swallowed by catch_unwind, not abort.
    set_shell_change_callback(Some(panicking_callback));
    let result = std::panic::catch_unwind(invoke_shell_change_callback);
    assert!(result.is_ok(), "callback panic escaped catch_unwind");
    set_shell_change_callback(None);
}

#[test]
fn restore_verification_needs_two_consecutive_clean_passes() {
    assert_eq!(restore_observation(false, 0), (0, false));
    assert_eq!(restore_observation(true, 0), (1, false));
    assert_eq!(restore_observation(true, 1), (2, true));
    // A re-hide between two passes resets the streak.
    assert_eq!(restore_observation(false, 1), (0, false));
    assert_eq!(restore_observation(true, 0), (1, false));
    assert_eq!(RESTORE_REQUIRED_CLEAN_PASSES, 2);
}

#[test]
fn settle_recheck_needs_two_consecutive_reveal_free_passes() {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(60);
    let run = |observations: &[Option<bool>]| {
        let mut samples = observations.iter().copied();
        verify_settled(RESTORE_SETTLE_ATTEMPTS, Duration::ZERO, deadline, || {
            samples.next().flatten()
        })
    };
    assert!(run(&[Some(true), Some(true)]));
    // A re-hide between two samples resets the streak; the bounded samples cannot rebuild it.
    assert!(!run(&[Some(true), Some(false), Some(true)]));
    // A dead lease is not a clean sample.
    assert!(!run(&[None, Some(true)]));
    assert!(run(&[None, Some(true), Some(true)]));
    assert!(!run(&[Some(false), Some(false), Some(false)]));
}

#[test]
fn settle_needs_two_clean_samples_of_the_remaining_displays() {
    use std::time::{Duration, Instant};

    let settles = |samples: [(usize, i32); 3]| {
        let mut samples = samples.into_iter();
        verify_settled(
            RESTORE_SETTLE_ATTEMPTS,
            Duration::ZERO,
            Instant::now() + Duration::from_secs(5),
            || {
                let (presented, displays) = samples.next().unwrap();
                Some(presented >= required_secondary_trays(1, displays))
            },
        )
    };
    // The primary is always healthy. A secondary disappearing between
    // observations must break the streak unless its monitor went away.
    assert!(!settles([(1, 2), (0, 2), (1, 2)]));
    assert!(settles([(0, 2), (1, 2), (1, 2)]));
    assert!(settles([(1, 2), (0, 1), (0, 1)]));
    assert!(!settles([(0, 0); 3]));
    assert!(settles([(1, 0); 3]));
    assert_eq!(required_secondary_trays(0, 3), 0);
    assert_eq!(required_secondary_trays(3, 2), 1);
}

#[test]
fn settle_recheck_is_bounded_by_attempts_and_budget() {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut requested = 0;
    assert!(!verify_settled(
        RESTORE_SETTLE_ATTEMPTS,
        Duration::ZERO,
        deadline,
        || {
            requested += 1;
            Some(false)
        }
    ));
    assert_eq!(requested, RESTORE_SETTLE_ATTEMPTS);

    // An exhausted budget stops before the first sample.
    let mut observed = 0;
    assert!(!verify_settled(3, Duration::ZERO, Instant::now(), || {
        observed += 1;
        Some(true)
    }));
    assert_eq!(observed, 0);

    // A 1 ms budget with a 1 s interval: the sleep is clamped and the
    // post-sleep check stops the loop before any sample. `thread::sleep`
    // sleeps at least the requested time, so this is deterministic.
    let mut late_samples = 0;
    assert!(!verify_settled(
        RESTORE_SETTLE_ATTEMPTS,
        Duration::from_secs(1),
        Instant::now() + Duration::from_millis(1),
        || {
            late_samples += 1;
            Some(true)
        }
    ));
    assert_eq!(late_samples, 0);
}

#[test]
fn settle_sleep_is_clamped_to_the_remaining_budget() {
    use std::time::{Duration, Instant};
    let base = Instant::now();
    let deadline = base + Duration::from_millis(100);
    let interval = Duration::from_millis(60);
    assert_eq!(
        settle_sleep_remaining(base, deadline, interval),
        Some(interval)
    );
    assert_eq!(
        settle_sleep_remaining(base + Duration::from_millis(80), deadline, interval),
        Some(Duration::from_millis(20))
    );
    assert_eq!(settle_sleep_remaining(deadline, deadline, interval), None);
    assert_eq!(
        settle_sleep_remaining(deadline + Duration::from_millis(1), deadline, interval),
        None
    );
}

#[test]
fn restore_commit_keeps_the_journal_and_watchdog_on_ambiguity() {
    let no_commit = RestoreCommit {
        clear_journal: false,
        authorize_exit: false,
    };
    // A restore that is not verified/settled must not touch either authority.
    assert_eq!(restore_commit(false, false, true), no_commit);
    assert_eq!(restore_commit(false, true, true), no_commit);
    // Settled, not shutting down: the journal may go and exit is authorized.
    assert_eq!(
        restore_commit(true, false, true),
        RestoreCommit {
            clear_journal: true,
            authorize_exit: true,
        }
    );
    // Final shutdown keeps the journal for the watchdog but authorizes exit.
    assert_eq!(
        restore_commit(true, true, true),
        RestoreCommit {
            clear_journal: false,
            authorize_exit: true,
        }
    );
    // Failed flyout restore: the journal may clear but no exit authority.
    assert_eq!(
        restore_commit(true, false, false),
        RestoreCommit {
            clear_journal: true,
            authorize_exit: false,
        }
    );
    // Shutdown without flyouts: nothing to authorize.
    assert_eq!(restore_commit(true, true, false), no_commit);
}

#[test]
fn restore_verification_refuses_a_dead_or_recycled_lease_without_acting() {
    // Regression: verification used to take a bare HWND, so a tray destroyed
    // (and handle recycled to a visible window) mid-restore verified against
    // the wrong window and the caller deleted the recovery journal. With a
    // lease, an identity that no longer validates fails before any restore
    // action runs.
    let dead = native_tray::TaskbarLease {
        hwnd: 0xDEAD_BEEF,
        pid: 999_999,
    };
    let acted = std::cell::Cell::new(false);
    assert!(!verify_restored_with(dead, 3, || acted.set(true)));
    assert!(
        !acted.get(),
        "restore actions must not run for a dead lease"
    );
    assert!(!verify_restored(dead, 3));
}

#[test]
fn taskbar_created_resets_both_budgets_and_identity_cache() {
    let _serial = serial();
    assert_eq!(reset_budgets(), (0, 0));
    configure_replacement(0x1234, true, 72);
    note_taskbar_identity(0xABCD, 4242);
    assert_eq!(clear_cached_taskbar_identity(), (0xABCD, 4242));
    assert_eq!(clear_cached_taskbar_identity(), (0, 0));
    assert_eq!(
        runtime().config,
        ReplacementConfig {
            dock_hwnd: 0x1234,
            auto_hide: true,
            desired_total_px: 72,
        }
    );
    // Leave no dock configured for other tests / the shipped process.
    configure_replacement(0, false, 0);
}

#[test]
fn hide_budgets_match_the_reference_session() {
    assert_eq!(NORMAL_HIDE_MAX_ATTEMPTS, 20);
    assert_eq!(STARTUP_SETTLE_MAX_ATTEMPTS, 40);
    assert_eq!(MAX_DEGRADED_RECONCILE_ATTEMPTS, 45);
    assert_eq!(RECONCILE_PASS_COUNT, 2);
    assert_eq!(hide_retry_initial_delay_ms(false), 250);
    assert_eq!(hide_retry_initial_delay_ms(true), 500);
    let exhausted = evaluate_hide_retry_step(
        HideObservation::StillVisible,
        STARTUP_SETTLE_MAX_ATTEMPTS,
        0,
        true,
    );
    assert!(exhausted.stop_timer && exhausted.exhausted && !exhausted.settled);
}

#[test]
fn end_replacement_session_disarms_all_hide_and_reconcile_paths() {
    let _serial = serial();
    configure_replacement(0x1234, false, 64);
    assert!(replacement_active());

    end_replacement_session();
    assert!(!replacement_active());
    assert_eq!(runtime().config, ReplacementConfig::default());
    assert!(!crate::taskbar::ensure_hidden());

    // Every hide/reconcile entry point must be a no-op once torn down.
    assert!(!reconcile_once(0x1234, false, 64, "LateHook"));
    assert!(!reconcile_after_taskbar_created());
    let step = run_hide_retry_step();
    assert!(step.stop_timer);
    assert!(!step.needs_degraded_reconcile);
    start_hide_retry(true);
    assert!(!HIDE_RETRY_ACTIVE.load(Ordering::Acquire));

    // Repeated teardown is idempotent.
    end_replacement_session();
    assert!(!replacement_active());
}

#[test]
fn session_token_is_current_only_for_the_live_generation() {
    // Pure currency rule behind the stale-pass gate: a token survives only
    // while its session is active and the generation has not advanced.
    assert!(session_token_is_current(7, 7, true));
    assert!(
        !session_token_is_current(7, 8, true),
        "teardown/configure bumped the generation: the captured pass is stale"
    );
    assert!(
        !session_token_is_current(7, 7, false),
        "a torn-down session is never current, even at its own generation"
    );
    assert!(
        !session_token_is_current(0, 0, true),
        "generation 0 means no session was ever configured"
    );
    assert!(!session_token_is_current(0, 1, true));
}

#[test]
fn stale_reconcile_pass_cannot_commit_after_teardown_and_new_session() {
    // Regression (F-5): the hook pump thread runs reconcile synchronously,
    // and teardown does not wait for it. A pass resumed after
    // teardown/restore (journal cleared, watchdog clean-exit sent) must not
    // re-apply ABS_AUTOHIDE or re-reserve the AppBar strip, and must stay
    // stale even after a fresh session begins, not just while inactive.
    let _serial = serial();
    configure_replacement(0x1234, false, 64);
    let stale = replacement_generation();
    assert!(session_token_still_current(stale));

    end_replacement_session();
    assert!(
        !session_token_still_current(stale),
        "teardown must invalidate the in-flight pass token"
    );

    configure_replacement(0x1234, false, 64);
    let fresh = replacement_generation();
    assert_ne!(fresh, stale);
    assert!(
        !session_token_still_current(stale),
        "the old pass stays stale inside the new session"
    );
    assert!(session_token_still_current(fresh));

    // The resumed stale pass refuses at the entry gate, before any state or
    // AppBar commit (and before the desired<=0 abort path).
    assert!(!reconcile_once_with_generation(
        stale,
        0x1234,
        false,
        64,
        "StalePass"
    ));
    assert!(!reconcile_once_with_generation(
        stale,
        0x1234,
        false,
        0,
        "StalePass"
    ));

    // Structural guard for the mid-pass gates the behavioural check above
    // cannot reach without a live Explorer: every commit in the pass is
    // preceded by a still-current check.
    let source = include_str!("../../src/session.rs");
    let body = &source[source
        .find("fn reconcile_once_with_generation(")
        .expect("reconcile_once_with_generation")..];
    let body = &body[..body
        .find("\n}\n")
        .expect("end of reconcile_once_with_generation")];
    let gate = "session_token_still_current(token)";
    let first_state = body
        .find("appbar::set_and_verify_state(desired")
        .expect("state commit");
    assert!(
        body[..first_state].contains(gate),
        "a still-current gate must precede the ABS_AUTOHIDE state commit"
    );
    let register = body
        .find("register_bottom_appbar(")
        .expect("appbar registration");
    assert!(
        body[..register].contains(gate),
        "a still-current gate must precede the AppBar registration commit"
    );

    end_replacement_session();
    assert!(!session_token_still_current(fresh));
}

#[test]
fn reconcile_with_autohide_never_registers_an_appbar() {
    // Auto-hide is an absolute veto: a reservation left behind by a previous
    // non-auto-hide pass would keep maximized windows off the bottom edge.
    assert!(!may_register_appbar(true, true, 0x1234, 72));
    assert!(!may_register_appbar(true, true, 0x1234, 0));
    assert!(may_register_appbar(false, true, 0x1234, 72));
    assert!(!may_register_appbar(false, false, 0x1234, 72));
    assert!(!may_register_appbar(false, true, 0, 72));
    assert!(!may_register_appbar(false, true, 0x1234, 0));
}

#[test]
fn explorer_releases_its_strip_only_when_autohiding_or_shorter_than_native() {
    // Auto-hide dock always releases Explorer's native strip so maximized windows fill the monitor.
    assert!(releases_native_strip(true, 57, 48));
    assert!(releases_native_strip(true, 40, 48));
    // Visible dock shorter than Explorer's 48 px taskbar must release the native strip.
    assert!(releases_native_strip(false, 40, 48));
    // Visible dock equal to or taller than Explorer's native taskbar keeps ABS_AUTOHIDE off
    // (avoiding the Windows 11 2 px auto-hide gap where background apps bleed under Terminal).
    assert!(!releases_native_strip(false, 48, 48));
    assert!(!releases_native_strip(false, 57, 48));
    // Native taskbar not on bottom edge (0 px): no need to toggle ABS_AUTOHIDE.
    assert!(!releases_native_strip(false, 57, 0));
    // Main dock on another monitor: primary taskbar state stays untouched.
    assert!(!releases_native_strip(false, 0, 48));
    assert!(!releases_native_strip(true, 0, 48));
}

#[test]
fn reconcile_state_is_computed_once_from_the_desired_state() {
    assert_eq!(reconcile_desired_state(0, true), ABS_AUTOHIDE);
    assert_eq!(reconcile_desired_state(ABS_AUTOHIDE, true), ABS_AUTOHIDE);
    assert_eq!(reconcile_desired_state(ABS_AUTOHIDE, false), ABS_AUTOHIDE);
    assert_eq!(reconcile_desired_state(0, false), 0);

    // Source-level guard: no publish-`previous`-then-reapply churn, and the
    // registration call sits behind the auto-hide veto.
    let src = include_str!("../../src/session.rs");
    let start = src
        .find("pub fn reconcile_once(")
        .expect("reconcile_once function");
    let end = src
        .find("// ---- Bounded production drivers")
        .expect("next section boundary");
    let body = &src[start..end];
    assert!(body.contains("reconcile_desired_state("));
    let veto = body.find("may_register_appbar(").expect("appbar veto");
    let register = body
        .find("register_bottom_appbar(")
        .expect("guarded registration call");
    assert!(veto < register, "registration must be behind the veto");
    assert!(
        !body.contains("set_taskbar_state(previous"),
        "the previous state must not be republished before the desired state"
    );
}

#[test]
fn live_settings_update_reports_only_changes_from_the_active_dock() {
    let _serial = serial();
    configure_replacement(0x1234, false, 64);

    assert!(!update_replacement_config(0x1234, false, 64));
    assert!(!update_replacement_config(0, false, 64));
    assert!(!update_replacement_config(0xABCD, true, 96));
    assert!(update_replacement_config(0x1234, true, 64));
    assert!(update_replacement_config(0x1234, true, 96));
    assert!(!update_replacement_config(0x1234, true, 96));
    assert_eq!(
        runtime().config,
        ReplacementConfig {
            dock_hwnd: 0x1234,
            auto_hide: true,
            desired_total_px: 96,
        }
    );
    // A future reload may pass 0 for a main dock on a non-primary monitor;
    // the HWND must stay bound so reconcile still knows which dock it serves.
    assert!(update_replacement_config(0, true, 0));
    assert!(!update_replacement_config(0, true, 0));
    assert_eq!(runtime().config.dock_hwnd, 0x1234);
    assert_eq!(runtime().config.desired_total_px, 0);
    // No active session: updates are ignored, not armed.
    end_replacement_session();
    assert!(!update_replacement_config(0x1234, false, 72));
    assert_eq!(runtime().config, ReplacementConfig::default());
}

#[test]
fn shown_tray_is_hidden_at_once_unless_explorer_is_still_settling() {
    assert!(hide_shown_tray_immediately(false), "Start over fullscreen");
    assert!(
        !hide_shown_tray_immediately(true),
        "a restarted Explorer keeps the delayed, stability-checked path"
    );
}

#[test]
fn a_reconciled_degraded_attempt_stops_the_worker() {
    let budget = evaluate_degraded_reconcile_retry(3);
    let done = degraded_step_decision(budget, true);
    assert!(!done.should_retry && !done.exhausted);
    assert_eq!(degraded_step_decision(budget, false), budget);
}

#[test]
fn a_failed_reconcile_retries_instead_of_giving_the_taskbar_back() {
    let source = include_str!("../../src/session.rs");
    let body = &source[source
        .find("fn reconcile_once_with_generation(")
        .expect("reconcile_once_with_generation")..];
    let body = &body[..body
        .find("\n}\n")
        .expect("end of reconcile_once_with_generation")];
    assert_eq!(body.matches("abort_replacement").count(), 1);
    assert_eq!(body.matches("retry_reconcile_later").count(), 2);
}

#[test]
fn shell_hook_ranges_skip_object_destroy() {
    const EVENT_OBJECT_DESTROY: u32 = 0x8001;
    for (event_min, event_max) in SHELL_HOOK_EVENT_RANGES {
        assert!(event_min <= event_max);
        assert!(
            !(event_min..=event_max).contains(&EVENT_OBJECT_DESTROY),
            "destroy events must never wake the shell hook thread"
        );
    }
    let covers = |event: u32| {
        SHELL_HOOK_EVENT_RANGES
            .iter()
            .any(|&(min, max)| (min..=max).contains(&event))
    };
    assert!(covers(EVENT_OBJECT_CREATE));
    assert!(covers(EVENT_OBJECT_SHOW));
}

#[test]
fn tray_class_match_is_case_insensitive_and_exact() {
    let utf16 = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    assert!(is_shell_tray_class(&utf16("Shell_TrayWnd")));
    assert!(is_shell_tray_class(&utf16("shell_traywnd")));
    assert!(is_shell_tray_class(&utf16("SHELL_SECONDARYTRAYWND")));
    assert!(!is_shell_tray_class(&utf16("Shell_TrayWnd2")));
    assert!(!is_shell_tray_class(&utf16("Shell_Tray")));
    assert!(!is_shell_tray_class(&utf16("")));
    assert!(!is_shell_tray_class(&utf16("Progman")));
    assert!(utf16_eq_ignore_ascii_case(&utf16("abc"), "ABC"));
    assert!(!utf16_eq_ignore_ascii_case(&utf16("ab["), "AB{"));
}
