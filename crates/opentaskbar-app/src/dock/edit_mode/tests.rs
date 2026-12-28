use super::*;

const DPIS: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
const EDGES: [DockEdge; 3] = [DockEdge::Bottom, DockEdge::Left, DockEdge::Right];

fn settle(edit: &mut EditMode, ms: u32) {
    for _ in 0..(ms * 120 / 1000) {
        edit.step(1.0 / 120.0, true);
    }
}

#[test]
fn edit_mode_has_no_passive_entry() {
    // Only the hold latch or an explicit latch can enter: there is no
    // external presence input, and the mode is a plain on/off pair.
    let mut session = Session::default();
    assert!(session.mode == Mode::Off);
    assert!(!session.latch_if_due(Instant::now() + HOLD));
    session.latch();
    assert!(session.mode == Mode::Latched);
    session.dismiss();
    assert!(session.mode == Mode::Off && session.hold.is_none());
}

#[test]
fn hold_latches_at_550ms_only() {
    let now = Instant::now();
    let mut session = Session {
        hold: Some(now),
        ..Session::default()
    };
    assert!(!session.latch_if_due(now + Duration::from_millis(549)));
    assert!(session.latch_if_due(now + Duration::from_millis(550)));
    assert!(session.hold.is_none() && session.mode == Mode::Latched);
}

#[test]
fn cancelled_hold_cannot_latch_from_a_stale_timer() {
    let now = Instant::now();
    let mut session = Session {
        hold: Some(now),
        ..Session::default()
    };
    session.dismiss();
    assert!(!session.latch_if_due(now + HOLD));
    assert!(session.mode == Mode::Off);
}

#[test]
fn reserve_target_is_deferred_while_a_gesture_is_down() {
    assert_eq!(reserve_target(true, true, 0.0), 0.0);
    assert_eq!(reserve_target(true, false, 0.0), 1.0);
    // An open slot stays open during later edit drags.
    assert_eq!(reserve_target(true, true, 1.0), 1.0);
    assert_eq!(reserve_target(false, true, 1.0), 0.0);
    assert_eq!(reserve_target(false, false, 1.0), 0.0);
}

#[test]
fn chrome_spring_reverses_with_velocity_continuity_and_parks() {
    let mut edit = EditMode::default();
    assert!(!edit.moving());
    edit.session.latch();
    assert!(edit.moving());
    while edit.chrome.value < 0.5 {
        edit.step(1.0 / 120.0, true);
    }
    edit.session.dismiss();
    let mut velocity = edit.chrome.velocity;
    assert!(velocity > 0.0);
    // The reversal keeps momentum: no reset to zero, no jump (|dv| <= w^2 dt).
    edit.step(1.0 / 120.0, true);
    assert!(edit.chrome.velocity > 0.0);
    velocity = edit.chrome.velocity;
    let mut steps = 0;
    while !edit.chrome.settled_at(0.0) {
        edit.step(1.0 / 120.0, true);
        assert!((edit.chrome.velocity - velocity).abs() < 400.0 / 120.0 * 1.5);
        velocity = edit.chrome.velocity;
        steps += 1;
        assert!(steps <= 72, "chrome spring must settle within 600 ms");
    }
    assert!(!edit.moving());
}

#[test]
fn idle_edit_mode_requests_no_frames() {
    let mut edit = EditMode::default();
    edit.session.latch();
    edit.reserve_goal = 1.0;
    settle(&mut edit, 600);
    assert!(edit.chrome.settled_at(1.0) && edit.reserve.settled_at(1.0));
    assert!(!edit.moving() && edit.removal.is_none());
    assert_eq!(edit.reserve_dips(), DONE_FULL_SPAN);
}

#[test]
fn animations_off_snaps_every_channel() {
    let mut edit = EditMode::default();
    edit.session.latch();
    edit.reserve_goal = 1.0;
    edit.step(1.0 / 60.0, false);
    assert!(!edit.moving());
    assert_eq!((edit.chrome.value, edit.reserve.value), (1.0, 1.0));
}

#[test]
fn done_layout_grows_the_pill_not_the_viewport() {
    let layout = DoneLayout::choose(900.0, 1904.0, false, false);
    assert_eq!(layout, DoneLayout::FULL);
    let mut edit = EditMode {
        layout,
        reserve_goal: 1.0,
        ..EditMode::default()
    };
    edit.step(0.0, false);
    let pill = 900.0 + edit.reserve_dips();
    assert_eq!(pill, 1012.0);
    assert_eq!(pill - edit.reserve_dips(), 900.0);
}

#[test]
fn done_layout_compacts_when_capped() {
    assert_eq!(
        DoneLayout::choose(1880.0, 1904.0, false, false),
        DoneLayout::COMPACT
    );
    assert_eq!(
        DoneLayout::choose(400.0, 1904.0, false, true),
        DoneLayout::COMPACT
    );
    assert_eq!(
        DoneLayout::choose(400.0, 1904.0, true, false),
        DoneLayout::COMPACT
    );
    assert_eq!(DONE_COMPACT_SPAN, 44.0);
}

#[test]
fn window_reserve_applies_to_custom_width() {
    let settings = DockSettings {
        dock_custom_width_dips: Some(900.0),
        ..DockSettings::default()
    };
    let animations = settings.icon_animations;
    let window = |reserve: f32| {
        let metrics = EffectiveMetrics {
            edit_reserve_dips: reserve,
            ..EffectiveMetrics::default()
        };
        compute_window_dips_with_animations(&settings, &animations, 6, 3840.0, &metrics).0
    };
    assert_eq!(window(DONE_FULL_SPAN) - window(0.0), DONE_FULL_SPAN);
    // Still clamped to the monitor.
    assert!(window(10_000.0) <= 3840.0);
}

#[test]
fn badge_never_covers_content_or_leaves_its_clip() {
    let rects = [(51.5, 20.25, 130.0, 64.0), (10.0, 300.0, 54.0, 344.5)];
    for dpi in DPIS {
        for edge in EDGES {
            for rect in rects {
                let axis = layout::axis_for_edge(edge);
                let (main_start, main_end) = axis.main_span(rect);
                let (cross_start, cross_end) = axis.cross_span(rect);
                let badge = Badge::new(rect, edge, 8.0, 1.0, dpi);
                assert!(!badge.hover_only);
                let main = axis.main_coordinate(badge.x, badge.y);
                let cross = if axis == DockAxis::Vertical {
                    badge.x
                } else {
                    badge.y
                };
                let snap = 1.0 / dpi;
                // Seated inside the trailing/inward corner of the item.
                assert!(main >= main_start && main <= main_end);
                assert!(main_end - main <= BADGE_RADIUS + 4.0 + snap);
                let inward = layout::bounce_direction(edge);
                if inward < 0.0 {
                    assert!(cross >= cross_start - snap && cross <= cross_end);
                } else {
                    assert!(cross <= cross_end + snap && cross >= cross_start);
                }
            }
        }
    }
}

#[test]
fn badge_falls_back_inside_the_corner_without_headroom() {
    let rect = (100.0, 20.0, 180.0, 64.0);
    for overhang in [0.0, 3.9] {
        let badge = Badge::new(rect, DockEdge::Bottom, overhang, 1.0, 1.0);
        assert!(badge.hover_only);
        assert!(DockState::hit_rect(Some(rect), badge.x, badge.y));
    }
    assert!(!Badge::new(rect, DockEdge::Bottom, 4.0, 1.0, 1.0).hover_only);
}

#[test]
fn badge_hit_priority_and_target_size() {
    for dpi in DPIS {
        let badge = Badge::new((51.5, 20.25, 130.0, 64.0), DockEdge::Bottom, 8.0, 1.0, dpi);
        assert!(badge.contains(badge.x + 10.9, badge.y));
        assert!(!badge.contains(badge.x + 11.1, badge.y));
        assert!(2.0 * BADGE_HIT_RADIUS * dpi >= 22.0);
        assert!(2.0 * BADGE_RADIUS * dpi >= 14.0);
        assert!(
            !Badge::new((0.0, 0.0, 9.0, 9.0), DockEdge::Bottom, 8.0, 0.0, dpi).contains(0.0, 0.0)
        );
    }
}

#[test]
fn badge_press_is_cancelled_by_travel_not_turned_into_a_drag() {
    let press = Press {
        control: Control::Remove(RemovableItem::Widget("clock".to_owned())),
        x: 50.0,
        y: 20.0,
    };
    assert!(!press.cancelled_by(55.9, 20.0));
    assert!(press.cancelled_by(56.0, 20.0));
    assert!(press.cancelled_by(50.0, 14.0));
}

#[test]
fn dragged_widget_lift_is_mode_independent_and_inward() {
    let sm = ScrollMetrics {
        vp_left: 0.0,
        vp_right: 1000.0,
        max_scroll: 0.0,
        offset: 0.0,
        shell_start_x: 0.0,
        apps_start_x: 0.0,
        right_anchor_x: 0.0,
        widgets_shift: 0.0,
        can_scroll_left: false,
        can_scroll_right: false,
    };
    // Displayed center 140 (pointer 140, grabbed at the center), fully lifted.
    let rect = (60.0, 20.0, 140.0, 60.0);
    let lifted = dragged_widget_rect(
        DockAxis::Horizontal,
        DockEdge::Bottom,
        rect,
        140.0,
        1.0,
        &sm,
    );
    assert_eq!(
        lifted,
        (100.0, 20.0 - EDIT_LIFT_DIPS, 180.0, 60.0 - EDIT_LIFT_DIPS)
    );
    let left = dragged_widget_rect(
        DockAxis::Vertical,
        DockEdge::Left,
        (20.0, 60.0, 60.0, 140.0),
        140.0,
        1.0,
        &sm,
    );
    assert_eq!(left.0, 20.0 + EDIT_LIFT_DIPS);
    // The lift spring scales the elevation: half way, then resting.
    let half = dragged_widget_rect(
        DockAxis::Horizontal,
        DockEdge::Bottom,
        rect,
        140.0,
        0.5,
        &sm,
    );
    assert_eq!(half.1, 20.0 - EDIT_LIFT_DIPS * 0.5);
    let rest = dragged_widget_rect(
        DockAxis::Horizontal,
        DockEdge::Bottom,
        rect,
        100.0,
        0.0,
        &sm,
    );
    assert_eq!(rest, rect);
}

#[test]
fn removal_closes_the_gap_on_the_same_clock_as_the_fade() {
    let start = Instant::now();
    let mut removal = Removal {
        item: RemovableItem::Widget("clock".to_owned()),
        start,
        progress: 0.0,
    };
    assert_eq!(removal.pose(), (1.0, 1.0));
    assert_eq!(removal.gap(90.0, 6.0), 0.0);
    assert!(!removal.advance(start + Duration::from_millis(110), true));
    assert!((removal.gap(90.0, 6.0) - 48.0).abs() < 0.001);
    assert!((removal.pose().0 - 0.825).abs() < 0.001);
    assert!((removal.pose().1 - 0.5).abs() < 0.001);
    assert!(removal.advance(start + Duration::from_millis(220), true));
    assert_eq!(removal.pose(), (0.65, 0.0));
    assert_eq!(removal.gap(90.0, 6.0), 96.0);
    assert!(removal.advance(start, false));
}

#[test]
fn removal_gap_of_the_last_widget_includes_the_lead() {
    let removal = Removal {
        item: RemovableItem::Widget("clock".to_owned()),
        start: Instant::now(),
        progress: 1.0,
    };
    assert_eq!(removal_gap_for(&removal, 90.0, 6.0, 8.0, 1), 104.0);
    assert_eq!(removal_gap_for(&removal, 90.0, 6.0, 8.0, 2), 96.0);
}

#[test]
fn edit_entry_is_localized_in_the_dock_menu() {
    let source = include_str!("../../../../opentaskbar-ui/src/context_menu.rs");
    let compact: String = source.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        compact.contains("dock_edit_enter: loc::Key::DockEditEnter")
            && compact.contains("MENU_EDIT_DOCK, MenuIcon::EditDock, s.dock_edit_enter")
    );
    assert!(compact.contains("MENU_EDIT_DOCK => ContextAction::EditDock"));
}

#[test]
fn mixed_drag_and_removal_survive_a_settings_round_trip() -> std::io::Result<()> {
    let mut settings = DockSettings {
        widget_order: vec!["Audio".into(), "Clock".into(), "Weather".into()],
        ..DockSettings::default()
    };
    settings.set_widget_enabled("clock", true);
    settings.set_widget_enabled("audio", true);
    let visible = ["widget:Audio", layout::TRAY_GROUP_TOKEN, "widget:Clock"].map(String::from);
    let target = drag_reorder_target_centers(
        &[(0.0, 60.0), (66.0, 44.0), (116.0, 80.0)],
        5.0,
        2,
        2,
        REORDER_HYSTERESIS_RATIO,
    );
    assert_eq!(target, 0);
    let order = layout::move_content_token(&[], &visible, &visible[2], target);
    save_widget_order(&mut settings, &order);
    settings.dock_item_order = order;
    remove_widget(&mut settings, &[], "audio");
    let path = std::env::temp_dir().join(format!("otb-edit-mode-{}.json", std::process::id()));
    settings::save_to(&path, &settings)?;
    let loaded = settings::try_load_from(&path)?;
    std::fs::remove_file(path)?;
    assert!(loaded.is_widget_enabled("clock"));
    assert!(!loaded.is_widget_enabled("audio"));
    assert_eq!(
        loaded.dock_item_order,
        [visible[2].clone(), visible[0].clone(), visible[1].clone()]
    );
    assert_eq!(
        layout::apply_widget_order(&["audio", "clock", "weather"], &loaded.widget_order),
        ["clock", "audio", "weather"]
    );
    Ok(())
}

/// The dock menu and edit mode share this: removing an instance chip must not
/// take its siblings off the dock.
#[test]
fn removing_an_instance_chip_keeps_its_siblings() {
    let mut settings = DockSettings::default();
    for id in ["crypto", "stockmarket", "weather", "gitstatus"] {
        settings.set_widget_enabled(id, true);
    }
    settings.set_crypto_watchlist(vec!["BTC".to_owned(), "ETH".to_owned(), "SOL".to_owned()]);
    settings.set_stock_market_extra_symbols(&["NVDA".to_owned(), "AAPL".to_owned()]);
    settings.set_weather_extra_cities(&["Ankara".to_owned(), "Izmir".to_owned()]);
    settings.set_git_status_extra_repo_paths(vec![r"C:\a".to_owned(), r"C:\b".to_owned()]);

    for (widget, ids) in [
        (
            "crypto",
            DockSettings::crypto_instance_ids as fn(&DockSettings) -> Vec<String>,
        ),
        ("stockmarket", DockSettings::stock_market_instance_ids),
        ("weather", DockSettings::weather_instance_ids),
        ("gitstatus", DockSettings::git_status_instance_ids),
    ] {
        let before = ids(&settings);
        assert_eq!(before.len(), 3, "{widget}: {before:?}");
        remove_widget(&mut settings, &[], &before[1]);
        assert_eq!(ids(&settings).len(), 2, "{widget}");
        assert!(settings.is_widget_enabled(widget), "{widget}");
    }
    remove_widget(&mut settings, &[], "weather");
    assert!(!settings.is_widget_enabled("weather"));
}

/// The dock menu calls `remove_widget` and edit mode `apply_item_removal`. Neither may
/// disconnect an account: Settings watches the credential revision for that.
#[test]
fn removing_an_email_chip_keeps_the_account_connected() {
    use crate::widgets::telemetry::{EmailAccountState, EmailProvider};
    let account = |address: &str, provider| EmailAccountSnapshot {
        address: address.to_owned(),
        provider,
        unread_count: Some(1),
        state: EmailAccountState::Available,
        stale: false,
    };
    let accounts = [
        account("first@example.com", EmailProvider::Outlook),
        account("second@example.com", EmailProvider::Outlook),
        account("second@example.com", EmailProvider::Gmail),
    ];
    let chips = |settings: &DockSettings| -> Vec<String> {
        let email = crate::widgets::registry::catalog_widgets()
            .filter(|widget| widget.id == "email" && settings.is_widget_enabled("email"))
            .collect();
        let mut chips =
            crate::widgets::registry::expand_email_dock_instances(email, accounts.len());
        crate::widgets::retain_shown_email_chips(
            &mut chips,
            &accounts,
            &settings.hidden_email_accounts(),
        );
        chips.iter().map(|chip| chip.id.to_string()).collect()
    };
    let mut settings = DockSettings::default();
    settings.set_widget_enabled("email", true);
    let revision = settings.email_credential_revision();
    assert_eq!(chips(&settings), ["email:0", "email:1", "email:2"]);

    remove_widget(&mut settings, &accounts, "email:1");
    assert_eq!(chips(&settings), ["email:0", "email:2"]);
    let stored = serde_json::to_string(&settings).expect("settings serialize");
    assert!(!stored.contains("example.com"), "no address in settings");

    let item = |id: &str| RemovableItem::Widget(id.to_owned());
    assert!(apply_item_removal(
        &mut settings,
        &accounts,
        &item("email:0")
    ));
    assert_eq!(chips(&settings), ["email:2"]);
    assert!(settings.is_widget_enabled("email"));

    // Without another chip left the whole widget goes off.
    remove_widget(&mut settings, &accounts, "email:2");
    assert!(!settings.is_widget_enabled("email"));
    assert_eq!(settings.email_credential_revision(), revision);

    settings.set_widget_enabled("email", true);
    assert_eq!(chips(&settings), ["email:0", "email:1", "email:2"]);

    // An account whose address is not known yet cannot be told apart.
    let unknown = [account("", EmailProvider::Gmail), accounts[0].clone()];
    remove_widget(&mut settings, &unknown, "email:0");
    assert!(!settings.is_widget_enabled("email"));
    assert_eq!(settings.email_credential_revision(), revision);
}

#[test]
fn settings_never_drive_edit_mode_and_edit_drags_keep_merge() {
    let chrome = include_str!("../../../../opentaskbar-settings/src/window_chrome.rs");
    assert!(!chrome.contains("SettingsWindowChanged"));
    let visuals = include_str!("../sync/visuals.rs");
    assert!(visuals.contains("            if let Some(cand) = drag_merge_zone_target("));
    assert!(!visuals.contains("!self.edit.active()\n                && let Some(cand)"));
}

#[test]
fn dropping_an_app_onto_a_group_does_not_open_the_editor() {
    let visuals = include_str!("../sync/visuals.rs");
    let finish_drag = visuals
        .split("pub(crate) fn finish_drag")
        .nth(1)
        .expect("finish_drag exists")
        .split("pub(crate) fn fallback_surface_for")
        .next()
        .expect("finish_drag body");
    assert!(finish_drag.contains("self.merge_slots_into_app_group(drag.idx, target_idx)"));
    assert!(!finish_drag.contains("open_app_group_editor"));
}

fn sample_slot(pinned: bool, running: bool, group_index: Option<usize>) -> DockSlot {
    DockSlot {
        key: "notepad".to_owned(),
        pinned,
        label: "Notepad".to_owned(),
        launch_path: r"C:\Windows\notepad.exe".to_owned(),
        aumid: None,
        icon_source: String::new(),
        icon_candidates: Vec::new(),
        rep_hwnd: running.then_some(101),
        windows: if running {
            vec![PreviewItem {
                hwnd: 101,
                pid: 42,
                title: "Untitled".to_owned(),
            }]
        } else {
            Vec::new()
        },
        is_foreground: false,
        scale: 1.0,
        scale_velocity: 0.0,
        slide_x: 0.0,
        slide_vel_x: 0.0,
        press_scale: 1.0,
        press_vel: 0.0,
        bounce_started: None,
        bounce_kind: BounceKind::Launch,
        open_started: None,
        close_started: None,
        open_duration: Duration::ZERO,
        close_duration: Duration::ZERO,
        indicator_presence: 0.0,
        indicator_presence_vel: 0.0,
        indicator_active: 0.0,
        indicator_active_vel: 0.0,
        attention_started: None,
        attention_active: false,
        attention_dimmed: false,
        alert_badge: 0,
        badge: 0,
        group_index,
        group_members: Vec::new(),
        group_id: group_index.map_or_else(String::new, |index| format!("group-{index}")),
        secondary_icon_source: None,
        icon_key: None,
    }
}

#[test]
fn badge_eligibility_distinguishes_pinned_vs_running_only_apps() {
    let pinned_idle = sample_slot(true, false, None);
    let item = app_slot_removable(&pinned_idle, 2).expect("pinned app must get a remove badge");
    assert_eq!(
        item,
        RemovableItem::PinnedApp {
            slot_index: 2,
            key: "notepad".to_owned(),
            pin_target: r"C:\Windows\notepad.exe".to_owned(),
            running: false,
        }
    );
    assert!(item.collapses_cell());

    let pinned_running = sample_slot(true, true, None);
    let running_item =
        app_slot_removable(&pinned_running, 3).expect("running pinned app must get a remove badge");
    assert!(!running_item.collapses_cell());

    let running_only = sample_slot(false, true, None);
    assert_eq!(
        app_slot_removable(&running_only, 4),
        None,
        "running-only app must never get a remove badge"
    );

    let grouped = sample_slot(true, false, Some(0));
    let group_item =
        app_slot_removable(&grouped, 5).expect("a group tile must get an ungroup remove badge");
    assert_eq!(
        group_item,
        RemovableItem::Group {
            slot_index: 5,
            group_id: "group-0".to_owned(),
            name: "Notepad".to_owned(),
        }
    );
    assert!(group_item.collapses_cell());
    // A group slot without a stable id cannot be ungrouped from the badge.
    let mut id_less = sample_slot(true, false, Some(0));
    id_less.group_id.clear();
    assert_eq!(app_slot_removable(&id_less, 5), None);

    let mut exiting = sample_slot(false, true, None);
    exiting.close_started = Some(Instant::now());
    assert!(exiting.is_exiting());
    assert_eq!(app_slot_removable(&exiting, 6), None);
}

#[test]
fn removing_any_dock_item_persists_across_settings_round_trip() -> std::io::Result<()> {
    let mut settings = DockSettings {
        show_start_button: true,
        show_search_button: true,
        show_task_view_button: true,
        show_notification_center_button: true,
        show_tray_button: true,
        show_recycle_bin: true,
        user_pinned_apps: vec![r"C:\Windows\notepad.exe".to_owned()],
        stack_folders: vec![r"C:\Users\Public\Downloads".to_owned()],
        ..DockSettings::default()
    };
    settings.set_widget_enabled("clock", true);

    assert!(apply_item_removal(
        &mut settings,
        &[],
        &RemovableItem::PinnedApp {
            slot_index: 0,
            key: "notepad".to_owned(),
            pin_target: r"C:\Windows\notepad.exe".to_owned(),
            running: false,
        }
    ));
    assert!(apply_item_removal(
        &mut settings,
        &[],
        &RemovableItem::Shell(ShellButton::Start)
    ));
    assert!(apply_item_removal(
        &mut settings,
        &[],
        &RemovableItem::Shell(ShellButton::Search)
    ));
    assert!(apply_item_removal(
        &mut settings,
        &[],
        &RemovableItem::Shell(ShellButton::TaskView)
    ));
    assert!(apply_item_removal(
        &mut settings,
        &[],
        &RemovableItem::Shell(ShellButton::NotificationCenter)
    ));
    assert!(apply_item_removal(&mut settings, &[], &RemovableItem::Tray));
    assert!(apply_item_removal(
        &mut settings,
        &[],
        &RemovableItem::RecycleBin
    ));
    assert!(apply_item_removal(
        &mut settings,
        &[],
        &RemovableItem::Stack {
            path: r"C:\Users\Public\Downloads".to_owned(),
        }
    ));
    assert!(apply_item_removal(
        &mut settings,
        &[],
        &RemovableItem::Widget("clock".to_owned())
    ));

    let path = std::env::temp_dir().join(format!(
        "otb-edit-mode-remove-all-{}.json",
        std::process::id()
    ));
    settings::save_to(&path, &settings)?;
    let loaded = settings::try_load_from(&path)?;
    std::fs::remove_file(path)?;

    assert!(!loaded.show_start_button);
    assert!(!loaded.show_search_button);
    assert!(!loaded.show_task_view_button);
    assert!(!loaded.show_notification_center_button);
    assert!(!loaded.show_tray_button);
    assert!(!loaded.show_recycle_bin);
    assert!(!loaded.is_widget_enabled("clock"));
    assert_eq!(loaded.stack_folders, Vec::<String>::new());
    assert_eq!(loaded.user_pinned_apps, Vec::<String>::new());
    assert_eq!(loaded.user_unpinned_apps, [r"C:\Windows\notepad.exe"]);
    Ok(())
}

#[test]
fn ungrouping_a_group_tile_keeps_its_apps_on_the_dock() {
    let mut settings = DockSettings {
        app_groups: vec![opentaskbar_core::settings::DockAppGroup {
            id: "tools".to_owned(),
            name: "Tools".to_owned(),
            executable_paths: vec![
                r"C:\Apps\editor.exe".to_owned(),
                r"C:\Apps\calculator.exe".to_owned(),
            ],
        }],
        ..DockSettings::default()
    };
    let removed = RemovableItem::Group {
        slot_index: 0,
        group_id: "tools".to_owned(),
        name: "Tools".to_owned(),
    };
    assert!(apply_item_removal(&mut settings, &[], &removed));
    assert_eq!(settings.app_groups.len(), 0);
    assert!(
        settings
            .user_pinned_apps
            .iter()
            .any(|app| app.eq_ignore_ascii_case(r"C:\Apps\editor.exe"))
    );
    assert!(
        settings
            .user_pinned_apps
            .iter()
            .any(|app| app.eq_ignore_ascii_case(r"C:\Apps\calculator.exe"))
    );
    // Unknown group ids are a no-op instead of a panic.
    assert!(!apply_item_removal(&mut settings, &[], &removed));
}

#[test]
fn done_button_is_never_removable_and_badge_name_is_localized() {
    // Done is a dedicated control distinct from every RemovableItem variant.
    assert_ne!(Control::Done, Control::Remove(RemovableItem::Tray));
    assert_ne!(
        Control::Done,
        Control::Remove(RemovableItem::Shell(ShellButton::Start))
    );
    let chrome_src = include_str!("chrome.rs");
    assert!(
        !chrome_src.contains("done_rect")
            || !chrome_src.contains("Badge::new(done")
                && !chrome_src.contains("Badge::new(v.done_rect"),
        "Done button must never receive a remove badge"
    );

    assert_eq!(
        loc::t(
            loc::Key::DockEditRemoveItem
                .locale("tr-TR")
                .args(&["Başlat"])
        ),
        "Kaldır: Başlat"
    );
    assert_eq!(
        loc::t(
            loc::Key::DockEditRemoveItem
                .locale("en-US")
                .args(&["Start"])
        ),
        "Remove: Start"
    );
    assert_eq!(
        loc::t(
            loc::Key::DockEditUngroupItem
                .locale("en-US")
                .args(&["Tools"])
        ),
        "Ungroup: Tools"
    );
    assert_ne!(widget_accessible_name("clock"), "");
    assert_ne!(widget_accessible_name("weather:1"), "");
}
