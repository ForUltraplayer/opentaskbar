use super::{
    ContextAction, MENU_CONTROL_CENTER, MENU_EDIT_DOCK, MENU_EXIT, MENU_FOCUS_MODE,
    MENU_NOTIFICATION_CENTER, MENU_RESTORE, MENU_SEARCH, MENU_SETTINGS, MENU_SHOW_DESKTOP,
    MENU_STACK_ADD_CUSTOM, MENU_TASKMGR, MENU_TRAY_OVERFLOW, MENU_WIDGET_REMOVE,
    MENU_WIDGET_SETTINGS, MenuEntry, MenuIcon, STACK_MENU_ADD, STACK_MENU_MANAGE, STACK_MENU_OPEN,
    STACK_MENU_REMOVE, WidgetContextAction, build_dock_menu_entries, folder_stack_menu_entries,
    invalidate_stale_jump_lists, jump_list_key, map_context_action, map_widget_context_action,
    widget_menu_entries,
};
use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;

#[test]
fn jump_list_cache_keys_use_one_captured_taskbar_generation() {
    let first_generation = jump_list_key(42, r"C:\Apps\Browser.lnk", 7);
    let same_generation = jump_list_key(42, r"C:\Apps\Browser.lnk", 7);
    let after_explorer_restart = jump_list_key(42, r"C:\Apps\Browser.lnk", 8);

    assert_eq!(first_generation, same_generation);
    assert_ne!(first_generation, after_explorer_restart);
}

#[test]
fn jump_list_cache_discards_entries_from_an_old_taskbar_generation() {
    use super::{CachedJumpList, JumpListCacheEntry};
    use crate::platform::jumplist::{ApplicationJumpList, JumpListStatus};
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Instant;

    let list = ApplicationJumpList {
        session_id: i64::MAX,
        status: JumpListStatus::Empty,
        groups: Vec::new(),
    };
    let mut cache = HashMap::from([(
        "old-generation".to_owned(),
        JumpListCacheEntry {
            list: Arc::new(CachedJumpList { list }),
            expires_at: Instant::now() + std::time::Duration::from_secs(30),
            last_used: Instant::now(),
            taskbar_generation: 7,
        },
    )]);

    invalidate_stale_jump_lists(&mut cache, 8);

    assert!(cache.is_empty());
}

#[test]
fn wait_for_pending_jump_list_wakes_immediately_when_guard_drops() {
    use super::{JumpListPendingGuard, jump_list_pending, wait_for_pending_jump_list};
    use std::time::{Duration, Instant};

    let key = "test-pending-wake-immediate".to_owned();
    jump_list_pending()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key.clone());

    let guard_key = key.clone();
    let releaser = std::thread::spawn(move || {
        let _guard = JumpListPendingGuard(guard_key);
        std::thread::sleep(Duration::from_millis(25));
    });

    let started = Instant::now();
    wait_for_pending_jump_list(&key, Duration::from_secs(2));
    let elapsed = started.elapsed();
    let _ = releaser.join();

    assert!(
        elapsed < Duration::from_millis(500),
        "wait_for_pending_jump_list should wake on guard drop, took {elapsed:?}"
    );
    assert!(
        !jump_list_pending()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&key)
    );
}

#[test]
fn wait_for_pending_jump_list_respects_budget_when_worker_is_slow() {
    use super::{JumpListPendingGuard, jump_list_pending, wait_for_pending_jump_list};
    use std::time::{Duration, Instant};

    let key = "test-pending-budget-cap".to_owned();
    jump_list_pending()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key.clone());
    let _guard = JumpListPendingGuard(key.clone());

    let started = Instant::now();
    wait_for_pending_jump_list(&key, Duration::from_millis(30));
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_millis(300),
        "wait_for_pending_jump_list should return promptly when budget expires, took {elapsed:?}"
    );
}

#[test]
fn dock_menu_places_extra_entries_in_quick_access_and_keeps_exit_last() {
    let settings = DockSettings::default();
    let extra_one_id = 9001;
    let extra_two_id = 9002;
    let entries = build_dock_menu_entries(
        &settings,
        vec![
            MenuEntry::item(extra_one_id, MenuIcon::Monitor, "Quick action"),
            MenuEntry::item(extra_two_id, MenuIcon::Folder, "Files"),
        ],
    );

    // MENU_EXIT must always be the very last entry, isolated by a separator.
    assert!(
        matches!(
            entries.last(),
            Some(MenuEntry::Item {
                id,
                icon: MenuIcon::Power,
                destructive: true,
                ..
            }) if *id == MENU_EXIT
        ),
        "expected destructive MENU_EXIT last"
    );
    assert!(
        matches!(entries.get(entries.len() - 2), Some(MenuEntry::Separator)),
        "expected separator immediately before MENU_EXIT"
    );

    let extra_one_idx = entries
        .iter()
        .position(|e| matches!(e, MenuEntry::Item { id, .. } if *id == extra_one_id))
        .expect("first extra entry");
    let extra_two_idx = entries
        .iter()
        .position(|e| matches!(e, MenuEntry::Item { id, .. } if *id == extra_two_id))
        .expect("second extra entry");
    let profiles_idx = entries
        .iter()
        .position(|e| {
            matches!(
                e,
                MenuEntry::Submenu {
                    icon: MenuIcon::Layers,
                    label,
                    ..
                } if *label == loc::t("Profiles")
            )
        })
        .expect("profiles submenu");
    let settings_idx = entries
        .iter()
        .position(|e| matches!(e, MenuEntry::Item { id, .. } if *id == MENU_SETTINGS))
        .expect("settings entry");
    let search_idx = entries
        .iter()
        .position(|e| matches!(e, MenuEntry::Item { id, .. } if *id == MENU_SEARCH))
        .expect("search entry");
    let notif_idx = entries
        .iter()
        .position(|e| matches!(e, MenuEntry::Item { id, .. } if *id == MENU_NOTIFICATION_CENTER))
        .expect("notification center entry");
    let first_sep_idx = entries
        .iter()
        .position(|e| matches!(e, MenuEntry::Separator))
        .expect("extra separator");

    // Extra entries lead before the first separator; Dock & Workspace (Profiles, FolderStacks,
    // FocusMode, Settings) come above Quick System Access (Search, Control Center, Notifications).
    assert_eq!(extra_one_idx, 0);
    assert_eq!(extra_two_idx, 1);
    assert!(extra_two_idx < first_sep_idx);
    assert!(first_sep_idx < profiles_idx);
    assert!(profiles_idx < settings_idx);
    assert!(settings_idx < search_idx);
    assert!(search_idx < notif_idx);

    // 4 separators when extra entries are present (3 in base menu).
    let sep_count = entries
        .iter()
        .filter(|e| matches!(e, MenuEntry::Separator))
        .count();
    assert_eq!(sep_count, 4);

    // MENU_RESTORE uses the dedicated RestoreWindowsTaskbar key, and base menu also keeps Exit last.
    let restore_label = entries
        .iter()
        .find_map(|e| match e {
            MenuEntry::Item { id, label, .. } if *id == MENU_RESTORE => Some(label.as_str()),
            _ => None,
        })
        .expect("restore taskbar entry");
    assert_eq!(restore_label, loc::t("RestoreWindowsTaskbar"));

    let base = build_dock_menu_entries(&settings, Vec::new());
    assert!(matches!(
        base.last(),
        Some(MenuEntry::Item {
            id,
            destructive: true,
            ..
        }) if *id == MENU_EXIT
    ));
    assert!(matches!(
        base.get(base.len() - 2),
        Some(MenuEntry::Separator)
    ));
}

#[test]
fn dock_menu_assigns_distinct_icons_to_notifications_taskmgr_focus_and_profiles() {
    let entries = build_dock_menu_entries(&DockSettings::default(), Vec::new());
    let icon_for_id = |target: u32| -> MenuIcon {
        entries
            .iter()
            .find_map(|e| match e {
                MenuEntry::Item { id, icon, .. } if *id == target => Some(*icon),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing menu item {target}"))
    };
    let notif_icon = icon_for_id(MENU_NOTIFICATION_CENTER);
    let taskmgr_icon = icon_for_id(MENU_TASKMGR);
    let focus_icon = icon_for_id(MENU_FOCUS_MODE);
    let profiles_icon = entries
        .iter()
        .find_map(|e| match e {
            MenuEntry::Submenu { icon, label, .. } if *label == loc::t("Profiles") => Some(*icon),
            _ => None,
        })
        .expect("profiles submenu");

    assert_eq!(notif_icon, MenuIcon::Bell);
    assert_eq!(taskmgr_icon, MenuIcon::Activity);
    assert_eq!(focus_icon, MenuIcon::Focus);
    assert_eq!(profiles_icon, MenuIcon::Layers);

    let icons = [notif_icon, taskmgr_icon, focus_icon, profiles_icon];
    for i in 0..icons.len() {
        for j in (i + 1)..icons.len() {
            assert_ne!(icons[i], icons[j], "duplicate menu icon at ({i}, {j})");
        }
    }

    // Only Task Manager uses MenuIcon::Activity in the dock menu.
    let activity_ids: Vec<u32> = entries
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item {
                id,
                icon: MenuIcon::Activity,
                ..
            } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(activity_ids, vec![MENU_TASKMGR]);

    assert_eq!(
        map_context_action(MENU_CONTROL_CENTER),
        ContextAction::ControlCenter
    );
    assert_eq!(
        map_context_action(MENU_NOTIFICATION_CENTER),
        ContextAction::Notifications
    );
    assert_eq!(map_context_action(MENU_EDIT_DOCK), ContextAction::EditDock);

    // Sanity-check key items across groups exist in order.
    let ordered_ids: Vec<u32> = entries
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(
        ordered_ids,
        vec![
            MENU_FOCUS_MODE,
            MENU_EDIT_DOCK,
            MENU_SETTINGS,
            MENU_SEARCH,
            MENU_CONTROL_CENTER,
            MENU_NOTIFICATION_CENTER,
            MENU_TRAY_OVERFLOW,
            MENU_TASKMGR,
            MENU_SHOW_DESKTOP,
            MENU_RESTORE,
            MENU_EXIT,
        ]
    );
}

#[test]
fn folder_stack_context_menu_and_dock_submenu_expose_add_and_destructive_remove() {
    assert_eq!(
        map_context_action(MENU_STACK_ADD_CUSTOM),
        ContextAction::AddCustomFolderStack
    );
    let entries = build_dock_menu_entries(&DockSettings::default(), Vec::new());
    let stack_submenu = entries
        .iter()
        .find_map(|e| match e {
            MenuEntry::Submenu { label, items, .. } if *label == loc::t("FolderStacks") => {
                Some(items)
            }
            _ => None,
        })
        .expect("FolderStacks submenu");
    assert!(stack_submenu.iter().any(|e| matches!(
        e,
        MenuEntry::Item {
            id,
            icon: MenuIcon::Plus,
            ..
        } if *id == MENU_STACK_ADD_CUSTOM
    )));

    let stack_menu = folder_stack_menu_entries("Projects");
    assert!(matches!(
        stack_menu.first(),
        Some(MenuEntry::Item {
            id,
            icon: MenuIcon::Folder,
            label,
            ..
        }) if *id == STACK_MENU_OPEN && label.contains("Projects")
    ));
    assert!(stack_menu.iter().any(|e| matches!(
        e,
        MenuEntry::Item {
            id,
            icon: MenuIcon::Plus,
            ..
        } if *id == STACK_MENU_ADD
    )));
    assert!(stack_menu.iter().any(|e| matches!(
        e,
        MenuEntry::Item {
            id,
            icon: MenuIcon::Settings,
            ..
        } if *id == STACK_MENU_MANAGE
    )));
    assert!(matches!(
        stack_menu.last(),
        Some(MenuEntry::Item {
            id,
            icon: MenuIcon::Trash,
            destructive: true,
            ..
        }) if *id == STACK_MENU_REMOVE
    ));
    assert!(matches!(
        stack_menu.get(stack_menu.len() - 2),
        Some(MenuEntry::Separator)
    ));
}

#[test]
fn widget_context_menu_exposes_open_settings_above_remove() {
    let settings = DockSettings::default();
    let entries = widget_menu_entries("clock", None, &[], None, false, false, &settings);

    let settings_idx = entries
        .iter()
        .position(|e| {
            matches!(
                e,
                MenuEntry::Item {
                    id,
                    icon: MenuIcon::Settings,
                    ..
                } if *id == MENU_WIDGET_SETTINGS
            )
        })
        .expect("widget settings menu item");
    let remove_idx = entries
        .iter()
        .position(|e| {
            matches!(
                e,
                MenuEntry::Item {
                    id,
                    destructive: true,
                    ..
                } if *id == MENU_WIDGET_REMOVE
            )
        })
        .expect("remove widget menu item");

    assert_eq!(settings_idx, 0, "widget settings should appear at the top");
    assert!(settings_idx < remove_idx);
    assert_eq!(
        map_widget_context_action(MENU_WIDGET_SETTINGS),
        WidgetContextAction::OpenSettings
    );

    // Dock-only items (Profiles/Focus/Quick settings/Task Manager/Show
    // desktop/Restore...) must not leak into the widget menu; only the
    // dock-wide Quit action stays.
    let ids: Vec<u32> = entries
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    for dock_only in [
        MENU_FOCUS_MODE,
        MENU_SEARCH,
        MENU_CONTROL_CENTER,
        MENU_NOTIFICATION_CENTER,
        MENU_TRAY_OVERFLOW,
        MENU_TASKMGR,
        MENU_SHOW_DESKTOP,
        MENU_SETTINGS,
    ] {
        assert!(
            !ids.contains(&dock_only),
            "widget menu must not contain dock-only item {dock_only}"
        );
    }
    assert!(
        !ids.contains(&MENU_RESTORE),
        "widget menu must not contain dock-only Restore"
    );
    assert!(ids.contains(&MENU_EXIT), "widget menu keeps Quit");
    assert!(!ids.contains(&super::MENU_ISLAND_TOGGLE_DETAILS));
    assert!(!ids.contains(&super::MENU_ISLAND_TOGGLE_PIN));
}

#[test]
fn island_widget_menu_exposes_details_and_pin_in_both_states() {
    use super::{MENU_ISLAND_TOGGLE_DETAILS, MENU_ISLAND_TOGGLE_PIN};

    let mut settings = DockSettings::default();
    for expanded in [false, true] {
        for pinned in [false, true] {
            settings.set_dynamic_island_pinned(pinned);
            let entries = widget_menu_entries(
                "battery",
                None,
                &[],
                Some(expanded),
                false,
                false,
                &settings,
            );
            let details_label = loc::t(if expanded {
                "DynamicIslandCollapse"
            } else {
                "DynamicIslandExpand"
            });
            let pin_label = loc::t("DynamicIslandPin");
            let pin_label = if pinned {
                format!("✓ {pin_label}")
            } else {
                pin_label
            };
            assert!(entries.iter().any(|entry| matches!(
                entry,
                MenuEntry::Item { id, label, .. }
                    if *id == MENU_ISLAND_TOGGLE_DETAILS && *label == details_label
            )));
            assert!(entries.iter().any(|entry| matches!(
                entry,
                MenuEntry::Item { id, label, .. }
                    if *id == MENU_ISLAND_TOGGLE_PIN && *label == pin_label
            )));
        }
    }
    assert_eq!(
        map_widget_context_action(MENU_ISLAND_TOGGLE_DETAILS),
        WidgetContextAction::ToggleIslandDetails
    );
    assert_eq!(
        map_widget_context_action(MENU_ISLAND_TOGGLE_PIN),
        WidgetContextAction::ToggleIslandPin
    );
}

#[test]
fn native_commands_keep_their_original_ids_and_internal_separators() {
    use super::{APP_NATIVE_MENU_ID_BASE, remap_app_native_entries};
    let mut next_id = APP_NATIVE_MENU_ID_BASE;
    let mut commands = std::collections::HashMap::new();
    let items = remap_app_native_entries(
        vec![
            MenuEntry::item(1, MenuIcon::Terminal, "Restore"),
            MenuEntry::Separator,
            MenuEntry::item(2, MenuIcon::None, "Options"),
        ],
        &mut next_id,
        &mut commands,
    );
    let [
        MenuEntry::Item { id: first, .. },
        MenuEntry::Separator,
        MenuEntry::Item { id: second, .. },
    ] = items.as_slice()
    else {
        panic!("expected two commands separated by a divider");
    };
    assert_eq!(*first, APP_NATIVE_MENU_ID_BASE);
    assert!(*first > 1000);
    assert_eq!(commands.get(first), Some(&1));
    assert_eq!(commands.get(second), Some(&2));
}

#[test]
fn app_context_menu_sections_keep_fixed_bottom_order_and_omit_empty_top() {
    use super::{
        APP_MENU_ADMIN, APP_MENU_CLOSE, APP_MENU_CREATE_GROUP, APP_MENU_MINIMIZE,
        APP_MENU_NEW_WINDOW, APP_MENU_RENAME_GROUP, APP_MENU_RESTORE, APP_MENU_TERMINATE,
        APP_MENU_TOGGLE_PIN, APP_NATIVE_MENU_ID_BASE, JUMPLIST_ID_BASE,
        build_app_context_menu_sections, remap_app_native_entries,
    };
    use std::collections::HashMap;

    // Running & visible & unpinned with no app-specific items: top is empty, bottom has 7 items.
    let (top_empty, bottom_running) =
        build_app_context_menu_sections(Vec::new(), Vec::new(), false, true, false, false);
    assert!(top_empty.is_empty());
    let bottom_ids: Vec<u32> = bottom_running
        .iter()
        .map(|entry| match entry {
            MenuEntry::Item { id, .. } => *id,
            other => panic!("expected flat item in fixed bottom section, got {other:?}"),
        })
        .collect();
    assert_eq!(
        bottom_ids,
        vec![
            APP_MENU_NEW_WINDOW,
            APP_MENU_ADMIN,
            APP_MENU_TOGGLE_PIN,
            APP_MENU_CREATE_GROUP,
            APP_MENU_MINIMIZE,
            APP_MENU_CLOSE,
            APP_MENU_TERMINATE,
        ]
    );
    // Minimized running app offers Restore instead of Minimize.
    let (_, bottom_minimized) =
        build_app_context_menu_sections(Vec::new(), Vec::new(), false, true, true, false);
    assert!(
        bottom_minimized
            .iter()
            .any(|entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_RESTORE))
    );
    assert!(
        !bottom_minimized
            .iter()
            .any(|entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_MINIMIZE))
    );
    // A group slot offers Rename group instead of Create group.
    let (_, bottom_group) =
        build_app_context_menu_sections(Vec::new(), Vec::new(), true, true, false, true);
    assert!(
        bottom_group.iter().any(
            |entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_RENAME_GROUP)
        )
    );
    assert!(
        !bottom_group.iter().any(
            |entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_CREATE_GROUP)
        )
    );
    // Pin label dynamically reflects pinned state, and Terminate stays destructive.
    assert!(matches!(
        &bottom_running[2],
        MenuEntry::Item { label, .. } if *label == loc::t("PinApplication")
    ));
    assert!(matches!(
        &bottom_running[6],
        MenuEntry::Item {
            destructive: true,
            ..
        }
    ));

    // Not running & pinned: bottom has exact 4 items (no Minimize / Close / Terminate) and shows Unpin.
    let (_, bottom_stopped) =
        build_app_context_menu_sections(Vec::new(), Vec::new(), true, false, false, false);
    let stopped_ids: Vec<u32> = bottom_stopped
        .iter()
        .map(|entry| match entry {
            MenuEntry::Item { id, .. } => *id,
            other => panic!("expected flat item in fixed bottom section, got {other:?}"),
        })
        .collect();
    assert_eq!(
        stopped_ids,
        vec![
            APP_MENU_NEW_WINDOW,
            APP_MENU_ADMIN,
            APP_MENU_TOGGLE_PIN,
            APP_MENU_CREATE_GROUP,
        ]
    );
    assert!(matches!(
        &bottom_stopped[2],
        MenuEntry::Item { label, .. } if *label == loc::t("Unpin")
    ));

    // With Jump List + filtered native submenu: top preserves order with a single separator
    // between them and preserves nested submenus without flattening.
    let mut next_id = APP_NATIVE_MENU_ID_BASE;
    let mut commands = HashMap::new();
    let native = remap_app_native_entries(
        vec![MenuEntry::submenu(
            MenuIcon::None,
            "Tools",
            vec![MenuEntry::item(42, MenuIcon::None, "Console")],
        )],
        &mut next_id,
        &mut commands,
    );
    let jump = vec![
        MenuEntry::item(JUMPLIST_ID_BASE, MenuIcon::None, "Store"),
        MenuEntry::submenu(
            MenuIcon::Layers,
            "Recently Played",
            vec![MenuEntry::item(
                JUMPLIST_ID_BASE + 1,
                MenuIcon::None,
                "Hades",
            )],
        ),
    ];
    let (top, _) = build_app_context_menu_sections(jump, native, true, true, false, false);
    assert_eq!(top.len(), 4);
    assert!(matches!(&top[0], MenuEntry::Item { label, .. } if label == "Store"));
    assert!(matches!(&top[1], MenuEntry::Submenu { label, .. } if label == "Recently Played"));
    assert!(matches!(&top[2], MenuEntry::Separator));
    assert!(
        matches!(&top[3], MenuEntry::Submenu { label, items, .. } if label == "Tools" && items.len() == 1)
    );
    assert_eq!(commands.get(&APP_NATIVE_MENU_ID_BASE), Some(&42));
}
