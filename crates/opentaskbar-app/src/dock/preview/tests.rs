use super::*;

#[test]
fn invalid_windows_produce_unavailable_thumbnail() {
    let bounds = RECT {
        left: 0,
        top: 0,
        right: 100,
        bottom: 100,
    };
    let item = PreviewItem {
        hwnd: 0,
        pid: std::process::id(),
        title: String::new(),
    };
    assert_eq!(
        register_dwm_thumbnail(std::ptr::null_mut(), &item, bounds),
        0
    );
}

#[test]
fn preview_card_items_match_detects_opened_and_closed_windows() {
    let item = |hwnd: usize, pid: u32| PreviewItem {
        hwnd,
        pid,
        title: String::new(),
    };
    let items = [item(10, 100), item(20, 200), item(30, 300)];
    // Same leading sequence (overflow beyond the shown cards is ignored).
    assert!(preview_card_items_match(&[(10, 100), (20, 200)], &items));
    assert!(preview_card_items_match(&[], &items));
    // A window closed behind the icon, a recycled HWND (same handle, new
    // PID), and more shown cards than current items all count as stale.
    assert!(!preview_card_items_match(&[(10, 100), (99, 900)], &items));
    assert!(!preview_card_items_match(&[(10, 999)], &items));
    assert!(!preview_card_items_match(
        &[(10, 100), (20, 200), (30, 300), (40, 400)],
        &items
    ));
}

#[test]
fn side_preview_sits_beside_the_icon_on_the_main_axis() {
    // Left dock: popup starts at the pill's right edge, vertically centered
    // on the icon (400x200 on a 1920x1080 work area).
    assert_eq!(
        side_preview_origin(400, 200, 500, 80, (1920, 1080), 8, true),
        (80, 400)
    );
    // Right dock: popup ends at the pill's left edge instead.
    assert_eq!(
        side_preview_origin(400, 200, 500, 1840, (1920, 1080), 8, false),
        (1440, 400)
    );
    // Clamped inside the work area at both ends of the main axis.
    assert_eq!(
        side_preview_origin(400, 200, 0, 80, (1920, 1080), 8, true),
        (80, 8)
    );
    assert_eq!(
        side_preview_origin(400, 200, 5000, 5000, (1920, 1080), 8, true),
        (1512, 872)
    );
    assert_eq!(
        side_preview_origin(400, 200, 5000, -50, (1920, 1080), 8, false),
        (8, 872)
    );
}

#[test]
fn preview_anchor_follows_the_dock_axis() {
    let flyouts = include_str!("../flyouts.rs");
    let show = flyouts
        .split("pub(crate) fn show_preview_for_slot")
        .nth(1)
        .expect("preview show")
        .split("preview.show_anchored")
        .next()
        .unwrap_or_default();
    assert!(
        show.contains("layout::is_vertical(edge)"),
        "vertical docks need the side anchor"
    );
    assert!(
        show.contains("preview::PreviewAnchor::BesideIcon {"),
        "vertical preview must anchor beside the icon"
    );
    assert!(
        show.contains("center_y_px: win_y + rest_center_px"),
        "the resting center is the Y coordinate on a vertical dock"
    );
    assert!(
        show.contains("preview::PreviewAnchor::AboveCenter {"),
        "horizontal preview keeps the above-icon anchor"
    );
}

fn three_items() -> Vec<PreviewItem> {
    (1..=3)
        .map(|hwnd| PreviewItem {
            hwnd,
            pid: 1,
            title: String::new(),
        })
        .collect()
}

#[test]
fn reflow_keeps_the_anchor_the_preview_was_opened_with() {
    let items = three_items();
    for anchor in [
        // Left and right docks open beside the icon.
        PreviewAnchor::BesideIcon {
            center_y_px: 500,
            near_x_px: 80,
            to_right: true,
        },
        PreviewAnchor::BesideIcon {
            center_y_px: 500,
            near_x_px: 1840,
            to_right: false,
        },
        // Top and bottom docks open centered above the anchor point.
        PreviewAnchor::AboveCenter {
            center_x_px: 960,
            bottom_y_px: 980,
        },
    ] {
        let (remaining, reflowed) =
            reflow_plan(items.iter(), 1, Some(anchor)).expect("two cards remain");
        assert_eq!(reflowed, anchor);
        assert_eq!(remaining.iter().map(|i| i.hwnd).collect::<Vec<_>>(), [1, 3]);
    }
    let anchor = PreviewAnchor::AboveCenter {
        center_x_px: 960,
        bottom_y_px: 980,
    };
    assert!(reflow_plan(items[..1].iter(), 0, Some(anchor)).is_none());
}

#[test]
fn narrower_reflowed_preview_stays_against_its_anchor() {
    // Secondary monitor to the right of the primary; popup shrinks 600 -> 400.
    let (origin, work) = ((1920, 0), (1920, 1080));
    let at = |anchor, width| anchored_origin(anchor, (width, 200), origin, work, 8);

    let left_dock = PreviewAnchor::BesideIcon {
        center_y_px: 500,
        near_x_px: 2000,
        to_right: true,
    };
    assert_eq!(at(left_dock, 600), (2000, 400));
    assert_eq!(at(left_dock, 400), (2000, 400));

    let right_dock = PreviewAnchor::BesideIcon {
        center_y_px: 500,
        near_x_px: 3760,
        to_right: false,
    };
    assert_eq!(at(right_dock, 600), (3160, 400));
    assert_eq!(
        at(right_dock, 400),
        (3360, 400),
        "right edge stays at the pill"
    );

    let bottom_dock = PreviewAnchor::AboveCenter {
        center_x_px: 2880,
        bottom_y_px: 980,
    };
    assert_eq!(at(bottom_dock, 600), (2580, 780));
    assert_eq!(at(bottom_dock, 400), (2680, 780));
}

#[test]
fn closing_a_card_reflows_through_the_stored_anchor() {
    let src = include_str!("../preview.rs");
    let close = src
        .split("fn close_card_and_reflow(")
        .nth(1)
        .expect("close_card_and_reflow")
        .split("fn handle_lbutton_up(")
        .next()
        .unwrap_or_default();
    assert!(close.contains("reflow_plan("));
    assert!(close.contains("self.show_anchored(&key, &remaining, anchor, self.is_dark)"));
    assert!(src.contains("self.anchor = Some(anchor);"));
}

#[test]
fn overlay_window_stays_inside_screen() {
    assert_eq!(
        position_overlay_window(400, 200, 500, 300, (1920, 1080), 8),
        (300, 100)
    );
    assert_eq!(
        position_overlay_window(400, 200, -100, -50, (1920, 1080), 8),
        (8, 8)
    );
    assert_eq!(
        position_overlay_window(400, 200, 5000, 5000, (1920, 1080), 8),
        (1512, 872)
    );
}

#[test]
fn six_cards_fit_a_1080p_work_area_at_150_percent() {
    let dpi = 1.5_f32;
    let px = |v: f32| (v * dpi).round() as i32;
    let (pad, gap, margin) = (px(OUTER_PAD_DIPS), px(CARD_GAP_DIPS), px(8.0));
    let desired = (px(CARD_W_DIPS), px(CARD_H_DIPS));
    let work_w = 1920;
    let (w, h) = fit_card_size(desired, 6, (work_w, 1080), pad, gap, margin, px(78.0));
    let total_w = pad * 2 + w * 6 + gap * 5;
    assert!(total_w <= work_w - 2 * margin, "{total_w}");
    assert!(w < desired.0 && h < desired.1, "{w}x{h}");
    // Aspect is preserved (within integer rounding).
    let aspect = |(a, b): (i32, i32)| a as f32 / b as f32;
    assert!((aspect((w, h)) - aspect(desired)).abs() < 0.02);
    // The close button (top-right, 22 DIP + 6 DIP inset) still fits on each card.
    assert!(w > px(CLOSE_BTN_DIPS) + px(6.0) * 2);

    // When they already fit, the preferred size is kept unchanged.
    assert_eq!(
        fit_card_size(desired, 2, (work_w, 1080), pad, gap, margin, px(78.0)),
        desired
    );

    let (_, short_h) = fit_card_size((300, 900), 1, (800, 600), 8, 8, 8, 78);
    assert_eq!(short_h + 2 * (8 + 8), 600);
}

#[test]
fn visible_card_count_caps_and_reports_overflow_on_narrow_and_large_sets() {
    assert_eq!(visible_card_count(0, 1920, 8, 8, 8, 96), (0, 0));
    assert_eq!(visible_card_count(6, 1920, 8, 8, 8, 96), (6, 0));
    assert_eq!(visible_card_count(7, 1920, 8, 8, 8, 96), (6, 1));
    assert_eq!(visible_card_count(20, 1920, 8, 8, 8, 96), (6, 14));
    // On a 300px wide work area, 6 cards would shrink below 96px each; reduce count and report overflow.
    let (vis, ov) = visible_card_count(6, 300, 8, 8, 8, 96);
    assert!((1..6).contains(&vis));
    assert_eq!(vis + ov, 6);
}

#[test]
fn peek_timing_matches_reference() {
    assert_eq!(super::super::layout::PREVIEW_GRACE_MS, 100);
    assert_eq!(super::super::layout::PREVIEW_DELAY_MS, 500);
    assert_eq!(super::super::layout::PREVIEW_FADE_MS, 140);
}

/// Regression: the first-hover preview grace must stay a small debounce, far
/// below the old 250 ms that made thumbnails feel late, but never zero so
/// fast pointer sweeps across the dock do not flicker a preview per icon.
#[test]
fn preview_grace_is_short_but_nonzero() {
    const OLD_GRACE_MS: u64 = 250;
    let grace = super::super::layout::PREVIEW_GRACE_MS;
    assert!(grace > 0, "grace must debounce fast sweeps");
    assert!(
        grace <= 120,
        "grace must stay in the responsive 80-120 ms range, got {grace}"
    );
    assert!(
        grace <= OLD_GRACE_MS / 2,
        "grace must be meaningfully below the old {OLD_GRACE_MS} ms, got {grace}"
    );
}

#[test]
fn peek_activation_raises_minimized_and_skips_invalid_targets() {
    let idle = PeekState::default();
    let existing = PeekState {
        target: 0x1001,
        previous: 0x2002,
    };

    // Minimized targets peek like any other window: the caller shows them
    // with `SW_SHOWNOACTIVATE` (never activating) and re-minimizes them when
    // the peek ends, so the plan is a plain raise that tracks the previous
    // foreground window for z-order restoration.
    assert_eq!(
        plan_peek_activation(idle, 0x3003, true, true, 0x2002),
        PeekActivationPlan::RaiseNoActivate {
            next_state: PeekState {
                target: 0x3003,
                previous: 0x2002,
            }
        }
    );
    assert_eq!(
        plan_peek_activation(existing, 0x3003, true, true, 0x2002),
        PeekActivationPlan::RaiseNoActivate {
            next_state: PeekState {
                target: 0x3003,
                previous: 0x2002,
            }
        }
    );

    // Invalid or zero handles are ignored without touching existing state.
    assert_eq!(
        plan_peek_activation(existing, 0, true, false, 0x2002),
        PeekActivationPlan::Skip
    );
    assert_eq!(
        plan_peek_activation(existing, 0x3003, false, false, 0x2002),
        PeekActivationPlan::Skip
    );

    // Non-minimized valid target raises without activation and tracks the
    // unchanged foreground window for z-order restoration.
    assert_eq!(
        plan_peek_activation(idle, 0x1001, true, false, 0x2002),
        PeekActivationPlan::RaiseNoActivate {
            next_state: PeekState {
                target: 0x1001,
                previous: 0x2002,
            }
        }
    );

    // Re-peeking the already active target preserves its original previous window.
    assert_eq!(
        plan_peek_activation(existing, 0x1001, true, false, 0x9999),
        PeekActivationPlan::RaiseNoActivate {
            next_state: existing
        }
    );

    // Switching to another non-minimized card updates the target while keeping
    // the current foreground as the restore target.
    assert_eq!(
        plan_peek_activation(existing, 0x4004, true, false, 0x2002),
        PeekActivationPlan::RaiseNoActivate {
            next_state: PeekState {
                target: 0x4004,
                previous: 0x2002,
            }
        }
    );
}

#[test]
fn card_to_card_hover_preserves_original_pre_peek_foreground() {
    let existing = PeekState {
        target: 0x1001,
        previous: 0x2002,
    };
    // The foreground moved onto the currently peeked window mid-session;
    // `previous` must stay the window that was foreground before the peek
    // session began instead of adopting the peeked target.
    assert_eq!(
        plan_peek_activation(existing, 0x3003, true, false, 0x1001),
        PeekActivationPlan::RaiseNoActivate {
            next_state: PeekState {
                target: 0x3003,
                previous: 0x2002,
            }
        }
    );
    // When the foreground is still the original pre-peek window, it remains
    // the restore target across card-to-card transitions.
    assert_eq!(
        plan_peek_activation(existing, 0x3003, true, false, 0x2002),
        PeekActivationPlan::RaiseNoActivate {
            next_state: PeekState {
                target: 0x3003,
                previous: 0x2002,
            }
        }
    );
    // A session that began on the foreground window itself keeps pointing
    // `previous` at that window, so deactivation stays a no-op.
    assert_eq!(
        plan_peek_activation(
            PeekState {
                target: 0x1001,
                previous: 0x1001,
            },
            0x3003,
            true,
            false,
            0x1001,
        ),
        PeekActivationPlan::RaiseNoActivate {
            next_state: PeekState {
                target: 0x3003,
                previous: 0x1001,
            }
        }
    );
}

#[test]
fn hover_transitions_only_update_peek_when_hovered_card_changes() {
    // Entering a card triggers peek.
    assert_eq!(
        hover_peek_action(true, None, Some(0)),
        HoverPeekAction::PeekCard(0)
    );
    // Moving onto the same card's close button (or back onto its body) keeps
    // `hovered_card == Some(0)` and must NOT re-trigger peek.
    assert_eq!(
        hover_peek_action(true, Some(0), Some(0)),
        HoverPeekAction::None
    );
    // Switching to another card updates peek to the new card.
    assert_eq!(
        hover_peek_action(true, Some(0), Some(1)),
        HoverPeekAction::PeekCard(1)
    );
    // Moving off cards into popup padding deactivates any active peek.
    assert_eq!(
        hover_peek_action(true, Some(1), None),
        HoverPeekAction::Deactivate
    );
    // Staying outside cards does nothing.
    assert_eq!(hover_peek_action(true, None, None), HoverPeekAction::None);
    // When live preview is disabled, no hover transition triggers peek or deactivation.
    assert_eq!(
        hover_peek_action(false, None, Some(0)),
        HoverPeekAction::None
    );
    assert_eq!(
        hover_peek_action(false, Some(0), Some(1)),
        HoverPeekAction::None
    );
    assert_eq!(
        hover_peek_action(false, Some(0), None),
        HoverPeekAction::None
    );
}

#[test]
fn peek_uses_restore_rect_only_for_minimized_windows() {
    // Visible windows peek at their live rect; the restore rect is ignored.
    assert_eq!(
        peek_source_rect(false, (10, 20, 110, 220), (0, 0, 50, 50)),
        Some((10, 20, 110, 220))
    );
    // Minimized windows have no on-screen bounds; peek at the restore rect.
    assert_eq!(
        peek_source_rect(true, (-32000, -32000, -31800, -31700), (30, 40, 330, 540)),
        Some((30, 40, 330, 540))
    );
    // Empty or inverted rects never produce a peek window.
    assert_eq!(
        peek_source_rect(false, (10, 20, 10, 220), (0, 0, 0, 0)),
        None
    );
    assert_eq!(peek_source_rect(true, (0, 0, 9, 9), (5, 5, 5, 9)), None);
}

#[test]
fn peek_copy_is_click_through_and_never_activates_the_source() {
    let src = include_str!("../preview.rs");
    let show_fn = src
        .split("fn show_live_peek(")
        .nth(1)
        .expect("show_live_peek")
        .split("fn hide_live_peek(")
        .next()
        .unwrap_or_default();
    for needle in [
        "WS_EX_LAYERED",
        "WS_EX_TRANSPARENT",
        "WS_EX_NOACTIVATE",
        "SetLayeredWindowAttributes",
        "register_dwm_thumbnail",
        "GetWindowPlacement",
    ] {
        assert!(
            show_fn.contains(needle),
            "peek copy must use {needle} for click-through, non-activating display"
        );
    }
    assert!(
        !show_fn.contains("activate_window") && !show_fn.contains("SW_RESTORE"),
        "peek copy must never activate or restore the source window"
    );
    assert!(
        show_fn.contains("ShowWindow") == false,
        "peek copy visibility comes from SetWindowPos below the popup, not ShowWindow on the source"
    );
}

#[test]
fn click_commit_clears_peek_state_preventing_pre_peek_z_order_rollback() {
    PEEK_FRONT.with(|cell| {
        *cell.borrow_mut() = PeekState {
            target: 0x1001,
            previous: 0x2002,
        };
    });

    // Clicking a card clears tracked peek state before `hide()` runs.
    clear_live_preview_state();
    let remaining = PEEK_FRONT.with(|cell| *cell.borrow());
    assert_eq!(remaining, PeekState::default());
}

#[test]
fn preview_hover_never_activates_window_while_click_still_activates() {
    let src = include_str!("../preview.rs");

    let deactivate_fn = src
        .split("pub fn deactivate_live_preview()")
        .nth(1)
        .expect("deactivate_live_preview")
        .split("pub fn aero_peek_enabled()")
        .next()
        .unwrap_or_default();
    assert!(
        !deactivate_fn.contains("tracker::activate_window"),
        "deactivating live preview must never steal foreground focus"
    );

    let mouse_move_fn = src
        .split("fn handle_mouse_move(")
        .nth(1)
        .expect("handle_mouse_move")
        .split("fn handle_mouse_leave(")
        .next()
        .unwrap_or_default();
    assert!(
        !mouse_move_fn.contains("tracker::activate_window"),
        "hovering a preview card must never call tracker::activate_window or SW_RESTORE"
    );
    assert!(
        mouse_move_fn.contains("hover_peek_action("),
        "handle_mouse_move must route peek updates through hover_peek_action"
    );

    let click_fn = src
        .split("fn handle_lbutton_up(")
        .nth(1)
        .expect("handle_lbutton_up")
        .split("fn handle_mbutton_up(")
        .next()
        .unwrap_or_default();
    let clear_pos = click_fn
        .find("clear_live_preview_state()")
        .expect("click must clear peek state before hide()");
    let hide_pos = click_fn.find("self.hide()").expect("click must hide popup");
    assert!(
        clear_pos < hide_pos,
        "peek state must be cleared before self.hide() to avoid z-order rollback"
    );
    assert!(
        click_fn.contains("GenieWindowAction::Activate")
            && click_fn.contains("tracker::activate_window(target.hwnd)"),
        "explicit card click must still activate/restore the clicked window"
    );
}
