use super::compute_target as target;
use super::*;
use std::cell::Cell;
use std::sync::MutexGuard;

/// Generation and close-session statics are process-wide, so tests that
/// advance them must not overlap.
static TEST_SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    TEST_SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn work() -> Anchor {
    Anchor {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    }
}

#[test]
fn discrete_start_popup_follows_the_clicked_start_button() {
    // Anchor near the middle of the work area so the popup is not clamped by
    // the work-area margin; that would hide any anchor-driven horizontal move.
    let anchor = Anchor {
        left: 900,
        top: 1000,
        right: 960,
        bottom: 1040,
    };
    // Moving the button by 24 pixels moves the discrete popup by 24 pixels.
    let moved = Anchor {
        left: anchor.left + 24,
        right: anchor.right + 24,
        ..anchor
    };
    let base = target(anchor, 640, 724, work(), DockEdge::Bottom, 96);
    let shifted = target(moved, 640, 724, work(), DockEdge::Bottom, 96);
    assert_eq!(shifted.0 - base.0, 24);
    assert_eq!(shifted.1, base.1);
}

#[test]
fn start_uses_cell_center_without_changing_search_or_control_center() {
    let anchor = Anchor {
        left: 100,
        top: 1000,
        right: 160,
        bottom: 1040,
    };
    // A left-aligned taskbar keeps Start attached to its button cell.
    let moved = Anchor {
        left: anchor.left + 20,
        right: anchor.right + 20,
        ..anchor
    };
    let start = target(anchor, 60, 724, work(), DockEdge::Bottom, 96);
    let start_moved = target(moved, 60, 724, work(), DockEdge::Bottom, 96);
    assert_eq!(start_moved.0 - start.0, 20);
    assert_eq!(
        compute_search_target(anchor, 640, 724, work(), DockEdge::Bottom, 96),
        (92, 268)
    );
    assert_eq!(
        compute_control_center_target(anchor, 640, 724, work(), DockEdge::Bottom, 96),
        (8, 264)
    );
}

#[test]
fn left_edge_places_flyout_right_of_start_button() {
    let anchor = Anchor {
        left: 0,
        top: 400,
        right: 56,
        bottom: 456,
    };
    // Above the middle third: top edge of the button is used directly.
    assert_eq!(
        target(anchor, 600, 700, work(), DockEdge::Left, 96),
        (68, 78)
    );
}

#[test]
fn right_edge_places_flyout_left_of_start_button() {
    let anchor = Anchor {
        left: 1864,
        top: 1000,
        right: 1920,
        bottom: 1040,
    };
    assert_eq!(
        target(anchor, 600, 700, work(), DockEdge::Right, 96),
        (1252, 340)
    );
}

#[test]
fn dpi_scales_margin_and_gap() {
    let anchor = Anchor {
        left: 100,
        top: 1000,
        right: 160,
        bottom: 1040,
    };
    assert_eq!(
        target(anchor, 640, 724, work(), DockEdge::Bottom, 192),
        (16, 252)
    );
}

#[test]
fn full_screen_canvas_preserves_vertical_panel_positioning() {
    let anchor = Anchor {
        left: 900,
        top: 1000,
        right: 960,
        bottom: 1040,
    };
    assert!(is_full_screen_canvas(1920, work().width()));
    let host_origin = target(anchor, 1920, 1080, work(), DockEdge::Bottom, 96);
    assert_eq!(host_origin, (0, -80));
}

#[test]
fn repeated_start_canvas_reposition_uses_the_current_work_area_origin() {
    let normal = Anchor {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1032,
    };
    let narrowed = Anchor {
        left: -1840,
        bottom: 1000,
        ..normal
    };
    let shortened = Anchor {
        bottom: narrowed.bottom,
        ..normal
    };
    for (work, dpi) in [(normal, 96), (shortened, 96), (narrowed, 144), (normal, 96)] {
        for edge in [DockEdge::Bottom, DockEdge::Left, DockEdge::Right] {
            for left in [work.right - 80, work.left + 10, work.right - 80] {
                let button = Anchor {
                    left,
                    top: work.bottom,
                    right: left + 48,
                    bottom: work.bottom + 48,
                };
                assert_eq!(target(button, 1920, 1080, work, edge, dpi).0, work.left);
            }
        }
    }
}

#[test]
fn side_flyout_y_is_clamped_to_work_area() {
    let high = Anchor {
        left: 0,
        top: 10,
        right: 56,
        bottom: 50,
    };
    assert_eq!(side_flyout_y(high, 700, work(), 96), 10);
    let low = Anchor {
        left: 0,
        top: 1040,
        right: 56,
        bottom: 1080,
    };
    assert_eq!(side_flyout_y(low, 700, work(), 96), 372);
}

/// Resting Start cell of a 48 px dock on `edge`, in physical pixels.
fn dock_cell(work: Anchor, edge: DockEdge, start: i32, dpi: u32) -> Anchor {
    let cell = (48 * dpi / 96) as i32;
    let gap = 8 * dpi as i32 / 96;
    match edge {
        DockEdge::Bottom | DockEdge::Unknown => Anchor {
            left: start,
            top: work.bottom - gap - cell,
            right: start + cell,
            bottom: work.bottom - gap,
        },
        DockEdge::Left => Anchor {
            left: work.left + gap,
            top: start,
            right: work.left + gap + cell,
            bottom: start + cell,
        },
        DockEdge::Right => Anchor {
            left: work.right - gap - cell,
            top: start,
            right: work.right - gap,
            bottom: start + cell,
        },
    }
}

#[test]
fn edge_implied_by_anchor_matches_each_dock_side() {
    let bottom = work();
    let left_monitor = Anchor {
        left: -1920,
        right: 0,
        ..bottom
    };
    let right_monitor = Anchor {
        left: 1920,
        right: 3840,
        ..bottom
    };
    for dpi in [96, 120, 144, 168] {
        // A bottom dock's Start cell lies in the bottom band for every DPI and
        // for a monitor left of the primary (negative coordinates).
        for w in [bottom, left_monitor, right_monitor] {
            assert_eq!(
                edge_implied_by_anchor(dock_cell(w, DockEdge::Bottom, w.left + 300, dpi), w, dpi),
                DockEdge::Bottom
            );
        }
        assert_eq!(
            edge_implied_by_anchor(dock_cell(bottom, DockEdge::Left, 400, dpi), bottom, dpi),
            DockEdge::Left
        );
        assert_eq!(
            edge_implied_by_anchor(dock_cell(bottom, DockEdge::Right, 400, dpi), bottom, dpi),
            DockEdge::Right
        );
        assert_eq!(
            edge_implied_by_anchor(
                dock_cell(left_monitor, DockEdge::Right, 900, dpi),
                left_monitor,
                dpi
            ),
            DockEdge::Right
        );
    }
    // A trailing/InWidgets Start cell still sits in the same bottom band.
    let trailing = dock_cell(bottom, DockEdge::Bottom, bottom.right - 200, 144);
    assert_eq!(
        edge_implied_by_anchor(trailing, bottom, 144),
        DockEdge::Bottom
    );
    // A detached anchor (no band) snaps to the nearest work-area side instead
    // of a zero-size guess.
    let floating = Anchor {
        left: 1500,
        top: 500,
        right: 1560,
        bottom: 540,
    };
    assert_eq!(
        edge_implied_by_anchor(floating, bottom, 96),
        DockEdge::Right
    );
    let floating_left = Anchor {
        left: 200,
        top: 500,
        right: 260,
        bottom: 540,
    };
    assert_eq!(
        edge_implied_by_anchor(floating_left, bottom, 96),
        DockEdge::Left
    );
}

#[test]
fn stale_settings_edge_is_replaced_by_the_anchor_geometry() {
    // A dock moved left->bottom while the worker still read the old settings
    // edge must not mirror the menu to the side.
    let w = work();
    let anchor = dock_cell(w, DockEdge::Bottom, 1200, 96);
    assert_eq!(
        consistent_edge(DockEdge::Left, anchor, w, 96),
        DockEdge::Bottom
    );
    // Consistent inputs are preserved exactly (behaviour unchanged).
    assert_eq!(
        consistent_edge(DockEdge::Bottom, anchor, w, 96),
        DockEdge::Bottom
    );
    let side = dock_cell(w, DockEdge::Left, 600, 144);
    assert_eq!(
        consistent_edge(DockEdge::Left, side, w, 144),
        DockEdge::Left
    );
}

#[test]
fn corner_start_button_keeps_the_configured_bottom_edge() {
    // A bottom dock with no side padding puts Start nearer the left edge than the bottom;
    // the menu must still open above the dock, not beside it as for a left dock.
    let w = work();
    for dpi in [96, 120, 144] {
        let corner = dock_cell(w, DockEdge::Bottom, w.left, dpi);
        assert_eq!(edge_implied_by_anchor(corner, w, dpi), DockEdge::Left);
        assert_eq!(
            consistent_edge(DockEdge::Bottom, corner, w, dpi),
            DockEdge::Bottom
        );
        // The same corner cell in a left dock stays a left dock.
        assert_eq!(
            consistent_edge(DockEdge::Left, corner, w, dpi),
            DockEdge::Left
        );
    }
}

#[test]
fn cached_canvas_fast_path_rejects_discrete_start_windows() {
    // BUG-02: the cached panel origin only matches a monitor-sized canvas; a
    // discrete Start popup must go through the measured placement pass.
    assert!(fast_canvas_eligible(is_full_screen_canvas(
        1920,
        work().width()
    )));
    assert!(!fast_canvas_eligible(is_full_screen_canvas(
        640,
        work().width()
    )));
    assert!(!fast_canvas_eligible(false));
}

#[test]
fn anchor_and_hwnd_validation_reject_degenerate_inputs() {
    assert!(!Anchor::default().is_valid());
    assert!(
        Anchor {
            left: 10,
            top: 10,
            right: 11,
            bottom: 11
        }
        .is_valid()
    );
    assert!(!hwnd_is_usable(0, true, true, false));
    assert!(!hwnd_is_usable(42, false, true, false));
    assert!(!hwnd_is_usable(42, true, true, true));
    assert!(hwnd_is_usable(42, true, true, false));
    assert!(!is_window_live(0));
}

#[test]
fn escape_messages_are_keydown_then_keyup() {
    assert_eq!(
        escape_messages(),
        [
            (WM_KEYDOWN, u32::from(VK_ESCAPE)),
            (WM_KEYUP, u32::from(VK_ESCAPE)),
        ]
    );
    assert_eq!(WM_SYSCOMMAND, 0x0112);
    assert_eq!(SC_TASKLIST, 0xF130);
    assert_eq!(VK_LWIN, 91);
}

#[test]
fn newer_generation_cancels_older_worker() {
    let mut current = 7u64;
    let captured = current;
    assert!(token_is_current(captured, current));
    current += 1;
    assert!(!token_is_current(captured, current));
    assert_ne!(captured, current);
}

#[test]
fn taskbar_alignment_shifts_canvas_local_x() {
    assert_eq!(canvas_local_x(1920, 642, 12, false), 639);
    assert_eq!(canvas_local_x(1920, 642, 12, true), 12);
}

#[test]
fn start_host_exe_requires_exact_file_name() {
    assert!(exe_is_start_host(
        r"C:\Windows\SystemApps\StartMenuExperienceHost.exe"
    ));
    assert!(!exe_is_start_host(
        r"C:\Windows\SystemApps\ShellExperienceHost.exe"
    ));
    assert!(exe_is_start_host("STARTMENUEXPERIENCEHOST.EXE"));
    assert!(!exe_is_start_host(
        r"C:\Temp\evil-startmenuexperiencehost.exe"
    ));
    assert!(!exe_is_start_host(
        r"C:\Temp\startmenuexperiencehost.exe.bak"
    ));
    assert!(!exe_is_start_host("explorer.exe"));
    assert!(!exe_is_start_host("SearchHost.exe"));
    assert!(!exe_is_start_host("SearchApp.exe"));
}

#[test]
fn esc_close_requires_both_liveness_checks() {
    assert!(close_is_verified(false, false));
    assert!(!close_is_verified(true, false));
    assert!(!close_is_verified(false, true));
    assert!(!close_is_verified(true, true));
    let inputs = escape_inputs(1);
    assert_eq!(inputs[0].wVk, VK_ESCAPE);
    assert_eq!(inputs[0].wScan, 1);
    assert_eq!(inputs[0].dwFlags, KEYEVENTF_EXTENDEDKEY);
    assert_eq!(inputs[1].dwFlags, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
}

#[test]
fn verified_open_needs_a_new_window() {
    assert!(open_is_verified(None, Some(42)));
    assert!(open_is_verified(Some(7), Some(42)));
    assert!(!open_is_verified(Some(42), Some(42)));
    assert!(!open_is_verified(None, None));
}

#[test]
fn state_flags_transition_on_open_and_close() {
    let _serial = serial();
    set_enabled(Some(true));
    assert!(is_enabled());
    mark_opened();
    assert!(!is_anchored());
    assert!(!anchor_pending());
    // A disabled feature must not schedule an attempt, even with a valid
    // anchor; an invalid anchor is rejected independently.
    set_enabled(Some(false));
    assert!(!is_enabled());
    assert!(!reposition_start(Anchor::default(), 0));
    set_enabled(Some(true));
    assert!(!reposition_start(Anchor::default(), 0));
    assert!(!anchor_pending());
    mark_closed();
    assert!(!is_anchored());
    set_enabled(None);
}

#[test]
fn enable_override_defaults_to_true() {
    assert!(override_is_enabled(-1));
    assert!(override_is_enabled(1));
    assert!(!override_is_enabled(0));
    set_enabled(None);
    assert!(is_enabled());
}

#[test]
fn pid_exe_cache_expires_at_two_seconds() {
    assert_eq!(PID_EXE_CACHE_TTL, Duration::from_secs(2));
    let at = Instant::now();
    assert!(cache_entry_fresh(
        at,
        at + Duration::from_millis(1999),
        PID_EXE_CACHE_TTL
    ));
    assert!(!cache_entry_fresh(
        at,
        at + PID_EXE_CACHE_TTL,
        PID_EXE_CACHE_TTL
    ));
    // A future timestamp must not panic the polling chain.
    assert!(cache_entry_fresh(
        at + Duration::from_secs(10),
        at,
        PID_EXE_CACHE_TTL
    ));
}

#[test]
fn pid_exe_lookup_is_skipped_until_ttl_expires() {
    let pid = u32::MAX - 11; // test-only PID, never a real Start host
    let base = Instant::now();
    let calls = Cell::new(0);
    let exe = r"C:\Windows\SystemApps\StartMenuExperienceHost.exe".to_owned();

    let hit = cached_process_exe_with(pid, base, |_| {
        calls.set(calls.get() + 1);
        Some(exe.clone())
    });
    assert!(hit.is_some_and(|path| exe_is_start_host(&path)));
    assert_eq!(calls.get(), 1);

    // Still fresh: the lookup closure must not run at all (no OpenProcess /
    // QueryFullProcessImageNameW on the 200 ms anchor tick).
    let hit = cached_process_exe_with(pid, base + Duration::from_millis(1999), |_| {
        calls.set(calls.get() + 1);
        None
    });
    assert!(hit.is_some_and(|path| exe_is_start_host(&path)));
    assert_eq!(calls.get(), 1);

    // Expired: one fresh lookup, and a failure is cached as an empty string.
    let expired = base + PID_EXE_CACHE_TTL;
    assert!(
        cached_process_exe_with(pid, expired, |_| {
            calls.set(calls.get() + 1);
            None
        })
        .is_none()
    );
    assert_eq!(calls.get(), 2);
    assert!(
        cached_process_exe_with(pid, expired + Duration::from_millis(1), |_| {
            calls.set(calls.get() + 1);
            Some(exe)
        })
        .is_none()
    );
    assert_eq!(calls.get(), 2);

    let _ = pid_exe_cache().lock().map(|mut cache| cache.remove(&pid));
}

#[test]
fn pid_zero_never_reaches_the_lookup() {
    let calls = Cell::new(0);
    assert!(
        cached_process_exe_with(0, Instant::now(), |_| {
            calls.set(calls.get() + 1);
            Some("startmenuexperiencehost.exe".to_owned())
        })
        .is_none()
    );
    assert_eq!(calls.get(), 0);
}

// ---- P0 / parity regression tests ----------------------------------------

#[test]
fn open_trigger_does_not_cancel_the_new_worker() {
    let _serial = serial();
    set_enabled(Some(true));
    let writer = flyout_writer::generation();

    let base = generation_for(FlyoutKind::Start);
    // Non-blocking open trigger: exactly one bump, no mark_opened().
    let trigger = invalidate_anchor();
    assert_eq!(trigger, base + 1);
    // UNCLOAKED hook (main.rs): mark_opened(), then reposition_start().
    mark_opened();
    let hook = generation_for(FlyoutKind::Start);
    assert_eq!(hook, trigger + 1);
    let worker = bump_generation(FlyoutKind::Start);
    assert_eq!(worker, hook + 1);
    assert!(!cancelled(FlyoutKind::Start, worker, writer));

    // The old P0 bug: a second mark_opened() after the worker was queued
    // advanced the generation and cancelled that worker mid-entrance.
    mark_opened();
    assert!(cancelled(FlyoutKind::Start, worker, writer));
}

#[test]
fn delayed_close_cannot_invalidate_a_new_open() {
    let _serial = serial();
    let old = begin_close(0x1234);
    assert!(close_session_is_current(old));
    assert!(token_is_current(old.0, generation_for(FlyoutKind::Start)));

    // A fresh UNCLOAKED open clears the session and advances the generation.
    mark_opened();
    assert!(!close_session_is_current(old));
    assert!(!token_is_current(old.0, generation_for(FlyoutKind::Start)));
    clear_close_session();
}

#[test]
fn stale_close_cannot_mark_a_new_open_closed() {
    let _serial = serial();
    let old = begin_close(0x1234);
    mark_opened();
    let opened_generation = generation_for(FlyoutKind::Start);

    assert!(!mark_closed_for_session(old));
    assert_eq!(generation_for(FlyoutKind::Start), opened_generation);
    assert!(!close_session_is_current(old));
}

#[test]
fn stale_close_cannot_send_its_fallback_escape() {
    let _serial = serial();
    let stale = begin_close(0x1234);
    mark_opened();
    let sent = Cell::new(false);
    assert!(!with_close_session(stale, || sent.set(true)));
    assert!(!sent.get());

    let current = begin_close(0x5678);
    assert!(with_close_session(current, || sent.set(true)));
    assert!(sent.get());
    clear_close_session();
}

#[test]
fn close_side_effect_does_not_block_the_cloak_hook() {
    // The injected Escape waits for the dock's low-level hooks on the UI
    // thread, whose CLOAKED hook calls `mark_closed`. That call must not wait
    // for the close worker to finish its injection.
    let _serial = serial();
    let current = begin_close(0x1234);
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let ran = with_close_session(current, || {
        std::thread::spawn(move || {
            mark_closed();
            let _ = done_tx.send(());
        });
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .is_ok(),
            "mark_closed blocked behind the close side effect"
        );
    });
    assert!(ran);
    clear_close_session();
}

#[test]
fn close_focus_callback_runs_only_after_owned_close_verification() {
    let _serial = serial();
    let current = begin_close(0x1234);
    let restored = Cell::new(false);
    assert!(super::input::complete_start_close(current, || restored.set(true)));
    assert!(restored.get());

    let stale = begin_close(0x5678);
    mark_opened();
    restored.set(false);
    assert!(!super::input::complete_start_close(stale, || restored.set(true)));
    assert!(!restored.get());
}

#[test]
fn failed_close_worker_spawn_clears_its_session_and_reports_failure() {
    let _serial = serial();
    let session = begin_close(0x9876);
    assert_eq!(
        super::input::close_worker_spawn_failed(session),
        StartCloseResult::Failed
    );
    assert!(!close_session_is_current(session));
}

#[test]
fn close_session_is_pinned_to_its_hwnd() {
    let _serial = serial();
    let first = begin_close(0x1111);
    let second = begin_close(0x2222);
    assert!(!close_session_is_current(first));
    assert!(close_session_is_current(second));
    clear_close_session();
    assert!(!close_session_is_current(second));
}

#[test]
fn close_session_guard_cleans_up_only_the_session_it_owns() {
    let _serial = serial();
    let old = begin_close(0x1111);
    let guard = CloseSessionGuard(old);
    let current = begin_close(0x2222);
    drop(guard);
    assert!(close_session_is_current(current));
    clear_close_session();
}

#[test]
fn focus_failure_switches_esc_to_the_targeted_post_path() {
    assert_eq!(esc_delivery(true), EscDelivery::SendInput);
    assert_eq!(esc_delivery(false), EscDelivery::Posted);
    // The posted pair is always keydown then keyup.
    assert_eq!(escape_messages().len(), 2);
}

#[test]
fn escape_target_accepts_already_foreground_or_same_pid_shell_window() {
    // Already the foreground window: safe for SendInput even if SetForegroundWindow returned false.
    assert!(target_ready_for_escape(0x100, 0x100, 42, 42, false));
    // Same shell host PID (e.g. XAML CoreWindow child holds focus): safe for SendInput.
    assert!(target_ready_for_escape(0x100, 0x200, 42, 42, false));
    // Different foreground process and SetForegroundWindow failed: must not inject global ESC.
    assert!(!target_ready_for_escape(0x100, 0x300, 42, 99, false));
    // SetForegroundWindow succeeded: safe for SendInput.
    assert!(target_ready_for_escape(0x100, 0x300, 42, 99, true));
    // Zero target handle is never ready.
    assert!(!target_ready_for_escape(0, 0, 0, 0, true));
}

#[test]
fn open_fallback_only_fires_for_an_unverified_post() {
    assert!(!open_fallback_needed(true, true));
    assert!(open_fallback_needed(true, false));
    assert!(open_fallback_needed(false, true));
    assert!(open_fallback_needed(false, false));
}

#[test]
fn flyout_kinds_have_independent_generations() {
    let _serial = serial();
    let start = generation_for(FlyoutKind::Start);
    let search = generation_for(FlyoutKind::Search);
    let cc = generation_for(FlyoutKind::ControlCenter);
    assert_eq!(bump_generation(FlyoutKind::Search), search + 1);
    // Repositioning Search must not cancel a Start or Control Center worker.
    assert_eq!(generation_for(FlyoutKind::Start), start);
    assert_eq!(generation_for(FlyoutKind::ControlCenter), cc);
    assert_eq!(FlyoutKind::Start.index(), 0);
    assert_eq!(FlyoutKind::Search.index(), 1);
    assert_eq!(FlyoutKind::ControlCenter.index(), 2);
}

#[test]
fn all_three_flyout_kinds_use_their_own_geometry() {
    let anchor = Anchor {
        left: 100,
        top: 1000,
        right: 160,
        bottom: 1040,
    };
    assert_eq!(
        compute_flyout_target(
            FlyoutKind::Start,
            anchor,
            640,
            724,
            work(),
            DockEdge::Bottom,
            96
        ),
        compute_target(anchor, 640, 724, work(), DockEdge::Bottom, 96)
    );
    assert_eq!(
        compute_flyout_target(
            FlyoutKind::Search,
            anchor,
            640,
            724,
            work(),
            DockEdge::Bottom,
            96
        ),
        compute_search_target(anchor, 640, 724, work(), DockEdge::Bottom, 96)
    );
    assert_eq!(
        compute_flyout_target(
            FlyoutKind::ControlCenter,
            anchor,
            640,
            724,
            work(),
            DockEdge::Bottom,
            96
        ),
        compute_control_center_target(anchor, 640, 724, work(), DockEdge::Bottom, 96)
    );
    // Search tracks the button with an 8 px margin; Control Center centers.
    assert_eq!(
        compute_search_target(anchor, 640, 724, work(), DockEdge::Bottom, 96),
        (92, 268)
    );
    assert_eq!(
        compute_control_center_target(anchor, 640, 724, work(), DockEdge::Bottom, 96),
        (8, 264)
    );
}

#[test]
fn reposition_flyout_rejects_an_empty_anchor_for_every_kind() {
    let _serial = serial();
    set_enabled(Some(true));
    for kind in [
        FlyoutKind::Start,
        FlyoutKind::Search,
        FlyoutKind::ControlCenter,
    ] {
        assert!(!reposition_flyout(kind, Anchor::default(), 0), "{kind:?}");
    }
    assert_eq!(FlyoutKind::default(), FlyoutKind::Start);
    assert_eq!(FlyoutKind::Start.label(), "Start");
    assert_eq!(FlyoutKind::Search.label(), "Search");
    assert_eq!(FlyoutKind::ControlCenter.label(), "ControlCenter");
}

#[test]
fn search_and_control_center_workers_match_reference_timing() {
    assert_eq!(SEARCH_ATTEMPTS, 35);
    assert_eq!(SEARCH_DELAY_MS, 20);
    assert_eq!(SEARCH_SETTLE_FRAMES, 5);
    assert_eq!(SEARCH_SETTLE_DELAY_MS, 30);
    assert_eq!(SEARCH_SETTLE_RETRIES, 3);
    assert_eq!(SEARCH_MONITOR_TIMEOUT, Duration::from_secs(3));
    assert_eq!(SEARCH_MONITOR_MAX_CORRECTIONS, 10);
    assert_eq!(CONTROL_CENTER_ATTEMPTS, 24);
    assert_eq!(CONTROL_CENTER_DELAY_MS, 25);
    assert_eq!(CONTROL_CENTER_REASSERT_MS, 75);
}

#[test]
fn cached_canvas_fast_apply_honors_the_master_switch() {
    // Regression: the synchronous pre-position paths (dock press and the
    // UNCLOAKED callback) moved the Start canvas even with native flyout
    // repositioning disabled, because only the queued worker checked
    // `is_enabled()`. The fast apply must refuse before any window work.
    let _serial = serial();
    set_enabled(Some(false));
    assert!(!apply_cached_start_canvas(Anchor {
        left: 900,
        top: 1000,
        right: 960,
        bottom: 1040,
    }));
    set_enabled(None);
    let src = include_str!("../../src/flyout_reposition/workers.rs");
    let start = src
        .find("pub fn apply_cached_start_canvas")
        .expect("fast apply entry point");
    let body = &src[start..start + 400];
    assert!(
        body.contains("if !is_enabled()"),
        "fast apply must check the master switch before touching any window"
    );
}

#[test]
fn cached_search_fast_apply_honors_the_master_switch() {
    let _serial = serial();
    set_enabled(Some(false));
    assert!(!apply_cached_search_window(Anchor {
        left: 900,
        top: 1000,
        right: 960,
        bottom: 1040,
    }));
    set_enabled(None);
}

#[test]
fn cold_search_canvas_is_not_a_panel_and_does_not_stabilize_as_one() {
    // Reboot-cold SearchHost first reports a work-area-sized canvas, then
    // shrinks to the panel. Measured at the canvas size, placement clamps to
    // the (8, 8) corner; the worker must wait for the panel instead.
    assert!(!search_rect_is_panel(1920, 1080, work().width()));
    assert!(!search_rect_is_panel(99, 700, work().width()));
    assert!(!search_rect_is_panel(640, 99, work().width()));
    assert!(search_rect_is_panel(100, 100, work().width()));
    assert!(search_rect_is_panel(640, 724, work().width()));

    let hwnd = 0x1111;
    let canvas = (0, 0, 1920, 1080);
    let panel = (8, 8, 648, 732);
    let mut stability = SearchStability::default();
    // Even two identical canvas samples must not be treated as the panel.
    assert!(!stability.observe(hwnd, canvas, work().width()));
    assert!(!stability.observe(hwnd, canvas, work().width()));
    // First panel sample: size changed, so not yet stable.
    assert!(!stability.observe(hwnd, panel, work().width()));
    // Second consecutive identical panel sample: ready to place/journal.
    assert!(stability.observe(hwnd, panel, work().width()));
}

#[test]
fn search_placement_uses_panel_size_not_the_cold_canvas_size() {
    let anchor = Anchor {
        left: 711,
        top: 1000,
        right: 767,
        bottom: 1040,
    };
    // The bug: measuring the first (canvas) frame clamped Search to (8, 8).
    assert_eq!(
        compute_search_target(anchor, 1920, 1080, work(), DockEdge::Bottom, 96),
        (8, 8)
    );
    // After the shrink, the target comes from the panel size and differs.
    let panel_target = compute_search_target(anchor, 640, 724, work(), DockEdge::Bottom, 96);
    assert_eq!(panel_target, (703, 268));
    assert_ne!(panel_target, (8, 8));
}

#[test]
fn unstable_search_rects_never_become_ready_and_new_hwnd_resets_the_sample() {
    let hwnd = 0x2222;
    let mut stability = SearchStability::default();
    let a = (100, 300, 740, 1024);
    let b = (100, 300, 800, 1024);
    for _ in 0..3 {
        assert!(!stability.observe(hwnd, a, work().width()));
        assert!(!stability.observe(hwnd, b, work().width()));
    }
    assert!(stability.observe(hwnd, b, work().width()));
    // A different window (even with the same rect) needs its own pair.
    assert!(!stability.observe(0x3333, b, work().width()));
    assert!(stability.observe(0x3333, b, work().width()));
}

#[test]
fn search_monitor_action_recomputes_from_current_size_and_waits_on_canvas() {
    let anchor = Anchor {
        left: 711,
        top: 1000,
        right: 767,
        bottom: 1040,
    };
    let panel_target = compute_search_target(anchor, 640, 724, work(), DockEdge::Bottom, 96);
    // Canvas: wait, never move (this is what stranded Search at (8, 8)).
    assert_eq!(
        search_monitor_action((0, 0, 1920, 1080), anchor, work(), DockEdge::Bottom, 96),
        None
    );
    // Animation-sized rect: wait.
    assert_eq!(
        search_monitor_action((0, 0, 50, 50), anchor, work(), DockEdge::Bottom, 96),
        None
    );
    // Panel stranded at the clamped corner: move to the panel-size target.
    assert_eq!(
        search_monitor_action((8, 8, 648, 732), anchor, work(), DockEdge::Bottom, 96),
        Some(panel_target)
    );
    // Panel already at its target: no move (no Start-anchor bounce).
    assert_eq!(
        search_monitor_action(
            (
                panel_target.0,
                panel_target.1,
                panel_target.0 + 640,
                panel_target.1 + 724
            ),
            anchor,
            work(),
            DockEdge::Bottom,
            96
        ),
        None
    );
    // A late resize changes the recomputed target rather than re-applying the
    // frozen one: settle/monitor frames must follow the current size.
    let resized_target = compute_search_target(anchor, 1400, 724, work(), DockEdge::Bottom, 96);
    assert_ne!(resized_target, panel_target);
    assert_eq!(
        search_monitor_action((8, 8, 1408, 732), anchor, work(), DockEdge::Bottom, 96),
        Some(resized_target)
    );
}

/// The Start/Search fast paths take the dock edge from the snapshot the app
/// publishes on every settings reload instead of reading settings.json.
#[test]
fn configured_edge_uses_the_published_snapshot() {
    let _guard = serial();
    set_configured_edge(DockEdge::Left);
    assert_eq!(configured_edge(), DockEdge::Left);
    set_configured_edge(DockEdge::Right);
    assert_eq!(configured_edge(), DockEdge::Right);
}
