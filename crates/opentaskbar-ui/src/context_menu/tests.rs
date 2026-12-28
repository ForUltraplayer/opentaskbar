use super::*;
use super::{
    ContextAction, MENU_CONTROL_CENTER, MENU_EDIT_DOCK, MENU_EXIT, MENU_FOCUS_MODE, MENU_NEW_GROUP,
    MENU_NOTIFICATION_CENTER, MENU_RESTORE, MENU_SEARCH, MENU_SETTINGS, MENU_SHOW_DESKTOP,
    MENU_STACK_ADD_CUSTOM, MENU_TASKMGR, MENU_TRAY_OVERFLOW, MENU_WIDGET_REMOVE,
    MENU_WIDGET_SETTINGS, MenuEntry, MenuIcon, STACK_MENU_ADD, STACK_MENU_MANAGE, STACK_MENU_OPEN,
    STACK_MENU_REMOVE, WidgetContextAction, build_dock_menu_entries, folder_stack_menu_entries,
    map_context_action, map_widget_context_action, widget_menu_entries,
};
use opentaskbar_core::settings::DockSettings;

#[test]
fn profile_removal_is_direct_and_preserves_the_original_inactive_index() {
    use opentaskbar_core::settings::DockProfile;
    let settings = DockSettings {
        active_profile: Some("WORK".into()),
        profiles: ["work", "home"]
            .map(|name| DockProfile {
                name: name.into(),
                ..Default::default()
            })
            .to_vec(),
        ..Default::default()
    };
    let entries = build_dock_menu_entries(&settings, vec![]);
    let items = entries
        .iter()
        .find_map(|entry| match entry {
            MenuEntry::Submenu {
                icon: MenuIcon::Profile,
                items,
                ..
            } => Some(items),
            _ => None,
        })
        .unwrap();
    assert!(
        !items
            .iter()
            .any(|entry| matches!(entry, MenuEntry::Submenu { .. }))
    );
    let deletions: Vec<_> = items
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item {
                id,
                label,
                destructive: true,
                ..
            } => Some((*id, label.as_ref())),
            _ => None,
        })
        .collect();
    assert_eq!(deletions, [(MENU_PROFILE_DELETE_BASE + 1, "home")]);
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
                    icon: MenuIcon::Profile,
                    label,
                    ..
                } if *label == loc::t(loc::Key::Profiles)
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

    // Extra entries lead before the first separator; dock and organization actions
    // come above Quick System Access (Search, Control Center, Notifications).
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
            MenuEntry::Item { id, label, .. } if *id == MENU_RESTORE => Some(label.as_ref()),
            _ => None,
        })
        .expect("restore taskbar entry");
    assert_eq!(restore_label, loc::t(loc::Key::RestoreWindowsTaskbar));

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
            MenuEntry::Submenu { icon, label, .. } if *label == loc::t(loc::Key::Profiles) => {
                Some(*icon)
            }
            _ => None,
        })
        .expect("profiles submenu");

    assert_eq!(notif_icon, MenuIcon::Bell);
    assert_eq!(taskmgr_icon, MenuIcon::Activity);
    assert_eq!(focus_icon, MenuIcon::Focus);
    assert_eq!(profiles_icon, MenuIcon::Profile);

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
    assert_eq!(map_context_action(MENU_NEW_GROUP), ContextAction::NewGroup);

    assert!(entries.iter().any(|entry| matches!(entry,
        MenuEntry::Item { id, icon: MenuIcon::Plus, .. } if *id == MENU_NEW_GROUP
    )));
    assert!(!entries.iter().any(|entry| matches!(entry,
        MenuEntry::Submenu { label, .. } if *label == loc::t(loc::Key::AppGroups)
    )));
    assert!(entries.iter().any(|entry| matches!(
        entry,
        MenuEntry::Submenu { label, .. } if *label == loc::t(loc::Key::FolderStacks)
    )));
    assert!(entries.iter().any(|entry| matches!(
        entry,
        MenuEntry::Item { id, .. } if *id == MENU_EDIT_DOCK
    )));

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
            MENU_NEW_GROUP,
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
fn existing_groups_are_listed_for_management_and_app_assignment() {
    use super::{
        APP_MENU_ADD_GROUP_BASE, AppContextAction, ContextAction, MENU_GROUP_EDIT_BASE,
        build_app_context_menu_sections,
    };
    use opentaskbar_core::settings::{DockAppGroup, DockSettings};

    let group = DockAppGroup {
        id: "creative".into(),
        name: "Creative apps".into(),
        executable_paths: vec!["C:\\Apps\\Editor.exe".into()],
    };
    let settings = DockSettings {
        app_groups: vec![group.clone()],
        ..DockSettings::default()
    };
    let entries = build_dock_menu_entries(&settings, Vec::new());
    let group_menu = entries
        .iter()
        .find_map(|entry| match entry {
            MenuEntry::Submenu { label, items, .. } if *label == loc::t(loc::Key::AppGroups) => {
                Some(items)
            }
            _ => None,
        })
        .expect("app groups menu");
    assert!(group_menu.iter().any(|entry| matches!(
        entry,
        MenuEntry::Item { id, label, .. }
            if *id == MENU_GROUP_EDIT_BASE && label == "Creative apps"
    )));
    assert_eq!(
        super::dock_menu_identity_action(MENU_GROUP_EDIT_BASE, &[], &[], &["grp-1".to_owned()]),
        Some(ContextAction::EditAppGroup {
            index: 0,
            id: "grp-1".to_owned()
        })
    );
    assert_eq!(
        super::dock_menu_identity_action(MENU_PROFILE_APPLY_BASE, &["Work".to_owned()], &[], &[]),
        Some(ContextAction::ApplyProfile {
            index: 0,
            name: "Work".to_owned()
        })
    );
    assert_eq!(
        super::dock_menu_identity_action(
            MENU_STACK_REMOVE_BASE,
            &[],
            &[r"C:\Temp\Docs".to_owned()],
            &[]
        ),
        Some(ContextAction::RemoveStack {
            index: 0,
            path: r"C:\Temp\Docs".to_owned()
        })
    );
    assert_eq!(
        super::map_context_action(MENU_GROUP_EDIT_BASE),
        ContextAction::None
    );

    let (_, app_actions) = build_app_context_menu_sections(
        Vec::new(),
        Vec::new(),
        true,
        false,
        false,
        false,
        std::slice::from_ref(&group),
        None,
    );
    assert!(app_actions.iter().any(|entry| matches!(
        entry,
        MenuEntry::Submenu { label, items, .. }
            if *label == loc::t(loc::Key::AppGroups)
                && items.iter().any(|item| matches!(
                    item,
                    MenuEntry::Item { id, label, .. }
                        if *id == APP_MENU_ADD_GROUP_BASE && label == "Creative apps"
                ))
    )));
    assert_eq!(
        super::app_menu_add_group_action(APP_MENU_ADD_GROUP_BASE, &["grp-1".to_owned()]),
        Some(AppContextAction::AddToGroup {
            index: 0,
            id: "grp-1".to_owned()
        })
    );
    assert_eq!(
        super::app_menu_add_group_action(APP_MENU_ADD_GROUP_BASE - 1, &["grp-1".to_owned()]),
        None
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
        .find_map(|entry| match entry {
            MenuEntry::Submenu { label, items, .. } if *label == loc::t(loc::Key::FolderStacks) => {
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
fn screenshot_widget_context_menu_exposes_capture_modes() {
    let settings = DockSettings::default();
    let entries = widget_menu_entries(
        "screenshot",
        None,
        &[],
        None,
        false,
        false,
        &settings,
        "Screenshot: Settings",
    );

    let ids: Vec<u32> = entries
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert!(ids.starts_with(&[
        MENU_SCREENSHOT_INSTANT,
        MENU_SCREENSHOT_RECORD,
        MENU_SCREENSHOT_SNIP,
    ]));
    assert!(matches!(entries.get(3), Some(MenuEntry::Separator)));
    assert_eq!(
        map_widget_context_action(MENU_SCREENSHOT_INSTANT),
        WidgetContextAction::ScreenshotInstant
    );
    assert_eq!(
        map_widget_context_action(MENU_SCREENSHOT_RECORD),
        WidgetContextAction::ScreenshotRecord
    );
    assert_eq!(
        map_widget_context_action(MENU_SCREENSHOT_SNIP),
        WidgetContextAction::ScreenshotSnip
    );
}

#[test]
fn widget_context_menu_exposes_open_settings_above_remove() {
    let settings = DockSettings::default();
    let entries = widget_menu_entries(
        "clock",
        None,
        &[],
        None,
        false,
        false,
        &settings,
        "Clock: Settings",
    );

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
    // desktop/Restore/Quit...) must not leak into the widget menu.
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
        MENU_EXIT,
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
                "Battery: Settings",
            );
            let details_label = loc::t(if expanded {
                "DynamicIslandCollapse"
            } else {
                "DynamicIslandExpand"
            });
            let pin_label = loc::t(loc::Key::DynamicIslandPin);
            let pin_label = if pinned {
                format!("✓ {pin_label}")
            } else {
                pin_label.to_owned()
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
fn a_window_that_must_not_be_ended_keeps_close_but_loses_end_task() {
    use super::{
        APP_MENU_CLOSE, APP_MENU_TERMINATE, build_app_context_menu_sections, remove_terminate_entry,
    };

    let (_, mut bottom) = build_app_context_menu_sections(
        Vec::new(),
        Vec::new(),
        false,
        true,
        false,
        false,
        &[],
        None,
    );
    let count = bottom.len();
    remove_terminate_entry(&mut bottom);
    let offers = |wanted: u32| {
        bottom
            .iter()
            .any(|entry| matches!(entry, MenuEntry::Item { id, .. } if *id == wanted))
    };
    assert!(offers(APP_MENU_CLOSE));
    assert!(!offers(APP_MENU_TERMINATE));
    assert_eq!(bottom.len(), count - 1);
}

#[test]
fn app_context_menu_sections_keep_fixed_bottom_order_and_omit_empty_top() {
    use super::{
        APP_MENU_ADMIN, APP_MENU_CLOSE, APP_MENU_CREATE_GROUP, APP_MENU_EDIT_GROUP,
        APP_MENU_MINIMIZE, APP_MENU_NEW_WINDOW, APP_MENU_RENAME_GROUP, APP_MENU_RESTORE,
        APP_MENU_TERMINATE, APP_MENU_TOGGLE_PIN, APP_MENU_UNGROUP, APP_NATIVE_MENU_ID_BASE,
        JUMPLIST_ID_BASE, build_app_context_menu_sections, group_member_menu_entries,
        remap_app_native_entries,
    };
    use std::collections::HashMap;

    // Running & visible & unpinned with no app-specific items: group and icon look actions are nested.
    let (top_empty, bottom_running) = build_app_context_menu_sections(
        Vec::new(),
        Vec::new(),
        false,
        true,
        false,
        false,
        &[],
        None,
    );
    assert!(top_empty.is_empty());
    let bottom_ids: Vec<u32> = bottom_running
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(
        bottom_ids,
        vec![
            APP_MENU_NEW_WINDOW,
            APP_MENU_ADMIN,
            APP_MENU_TOGGLE_PIN,
            APP_MENU_MINIMIZE,
            APP_MENU_CLOSE,
            APP_MENU_TERMINATE,
        ]
    );
    let groups = bottom_running
        .iter()
        .find_map(|entry| match entry {
            MenuEntry::Submenu { label, items, .. } if *label == loc::t(loc::Key::AppGroups) => {
                Some(items)
            }
            _ => None,
        })
        .expect("app groups submenu");
    assert!(matches!(
        bottom_running.first(),
        Some(MenuEntry::Submenu { label, .. }) if *label == loc::t(loc::Key::AppGroups)
    ));
    assert!(matches!(
        bottom_running.get(1),
        Some(MenuEntry::Submenu { label, .. }) if *label == loc::t("IconStyleMenu")
    ));
    assert!(matches!(
        bottom_running.get(2),
        Some(MenuEntry::Item { id, .. }) if *id == APP_MENU_NEW_WINDOW
    ));
    assert!(
        groups.iter().any(
            |entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_CREATE_GROUP)
        )
    );
    // Minimized running app offers Restore instead of Minimize.
    let (_, bottom_minimized) = build_app_context_menu_sections(
        Vec::new(),
        Vec::new(),
        false,
        true,
        true,
        false,
        &[],
        None,
    );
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
    // A group slot offers edit, rename and ungroup instead of Create group, and omits Icon look.
    let (_, bottom_group) =
        build_app_context_menu_sections(Vec::new(), Vec::new(), true, true, false, true, &[], None);
    let groups = bottom_group
        .iter()
        .find_map(|entry| match entry {
            MenuEntry::Submenu { label, items, .. } if *label == loc::t(loc::Key::AppGroups) => {
                Some(items)
            }
            _ => None,
        })
        .expect("group actions submenu");
    assert!(matches!(
        bottom_group.first(),
        Some(MenuEntry::Submenu { label, .. }) if *label == loc::t(loc::Key::AppGroups)
    ));
    let group_ids: Vec<u32> = groups
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert!(group_ids.contains(&APP_MENU_EDIT_GROUP));
    assert!(group_ids.contains(&APP_MENU_RENAME_GROUP));
    assert!(group_ids.contains(&APP_MENU_UNGROUP));
    assert!(
        bottom_group
            .iter()
            .any(|entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_TERMINATE))
    );
    assert!(
        !group_ids.contains(&APP_MENU_CREATE_GROUP),
        "a group tile must not offer Create group"
    );
    assert!(
        group_ids.iter().position(|id| *id == APP_MENU_EDIT_GROUP)
            < group_ids.iter().position(|id| *id == APP_MENU_RENAME_GROUP),
        "Edit group comes before Rename group"
    );
    assert!(
        group_ids.iter().position(|id| *id == APP_MENU_RENAME_GROUP)
            < group_ids.iter().position(|id| *id == APP_MENU_UNGROUP),
        "Ungroup comes after Rename group"
    );
    assert!(matches!(
        groups
            .iter()
            .find(|entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_UNGROUP)),
        Some(MenuEntry::Item {
            destructive: true,
            ..
        })
    ));
    // The member tile menu carries the localized remove action.
    let member_entries = group_member_menu_entries();
    assert_eq!(member_entries.len(), 1);
    assert!(matches!(
        &member_entries[0],
        MenuEntry::Item {
            id,
            label,
            destructive: true,
            ..
        } if *id == super::GROUP_MEMBER_MENU_REMOVE && *label == loc::t(loc::Key::AppGroupRemoveMember)
    ));
    // Pin label dynamically reflects pinned state, and Terminate stays destructive.
    assert!(matches!(
        &bottom_running[4],
        MenuEntry::Item { label, .. } if *label == loc::t(loc::Key::PinApplication)
    ));
    assert!(matches!(
        &bottom_running[7],
        MenuEntry::Item {
            destructive: true,
            ..
        }
    ));

    // Not running & pinned: bottom has AppGroups, IconStyleMenu, and 3 items (no Minimize / Close / Terminate) and shows Unpin.
    let (_, bottom_stopped) = build_app_context_menu_sections(
        Vec::new(),
        Vec::new(),
        true,
        false,
        false,
        false,
        &[],
        None,
    );
    let stopped_ids: Vec<u32> = bottom_stopped
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(
        stopped_ids,
        vec![APP_MENU_NEW_WINDOW, APP_MENU_ADMIN, APP_MENU_TOGGLE_PIN,]
    );
    assert!(bottom_stopped.iter().any(|entry| matches!(
        entry,
        MenuEntry::Submenu { label, items, .. }
            if *label == loc::t(loc::Key::AppGroups) && items.iter().any(
                |item| matches!(item, MenuEntry::Item { id, .. } if *id == APP_MENU_CREATE_GROUP)
            )
    )));
    assert!(matches!(
        &bottom_stopped[4],
        MenuEntry::Item { label, .. } if *label == loc::t(loc::Key::Unpin)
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
    let (top, _) =
        build_app_context_menu_sections(jump, native, true, true, false, false, &[], None);
    assert_eq!(top.len(), 4);
    assert!(matches!(&top[0], MenuEntry::Item { label, .. } if label == "Store"));
    assert!(matches!(&top[1], MenuEntry::Submenu { label, .. } if label == "Recently Played"));
    assert!(matches!(&top[2], MenuEntry::Separator));
    assert!(
        matches!(&top[3], MenuEntry::Submenu { label, items, .. } if label == "Tools" && items.len() == 1)
    );
    assert_eq!(commands.get(&APP_NATIVE_MENU_ID_BASE), Some(&42));
}

#[test]
fn app_icon_style_submenu_maps_ids_marks_active_and_omits_groups() {
    use super::{
        APP_MENU_ICON_STYLE_BASE, APP_MENU_ICON_STYLE_GLOBAL, AppContextAction,
        build_app_context_menu_sections, map_icon_style_action,
    };
    use opentaskbar_core::settings::IconStyle;

    assert_eq!(
        map_icon_style_action(APP_MENU_ICON_STYLE_GLOBAL),
        Some(AppContextAction::SetIconStyle(None))
    );
    for (idx, style) in IconStyle::ALL.iter().copied().enumerate() {
        assert_eq!(
            map_icon_style_action(APP_MENU_ICON_STYLE_BASE + idx as u32),
            Some(AppContextAction::SetIconStyle(Some(style)))
        );
    }
    assert_eq!(map_icon_style_action(APP_MENU_ICON_STYLE_GLOBAL - 1), None);
    assert_eq!(
        map_icon_style_action(APP_MENU_ICON_STYLE_BASE + IconStyle::ALL.len() as u32),
        None
    );

    // None marks the global entry with "✓ " and leaves every style unchecked.
    let (_, bottom_global) = build_app_context_menu_sections(
        Vec::new(),
        Vec::new(),
        true,
        false,
        false,
        false,
        &[],
        None,
    );
    let style_items = match &bottom_global[1] {
        MenuEntry::Submenu { label, items, .. } if *label == loc::t("IconStyleMenu") => items,
        other => panic!("expected IconStyleMenu submenu at index 1, got {other:?}"),
    };
    assert_eq!(style_items.len(), IconStyle::ALL.len() + 2);
    assert!(matches!(
        &style_items[0],
        MenuEntry::Item { id, label, .. }
            if *id == APP_MENU_ICON_STYLE_GLOBAL
                && *label == format!("✓ {}", loc::t("AppIconStyleUseGlobal"))
    ));
    assert!(matches!(&style_items[1], MenuEntry::Separator));
    for (idx, style) in IconStyle::ALL.iter().copied().enumerate() {
        assert!(matches!(
            &style_items[2 + idx],
            MenuEntry::Item { id, label, .. }
                if *id == APP_MENU_ICON_STYLE_BASE + idx as u32
                    && *label == loc::t(style.label_key())
        ));
    }

    // Some(Neon) marks only Neon and leaves global unchecked.
    let (_, bottom_neon) = build_app_context_menu_sections(
        Vec::new(),
        Vec::new(),
        true,
        false,
        false,
        false,
        &[],
        Some(IconStyle::Neon),
    );
    let neon_items = match &bottom_neon[1] {
        MenuEntry::Submenu { items, .. } => items,
        other => panic!("expected IconStyleMenu submenu, got {other:?}"),
    };
    assert!(matches!(
        &neon_items[0],
        MenuEntry::Item { label, .. } if *label == loc::t("AppIconStyleUseGlobal")
    ));
    let checked_count = neon_items
        .iter()
        .filter(|entry| matches!(entry, MenuEntry::Item { label, .. } if label.starts_with("✓ ")))
        .count();
    assert_eq!(checked_count, 1);
    let neon_pos = IconStyle::ALL
        .iter()
        .position(|s| *s == IconStyle::Neon)
        .expect("Neon in IconStyle::ALL");
    assert!(matches!(
        &neon_items[2 + neon_pos],
        MenuEntry::Item { label, .. }
            if *label == format!("✓ {}", loc::t(IconStyle::Neon.label_key()))
    ));

    // Group tiles never get the IconStyleMenu submenu.
    let (_, bottom_group) = build_app_context_menu_sections(
        Vec::new(),
        Vec::new(),
        true,
        false,
        false,
        true,
        &[],
        Some(IconStyle::Neon),
    );
    assert!(!bottom_group.iter().any(|entry| matches!(
        entry,
        MenuEntry::Submenu { label, .. } if *label == loc::t("IconStyleMenu")
    )));
}
