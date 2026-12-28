use super::*;

#[test]
fn tray_flyout_options_arm_external_native_menu_retention() {
    use crate::ui::flyout::FlyoutOptions;
    let default = FlyoutOptions::default();
    let tray = FlyoutOptions::tray();
    assert!(!default.retain_for_external_context_menu);
    assert!(tray.retain_for_external_context_menu);
    assert!(!tray.stays_open);
}

#[test]
fn tray_flyout_distinguishes_loading_unavailable_and_empty_results() {
    let loading = build_tray_flyout_spec(None, &TrayDiscoveryState::Loading, true);
    assert!(loading.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text) if text == loc::t(loc::Key::QuickLoading)
    )));

    let unavailable = build_tray_flyout_spec(None, &TrayDiscoveryState::Failed, true);
    assert!(unavailable.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text) if text == loc::t(loc::Key::SystemDataUnavailable)
    )));

    let empty = TrayFlyoutSnapshot {
        apps: Vec::new(),
        rows: Vec::new(),
        icons: HashMap::new(),
    };
    let ready = build_tray_flyout_spec(Some(&empty), &TrayDiscoveryState::Loading, true);
    assert!(ready.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text) if text == loc::t(loc::Key::TrayEmpty)
    )));
}

#[test]
fn async_tray_rows_keep_pins_at_the_front_without_reordering_other_apps() {
    let apps = ["Alpha", "Beta", "Gamma"].map(|name| BackgroundApp {
        name: name.to_owned(),
        exe_path: format!(r"C:\Apps\{name}.exe"),
        ..Default::default()
    });
    let rows = build_tray_flyout_rows(&apps, &[r"C:\Apps\Beta.exe".to_owned()], true);
    assert_eq!(
        rows.iter().map(|row| row.path.as_str()).collect::<Vec<_>>(),
        [
            r"C:\Apps\Beta.exe",
            r"C:\Apps\Alpha.exe",
            r"C:\Apps\Gamma.exe"
        ]
    );
}

#[test]
fn tray_double_click_survives_refresh_of_the_same_icon() {
    let first = BackgroundApp {
        name: "Steam".into(),
        exe_path: r"C:\Apps\Steam.exe".into(),
        pid: 25480,
        tray_hwnd: 0x1001,
        tray_uid: Some(1),
        ..Default::default()
    };
    let second = BackgroundApp {
        tray_uid: Some(2),
        ..first.clone()
    };
    let spec_for = |apps: &[BackgroundApp]| {
        let snapshot = TrayFlyoutSnapshot {
            apps: apps.to_vec(),
            rows: build_tray_flyout_rows(apps, &[], false),
            icons: HashMap::new(),
        };
        build_tray_flyout_spec(Some(&snapshot), &TrayDiscoveryState::Loading, true)
    };
    let initial = spec_for(&[first.clone(), second.clone()]);
    let refreshed = spec_for(&[second.clone(), first.clone()]);
    let first_id = APP_ICON_ID_BASE;
    let second_id = APP_ICON_ID_BASE + 1;
    let mut clicks = flyout::TrayClickState::default();

    clicks.press(Some(first_id), false);
    assert!(matches!(
        clicks.release(Some(first_id)),
        Some(flyout::LiveEvent::Click(id)) if id == first_id
    ));
    clicks.remap_rows(&initial, &initial);
    clicks.press(Some(first_id), true);
    // A snapshot arrives after the second press but before its release.
    clicks.remap_rows(&initial, &refreshed);
    assert!(matches!(
        clicks.release(Some(second_id)),
        Some(flyout::LiveEvent::DoubleClick(id)) if id == second_id
    ));

    // The refreshed first position belongs to a different icon of the same exe.
    clicks.press(Some(first_id), false);
    clicks.release(Some(first_id));
    clicks.remap_rows(&initial, &refreshed);
    clicks.press(Some(first_id), true);
    assert!(matches!(
        clicks.release(Some(first_id)),
        Some(flyout::LiveEvent::Click(id)) if id == first_id
    ));

    // A removed or ambiguous registration must not continue the previous click.
    for next in [
        spec_for(std::slice::from_ref(&second)),
        spec_for(&[first.clone(), first.clone()]),
    ] {
        clicks.press(Some(first_id), false);
        clicks.release(Some(first_id));
        clicks.remap_rows(&initial, &next);
        clicks.press(Some(first_id), true);
        assert!(matches!(
            clicks.release(Some(first_id)),
            Some(flyout::LiveEvent::Click(id)) if id == first_id
        ));
    }
}

#[test]
fn tray_snapshot_queue_keeps_only_the_latest_pending_request() {
    let queue = crate::dock::worker_queue::IdleExitQueue::new();
    let request = |pin: &str| TraySnapshotRequest {
        pinned_paths: vec![pin.to_owned()],
        pins_in_flyout_only: false,
        state: Arc::new(Mutex::new(TrayDiscoveryState::Loading)),
        update: flyout::LiveUpdateHandle::new(),
    };

    let first = request("first");
    let first_state = first.state.clone();
    let (spawn, superseded) = queue.replace(first);
    assert!(spawn, "the first request must start the worker");
    assert!(superseded.is_none());

    let second = request("second");
    let (spawn, superseded) = queue.replace(second);
    assert!(!spawn, "the running worker must not be spawned twice");
    assert_eq!(
        superseded
            .expect("second request supersedes the first")
            .pinned_paths,
        ["first"]
    );
    assert!(matches!(
        *first_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        TrayDiscoveryState::Loading
    ));

    let third = request("third");
    let (spawn, superseded) = queue.replace(third);
    assert!(!spawn);
    assert_eq!(
        superseded
            .expect("third request supersedes the second")
            .pinned_paths,
        ["second"]
    );

    let pending = queue.next_or_retire().expect("one request is pending");
    assert_eq!(pending.pinned_paths, ["third"]);
    assert!(
        queue.next_or_retire().is_none(),
        "only one request may wait for the worker"
    );
}

#[test]
fn version_name_prefers_description_then_product() {
    assert_eq!(
        select_version_name(|k| Some(k.to_owned())).as_deref(),
        Some("FileDescription")
    );
    assert_eq!(
        select_version_name(|k| Some(
            if k == "FileDescription" {
                " "
            } else {
                "VMware Tools"
            }
            .to_owned()
        ))
        .as_deref(),
        Some("VMware Tools")
    );
}

#[test]
fn missing_version_name_uses_capitalized_stem() {
    assert_eq!(select_version_name(|_| None), None);
    assert_eq!(friendly_name(r"Z:\missing\vmtoolsd.exe"), "Vmtoolsd");
    // Cached per path (case-insensitively) without changing the answer.
    assert_eq!(friendly_name(r"Z:\MISSING\VMTOOLSD.EXE"), "Vmtoolsd");
    assert_eq!(stem_name(""), "App");
}

fn icon(path: &str, name: &str, guid: Option<&str>) -> TrayIconInfo {
    TrayIconInfo {
        key: tray_host::pin_key(guid, Some(path), None),
        name: name.to_owned(),
        executable_path: path.to_owned(),
        guid: guid.map(str::to_owned),
        uid: None,
        is_promoted: false,
        snapshot: None,
    }
}

fn window(path: &str, pid: u32, hwnd: usize) -> RunningWindow {
    RunningWindow {
        hwnd,
        pid,
        title: "Visible Window".into(),
        exe_path: path.into(),
        aumid: "".into(),
        is_foreground: false,
    }
}

#[test]
fn registry_icons_are_listed_even_when_the_app_has_a_visible_window() {
    let apps = merge_background_apps(
        vec![icon(r"C:\Apps\Tray.exe", "Tray App", None)],
        vec![window(r"C:\Apps\Tray.EXE", 4242, 99)],
    );
    assert_eq!(apps.len(), 1, "a visible window must not suppress the icon");
    assert_eq!(apps[0].name, "Tray App");
    assert_eq!(apps[0].exe_path, r"C:\Apps\Tray.exe");
    assert_eq!((apps[0].pid, apps[0].hwnd), (4242, 99));
}

#[test]
fn registry_icon_does_not_borrow_window_from_different_executable_path() {
    let apps = merge_background_apps(
        vec![icon(r"C:\Old\Tray.exe", "Tray", None)],
        vec![window(r"C:\New\Tray.exe", 4242, 99)],
    );
    assert_eq!((apps[0].pid, apps[0].hwnd), (0, 0));
}

#[test]
fn registry_icon_without_a_live_process_is_still_pinnable() {
    let apps = merge_background_apps(
        vec![icon(r"C:\Apps\Tray.exe", "Tray", Some("guid-key"))],
        vec![],
    );
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].pid, 0);
    assert_eq!(apps[0].hwnd, 0);
    assert!(apps[0].key.is_some());
}

#[test]
fn an_empty_registry_does_not_turn_windows_into_notification_icons() {
    let apps = merge_background_apps(
        vec![],
        vec![
            window(r"C:\Windows\System32\rundll32.exe", 1, 10),
            window(r"C:\Apps\Real.exe", 2, 20),
        ],
    );
    assert_eq!(apps.len(), 0);
}

#[test]
fn icon_ids_map_back_to_their_row_and_nothing_else_does() {
    for index in 0..200_usize {
        assert_eq!(app_icon_index(APP_ICON_ID_BASE + index as u32), Some(index));
    }
    for id in [0, 1, 4, APP_ICON_ID_BASE - 1] {
        assert_eq!(app_icon_index(id), None);
    }
}

#[test]
fn live_pin_surface_key_reuses_the_buffer_and_matches_the_formatted_key() {
    let mut key = String::new();
    live_pin_surface_key_into(r"C:\Apps\Mouse.exe", &mut key);
    assert_eq!(key, live_pin_surface_key(r"C:\Apps\Mouse.exe"));
    assert_eq!(key, r"tray-live:C:\Apps\Mouse.exe");
    let capacity = key.capacity();
    // Same-length pin: the cached key is rewritten in place, no new allocation.
    live_pin_surface_key_into(r"C:\Apps\Keyboard", &mut key);
    assert_eq!(key, live_pin_surface_key(r"C:\Apps\Keyboard"));
    assert_eq!(
        key.capacity(),
        capacity,
        "reused buffer must not reallocate"
    );
}

#[test]
fn hwnd_fallback_selects_a_window_owned_by_the_icon_process() {
    let windows = vec![
        window(r"C:\Apps\Helper.exe", 77, 11),
        window(r"C:\Apps\Tray.exe", 4242, 99),
    ];
    assert_eq!(hwnd_for_pid(&windows, 4242), 99);
    assert_eq!(hwnd_for_pid(&windows, 77), 11);
    assert_eq!(hwnd_for_pid(&windows, 0), 0, "a missing pid has no window");
    assert_eq!(
        hwnd_for_pid(&windows, 9999),
        0,
        "an unrelated process must not lend its HWND"
    );
    let zero_hwnd = window(r"C:\Apps\Tray.exe", 5, 0);
    assert_eq!(hwnd_for_pid(&[zero_hwnd], 5), 0);
}

#[test]
fn hwnd_fallback_fills_only_rows_without_a_window() {
    let mut apps = vec![
        BackgroundApp {
            name: "Already matched".into(),
            exe_path: r"C:\Apps\One.exe".into(),
            hwnd: 10,
            pid: 1,
            ..Default::default()
        },
        BackgroundApp {
            name: "Tray only".into(),
            exe_path: r"C:\Apps\Two.exe".into(),
            hwnd: 0,
            pid: 2,
            ..Default::default()
        },
        BackgroundApp {
            name: "No process".into(),
            exe_path: r"C:\Apps\Three.exe".into(),
            hwnd: 0,
            pid: 0,
            ..Default::default()
        },
    ];
    let windows = vec![
        window(r"C:\Apps\Unrelated.exe", 9, 33),
        window(r"C:\Apps\Two.exe", 2, 77),
    ];
    apply_hwnd_fallback(&mut apps, &windows, &[0, 88, 0]);
    assert_eq!(apps[0].hwnd, 10, "an existing hwnd must not be replaced");
    assert_eq!(apps[1].hwnd, 88, "find_app_window result wins");
    assert_eq!(apps[2].hwnd, 0, "a row without a pid stays unactionable");

    let mut fresh = vec![BackgroundApp {
        name: "Tray only".into(),
        exe_path: r"C:\Apps\Two.exe".into(),
        hwnd: 0,
        pid: 2,
        ..Default::default()
    }];
    apply_hwnd_fallback(&mut fresh, &windows, &[0]);
    assert_eq!(
        fresh[0].hwnd, 77,
        "snapshot pid match is the second fallback"
    );
}

#[test]
fn match_pinned_app_resolves_both_path_and_registry_guid_keys() {
    let guid = "guid:6d809377-6af0-444b-8957-a3773f02200e";
    let apps = vec![
        BackgroundApp {
            name: "Tailscale".into(),
            exe_path: r"C:\Program Files\Tailscale\tailscale-ipn.exe".into(),
            hwnd: 0,
            pid: 5150,
            key: Some(guid.into()),
            ..Default::default()
        },
        BackgroundApp {
            name: "OBS".into(),
            exe_path: r"C:\Program Files\obs-studio\bin\64bit\obs64.exe".into(),
            hwnd: 42,
            pid: 6260,
            ..Default::default()
        },
    ];
    assert_eq!(
        match_pinned_app(&apps, guid).map(|app| app.pid),
        Some(5150),
        "pinned registry guid key must match the live app even when path lookup differs"
    );
    assert_eq!(
        match_pinned_app(&apps, r"c:\program files\obs-studio\bin\64bit\obs64.exe")
            .map(|app| app.pid),
        Some(6260)
    );
}

#[test]
fn pinned_menu_anchor_places_bottom_and_side_dock_menus_away_from_pill() {
    let click = POINT { x: 1400, y: 1058 };
    let bottom_anchor = menu::MenuAnchor {
        visible_rect: windows::Win32::Foundation::RECT {
            left: 1380,
            top: 1020,
            right: 1420,
            bottom: 1072,
        },
        edge: Some(menu::MenuEdge::Bottom),
    };
    let bottom = pinned_menu_anchor_point(click, Some(bottom_anchor));
    assert_eq!((bottom.point.x, bottom.point.y), (1400, 1020));
    assert!(bottom.align_bottom);
    assert!(!bottom.align_right);

    let right_anchor = menu::MenuAnchor {
        visible_rect: windows::Win32::Foundation::RECT {
            left: 1860,
            top: 200,
            right: 1912,
            bottom: 880,
        },
        edge: Some(menu::MenuEdge::Right),
    };
    let right = pinned_menu_anchor_point(POINT { x: 1885, y: 540 }, Some(right_anchor));
    assert_eq!((right.point.x, right.point.y), (1860, 540));
    assert!(!right.align_bottom);
    assert!(right.align_right);

    let left_anchor = menu::MenuAnchor {
        visible_rect: windows::Win32::Foundation::RECT {
            left: 8,
            top: 200,
            right: 60,
            bottom: 880,
        },
        edge: Some(menu::MenuEdge::Left),
    };
    let left = pinned_menu_anchor_point(POINT { x: 32, y: 540 }, Some(left_anchor));
    assert_eq!((left.point.x, left.point.y), (60, 540));
    assert!(!left.align_bottom);
    assert!(!left.align_right);

    assert_eq!(
        pack_point_wparam(POINT {
            x: 0x0578,
            y: 0x03FC,
        }),
        (0x03FC << 16) | 0x0578
    );
    // Signed multi-monitor coordinates (left of primary) must survive u16 packing.
    assert_eq!(
        pack_point_wparam(POINT { x: -200, y: 500 }),
        (usize::from(500u16) << 16) | usize::from((-200i16) as u16)
    );
}

#[test]
fn pinned_fallback_menu_exposes_open_unpin_and_live_process_actions() {
    let stopped = build_pinned_fallback_entries(false, false);
    assert!(
        stopped
            .iter()
            .any(|e| matches!(e, MenuEntry::Item { id: 1, .. }))
    );
    assert!(
        stopped
            .iter()
            .any(|e| matches!(e, MenuEntry::Item { id: 2, .. }))
    );
    assert!(
        !stopped
            .iter()
            .any(|e| matches!(e, MenuEntry::Item { id: 3 | 4, .. }))
    );

    let live = build_pinned_fallback_entries(true, true);
    assert!(
        live.iter()
            .any(|e| matches!(e, MenuEntry::Item { id: 1, .. }))
    );
    assert!(
        live.iter()
            .any(|e| matches!(e, MenuEntry::Item { id: 2, .. }))
    );
    assert!(
        live.iter()
            .any(|e| matches!(e, MenuEntry::Item { id: 3, .. }))
    );
    assert!(live.iter().any(|e| matches!(
        e,
        MenuEntry::Item {
            id: 4,
            destructive: true,
            ..
        }
    )));
}

#[test]
fn build_background_apps_from_live_preserves_multi_icon_apps_and_skips_hidden_or_helpers() {
    let live = vec![
        LiveTrayIcon {
            hwnd: 0x1001,
            uid: 1,
            guid: None,
            callback_message: 0x8001,
            version: Some(0),
            tooltip: "Steam - eşitleme".into(),
            image: None,
            hidden: false,
            pid: 25480,
            exe_path: r"C:\Program Files (x86)\Steam\steam.exe".into(),
        },
        // Duplicate of the same (hwnd, uid) must be dropped.
        LiveTrayIcon {
            hwnd: 0x1001,
            uid: 1,
            guid: None,
            callback_message: 0x8001,
            version: Some(0),
            tooltip: "Steam - eşitleme".into(),
            image: None,
            hidden: false,
            pid: 25480,
            exe_path: r"C:\Program Files (x86)\Steam\steam.exe".into(),
        },
        // Second distinct icon (uid 2) from the same exe must be preserved.
        LiveTrayIcon {
            hwnd: 0x1001,
            uid: 2,
            guid: None,
            callback_message: 0x8002,
            version: Some(4),
            tooltip: "Steam Secondary".into(),
            image: None,
            hidden: false,
            pid: 25480,
            exe_path: r"C:\Program Files (x86)\Steam\steam.exe".into(),
        },
        // Hidden icon (NIS_HIDDEN) must not be listed.
        LiveTrayIcon {
            hwnd: 0x2001,
            uid: 1,
            guid: None,
            callback_message: 0x8003,
            version: Some(0),
            tooltip: "Hidden Icon".into(),
            image: None,
            hidden: true,
            pid: 3000,
            exe_path: r"C:\Apps\Hidden.exe".into(),
        },
        // Known helper executable must not be listed.
        LiveTrayIcon {
            hwnd: 0x3001,
            uid: 1,
            guid: None,
            callback_message: 0x8004,
            version: Some(0),
            tooltip: "Explorer".into(),
            image: None,
            hidden: false,
            pid: 4000,
            exe_path: r"C:\Windows\explorer.exe".into(),
        },
    ];
    let windows = vec![window(
        r"C:\Program Files (x86)\Steam\steam.exe",
        25480,
        918_308,
    )];
    let apps = build_background_apps_from_live(live, &windows, |path, _tip| {
        if path.to_ascii_lowercase().ends_with("steam.exe") {
            "Steam".to_owned()
        } else {
            stem_name(path)
        }
    });
    assert_eq!(apps.len(), 2);
    assert!(apps.iter().all(|a| a.name == "Steam"));
    assert_eq!(apps[0].hwnd, 918_308);
    assert_eq!(apps[0].tray_hwnd, 0x1001);
    assert_eq!(apps[0].tooltip.as_deref(), Some("Steam - eşitleme"));
    let mut uids: Vec<Option<u32>> = apps.iter().map(|a| a.tray_uid).collect();
    uids.sort();
    assert_eq!(uids, vec![Some(1), Some(2)]);
    for uid in [1, 2] {
        let path = r"C:\Program Files (x86)\Steam\steam.exe";
        let pin = tray_host::pin_key(None, Some(path), Some(uid));
        assert_eq!(match_pinned_app(&apps, &pin).unwrap().tray_uid, Some(uid));
    }
    assert!(match_pinned_app(&apps, &apps[0].exe_path).is_none());
}

#[test]
fn protected_system_processes_cannot_be_terminated() {
    assert!(is_protected_system_process(0, r"C:\Apps\User.exe"));
    assert!(is_protected_system_process(4, r"C:\Apps\User.exe"));
    assert!(is_protected_system_process(
        std::process::id(),
        r"C:\Apps\User.exe"
    ));
    assert!(is_protected_system_process(
        999_999,
        r"C:\Windows\explorer.exe"
    ));
    assert!(is_protected_system_process(
        999_999,
        r"C:\Windows\System32\svchost.exe"
    ));
    assert!(is_protected_system_process(
        999_999,
        r"C:\Windows\System32\lsass.exe"
    ));
    assert!(!is_protected_system_process(
        999_999,
        r"C:\Program Files (x86)\Steam\steam.exe"
    ));
}

#[test]
fn canonical_row_pin_spec_prefers_guid_over_path_and_never_uses_tooltip() {
    let app_with_guid = BackgroundApp {
        name: "Tailscale".into(),
        tooltip: Some("Tailscale: Connected".into()),
        exe_path: r"C:\Program Files\Tailscale\tailscale-ipn.exe".into(),
        key: Some("guid:fbed1924-0f0e-4ae6-87d3-246dcd41eee1".into()),
        ..Default::default()
    };
    assert_eq!(
        canonical_row_pin_spec(Some(&app_with_guid), &app_with_guid.exe_path),
        "guid:fbed1924-0f0e-4ae6-87d3-246dcd41eee1"
    );

    let app_without_guid = BackgroundApp {
        name: "Steam".into(),
        tooltip: Some("Steam - eşitleme".into()),
        exe_path: r"C:\Program Files (x86)\Steam\steam.exe".into(),
        key: Some(r"path:c:\program files (x86)\steam\steam.exe".into()),
        ..Default::default()
    };
    assert_eq!(
        canonical_row_pin_spec(Some(&app_without_guid), &app_without_guid.exe_path),
        r"C:\Program Files (x86)\Steam\steam.exe"
    );
}

#[test]
fn merge_live_and_registry_apps_preserves_unobserved_apps_without_duplicating_live_icons() {
    let live = vec![BackgroundApp {
        name: "Steam".into(),
        exe_path: r"C:\Program Files (x86)\Steam\steam.exe".into(),
        pid: 25480,
        tray_hwnd: 0x1001,
        tray_uid: Some(1),
        callback_message: 0x8001,
        ..Default::default()
    }];
    let registry = vec![
        // Same app as live -> must not be duplicated.
        BackgroundApp {
            name: "Steam".into(),
            exe_path: r"C:\Program Files (x86)\Steam\steam.exe".into(),
            pid: 25480,
            tray_uid: Some(1),
            ..Default::default()
        },
        // App that missed TaskbarCreated -> must be preserved!
        BackgroundApp {
            name: "Wallpaper Engine".into(),
            exe_path:
                r"C:\Program Files (x86)\Steam\steamapps\common\wallpaper_engine\wallpaper64.exe"
                    .into(),
            pid: 6940,
            tray_uid: Some(1000),
            ..Default::default()
        },
    ];
    let merged = merge_live_and_registry_apps(live, registry);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].name, "Steam");
    assert_eq!(merged[0].tray_hwnd, 0x1001);
    assert_eq!(merged[1].name, "Wallpaper Engine");
    assert_eq!(merged[1].pid, 6940);
}

#[cfg(not(feature = "store"))]
#[test]
fn merge_background_apps_keeps_unpromoted_registry_apps() {
    let registry = vec![TrayIconInfo {
        key: r"path:c:\program files\chatgpt\chatgpt.exe".into(),
        name: "ChatGPT".into(),
        executable_path: r"C:\Program Files\ChatGPT\ChatGPT.exe".into(),
        guid: None,
        uid: Some(7),
        is_promoted: false,
        snapshot: None,
    }];

    let windows = vec![RunningWindow {
        hwnd: 0x1001,
        pid: 5320,
        title: "ChatGPT".into(),
        exe_path: r"C:\Program Files\ChatGPT\ChatGPT.exe".into(),
        aumid: "".into(),
        is_foreground: false,
    }];
    let apps = merge_background_apps(registry, windows);

    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].name, "ChatGPT");
    assert_eq!(apps[0].pid, 5320);
}

#[test]
fn external_menu_placement_accepts_only_a_new_popup_from_the_requested_process() {
    let existing_popup_hwnds = [0x1001, 0x1002];

    assert!(should_place_external_popup(
        0x1003,
        5320,
        5320,
        &existing_popup_hwnds
    ));
    assert!(!should_place_external_popup(
        0x1001,
        5320,
        5320,
        &existing_popup_hwnds
    ));
    assert!(!should_place_external_popup(
        0x1003,
        7777,
        5320,
        &existing_popup_hwnds
    ));
}

#[test]
fn external_menu_placement_coalesces_pending_requests_to_the_latest_click() {
    let mut state = ExternalMenuPlacementState::default();

    assert!(queue_external_menu_placement(
        &mut state,
        ExternalMenuPlacementRequest {
            pid: 5320,
            point: POINT { x: 10, y: 20 },
            existing_popup_hwnds: vec![0x1001],
        }
    ));
    assert!(!queue_external_menu_placement(
        &mut state,
        ExternalMenuPlacementRequest {
            pid: 7777,
            point: POINT { x: 30, y: 40 },
            existing_popup_hwnds: vec![0x2001],
        }
    ));

    let latest = state.pending.expect("the latest placement remains queued");
    assert!(state.worker_running);
    assert_eq!(latest.pid, 7777);
    assert_eq!((latest.point.x, latest.point.y), (30, 40));
    assert_eq!(latest.existing_popup_hwnds, [0x2001]);
}

#[test]
#[cfg(not(feature = "store"))]
#[ignore = "live interactive Windows desktop diagnostic"]
fn live_background_apps_and_resource_benchmark() {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessHandleCount, GetProcessTimes,
    };
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetGuiResources(hprocess: windows_sys::Win32::Foundation::HANDLE, uiflags: u32) -> u32;
    }
    const GR_GDIOBJECTS: u32 = 0;
    const GR_USEROBJECTS: u32 = 1;

    #[derive(Clone, Copy)]
    struct Sample {
        private_kb: u64,
        working_set_kb: u64,
        handles: u32,
        gdi: u32,
        user: u32,
        cpu_100ns: u64,
    }

    fn sample_resources() -> Sample {
        let proc = unsafe { GetCurrentProcess() };
        let mut mem: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        mem.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        unsafe {
            GetProcessMemoryInfo(
                proc,
                (&raw mut mem).cast(),
                size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            );
        }
        let mut handles = 0u32;
        unsafe { GetProcessHandleCount(proc, &raw mut handles) };
        let gdi = unsafe { GetGuiResources(proc, GR_GDIOBJECTS) };
        let user = unsafe { GetGuiResources(proc, GR_USEROBJECTS) };
        let mut ct = FILETIME::default();
        let mut et = FILETIME::default();
        let mut kt = FILETIME::default();
        let mut ut = FILETIME::default();
        unsafe { GetProcessTimes(proc, &raw mut ct, &raw mut et, &raw mut kt, &raw mut ut) };
        let cpu_100ns = (u64::from(kt.dwHighDateTime) << 32 | u64::from(kt.dwLowDateTime))
            + (u64::from(ut.dwHighDateTime) << 32 | u64::from(ut.dwLowDateTime));
        Sample {
            private_kb: (mem.PrivateUsage as u64) / 1024,
            working_set_kb: (mem.WorkingSetSize as u64) / 1024,
            handles,
            gdi,
            user,
            cpu_100ns,
        }
    }

    // Warm-up: start live_tray and perform initial enumeration so cold OS/DLL
    // one-time handles are separated from steady-state leak detection.
    assert!(live_tray::start());
    std::thread::sleep(std::time::Duration::from_millis(1_500));
    let initial = enumerate_background_apps();

    let warm = sample_resources();
    let t_stress = std::time::Instant::now();
    for _ in 0..1_000 {
        let _ = enumerate_background_apps();
    }
    let stress_ms = t_stress.elapsed().as_secs_f64() * 1000.0;
    let after_stress = sample_resources();

    // 10 consecutive start/stop lifecycle cycles.
    for _ in 0..10 {
        live_tray::stop();
        assert!(live_tray::start());
    }
    live_tray::stop();
    let after_cycles = sample_resources();

    println!(
        "=== 1000x ENUMERATE STRESS ({:.2} ms total, {:.3} ms/call, {} rows) ===\n  private_kb: {} -> {} (delta {:+} KB)\n  working_set_kb: {} -> {} (delta {:+} KB)\n  handles: {} -> {} (delta {:+})\n  gdi: {} -> {} (delta {:+})\n  user: {} -> {} (delta {:+})",
        stress_ms,
        stress_ms / 1000.0,
        initial.len(),
        warm.private_kb,
        after_stress.private_kb,
        after_stress.private_kb as i64 - warm.private_kb as i64,
        warm.working_set_kb,
        after_stress.working_set_kb,
        after_stress.working_set_kb as i64 - warm.working_set_kb as i64,
        warm.handles,
        after_stress.handles,
        i64::from(after_stress.handles) - i64::from(warm.handles),
        warm.gdi,
        after_stress.gdi,
        i64::from(after_stress.gdi) - i64::from(warm.gdi),
        warm.user,
        after_stress.user,
        i64::from(after_stress.user) - i64::from(warm.user),
    );
    println!(
        "=== AFTER 10x START/STOP CYCLES ===\n  private_kb: {} (delta {:+} KB)\n  handles: {} (delta {:+})\n  gdi: {} (delta {:+})\n  user: {} (delta {:+})",
        after_cycles.private_kb,
        after_cycles.private_kb as i64 - after_stress.private_kb as i64,
        after_cycles.handles,
        i64::from(after_cycles.handles) - i64::from(after_stress.handles),
        after_cycles.gdi,
        i64::from(after_cycles.gdi) - i64::from(after_stress.gdi),
        after_cycles.user,
        i64::from(after_cycles.user) - i64::from(after_stress.user),
    );
    let _ = warm.cpu_100ns;
}

#[test]
fn opentaskbar_helper_processes_are_not_background_apps() {
    assert!(super::is_own_process(
        r"C:\Program Files\OpenTaskbar\OpenTaskBar.exe"
    ));
    assert!(super::is_own_process(
        r"D:\projects\OpenTaskbar\artifacts\release\OpenTaskbar-x64.exe"
    ));
    assert!(super::is_own_process(r"D:\Portable\OpenTaskbar-x86.exe"));
    assert!(super::is_own_process(
        r"C:\Program Files\OpenTaskbar\OpenTaskbar-arm64.exe"
    ));
    assert!(super::is_own_process(
        r"C:\Program Files\OpenTaskbar\OpenTaskbarWatchdog.exe"
    ));
    assert!(super::is_own_process(
        r"C:\Program Files\OpenTaskbar\OpenTaskbarUpdater.exe"
    ));
    assert!(super::is_own_process(
        r"C:\Program Files\OpenTaskbar NetMonitor\OpenTaskbar-NetMonitor.exe"
    ));
    assert!(!super::is_own_process(
        r"C:\Program Files\Other\OpenTaskbarHelper.exe"
    ));
    assert!(!super::is_own_process(r"C:\Program Files\Other\notes.exe"));
    assert!(!super::is_own_process(r"C:\Apps\Other-x86.exe"));
}

#[test]
fn an_app_started_from_the_dock_is_listed_once_it_has_a_tray_icon() {
    // The dock is process 100. It started Chrome (200) and one of its helpers (300).
    let parents = HashMap::from([(200, 100), (300, 200)]);
    let own = |pid, exe_path: &str, tray_hwnd| {
        let app = BackgroundApp {
            pid,
            exe_path: exe_path.into(),
            tray_hwnd,
            ..Default::default()
        };
        super::is_own_background_app(&app, 100, Some(r"d:\custom\my-renamed-dock.exe"), &parents)
    };
    assert!(!own(
        200,
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        0x10
    ));
    assert!(!own(300, r"C:\Apps\Launcher\agent.exe", 0x20));
    // Without an icon of its own, a child process is a helper of the dock.
    assert!(own(
        200,
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        0
    ));
    // The Shell confirms an icon registered by GUID without telling its window.
    let by_guid = BackgroundApp {
        pid: 200,
        exe_path: r"C:\Apps\Guid\app.exe".into(),
        tray_guid: Some("11111111-2222-3333-4444-555555555555".into()),
        ..Default::default()
    };
    assert!(!super::is_own_background_app(&by_guid, 100, None, &parents));
    // OpenTaskbar's own icons stay out under any name.
    assert!(own(100, r"C:\Some\other.exe", 0x30));
    assert!(own(400, r"D:\Custom\My-Renamed-Dock.exe", 0x40));
}

#[test]
fn opentaskbar_self_pid_descendants_and_current_exe_are_filtered() {
    let mut parents = HashMap::new();
    parents.insert(200, 100);
    parents.insert(300, 200);
    parents.insert(400, 500);
    parents.insert(600, 601);
    parents.insert(601, 600);

    let self_exe = Some(r"d:\custom\my-renamed-dock.exe");

    assert!(super::is_own_process_entry(
        100,
        r"C:\Some\other.exe",
        100,
        self_exe,
        &parents,
    ));
    assert!(super::is_own_process_entry(
        200,
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        100,
        self_exe,
        &parents,
    ));
    assert!(super::is_own_process_entry(
        300,
        r"C:\Windows\System32\conhost.exe",
        100,
        self_exe,
        &parents,
    ));
    assert!(super::is_own_process_entry(
        0,
        r"D:\Custom\My-Renamed-Dock.exe",
        100,
        self_exe,
        &parents,
    ));
    assert!(!super::is_own_process_entry(
        400,
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        100,
        self_exe,
        &parents,
    ));
    assert!(!super::is_own_process_entry(
        600,
        r"C:\Program Files\Other\notes.exe",
        100,
        self_exe,
        &parents,
    ));
}

fn named_app(name: &str, uid: u32, tooltip: Option<&str>) -> BackgroundApp {
    BackgroundApp {
        name: name.to_owned(),
        tooltip: tooltip.map(str::to_owned),
        exe_path: format!(r"C:\Apps\{name}.exe"),
        pid: 4000,
        tray_uid: Some(uid),
        ..Default::default()
    }
}

fn snapshot_of(apps: Vec<BackgroundApp>) -> TrayFlyoutSnapshot {
    TrayFlyoutSnapshot {
        rows: build_tray_flyout_rows(&apps, &[], false),
        apps,
        icons: HashMap::new(),
    }
}

#[test]
fn the_flyout_is_one_icon_grid_without_heading_or_buttons() {
    let snapshot = snapshot_of(vec![
        named_app("Alpha", 1, None),
        named_app("Beta", 1, None),
    ]);
    let spec = build_tray_flyout_spec(Some(&snapshot), &TrayDiscoveryState::Loading, true);
    assert_eq!(spec.title, "");
    assert_eq!(spec.subtitle, None);
    assert!(matches!(
        spec.blocks.as_slice(),
        [FlyoutBlock::TrayIconGrid(cells)] if cells.len() == 2
    ));
}

#[test]
fn a_single_note_stands_in_for_the_grid_while_there_is_nothing_to_show() {
    let empty = snapshot_of(Vec::new());
    for (snapshot, state, key) in [
        (None, TrayDiscoveryState::Loading, "QuickLoading"),
        (None, TrayDiscoveryState::Failed, "SystemDataUnavailable"),
        (Some(&empty), TrayDiscoveryState::Loading, "TrayEmpty"),
    ] {
        let spec = build_tray_flyout_spec(snapshot, &state, true);
        assert_eq!(spec.blocks, [FlyoutBlock::Note(Cow::Borrowed(loc::t(key)))]);
    }
}

#[test]
fn stop_feedback_appears_below_the_grid() {
    let state = Mutex::new(TrayDiscoveryState::Ready(snapshot_of(vec![named_app(
        "Alpha", 1, None,
    )])));
    let status = Mutex::new(StopStatus {
        running: None,
        last: Some(("Alpha".to_owned(), StopOutcome::Stopped)),
    });
    let spec = build_live_tray_spec(&state, &status, true);
    assert!(matches!(
        spec.blocks.as_slice(),
        [FlyoutBlock::TrayIconGrid(_), FlyoutBlock::Note(_)]
    ));
}

#[test]
fn grid_icons_follow_the_row_order_with_pins_first() {
    let apps = vec![
        named_app("Alpha", 1, None),
        named_app("Beta", 1, None),
        named_app("Gamma", 1, None),
    ];
    let pins = [r"C:\Apps\Gamma.exe".to_owned()];
    let snapshot = TrayFlyoutSnapshot {
        rows: build_tray_flyout_rows(&apps, &pins, true),
        apps,
        icons: HashMap::new(),
    };
    let cells = tray_grid_cells(&snapshot, &[], true);
    let names: Vec<_> = cells.iter().map(|cell| cell.name.as_str()).collect();
    assert_eq!(names, ["Gamma", "Alpha", "Beta"]);
    for (index, (cell, row)) in cells.iter().zip(&snapshot.rows).enumerate() {
        assert_eq!(app_icon_index(cell.id), Some(index));
        assert_eq!(cell.identity, Some(row.gesture_identity()));
    }
}

#[test]
fn icons_sharing_an_app_name_are_named_by_their_own_tooltip() {
    let snapshot = snapshot_of(vec![
        named_app("Sync", 1, Some("Sync - work")),
        named_app("Sync", 2, Some("Sync - personal")),
        named_app("Chat", 1, Some("Chat - 3 unread")),
    ]);
    let names: Vec<_> = tray_grid_cells(&snapshot, &[], true)
        .into_iter()
        .map(|cell| cell.name)
        .collect();
    assert_eq!(names, ["Sync - work", "Sync - personal", "Chat"]);
}

#[test]
fn a_glyph_the_panel_would_swallow_takes_the_text_colour_and_keeps_its_shape() {
    let icon = |visible: [u8; 4]| FlyoutIcon {
        width: 2,
        height: 2,
        bgra: [
            visible,
            [0; 4],
            [visible[0], visible[1], visible[2], 90],
            [0; 4],
        ]
        .concat()
        .into(),
    };
    let palette_for = |is_dark| {
        let palette = crate::design::palette(is_dark);
        (palette.text_primary, palette.surface)
    };
    let (dark_ink, dark_panel) = palette_for(true);
    let (light_ink, light_panel) = palette_for(false);
    let (black, white, red) = (
        icon([0, 0, 0, 255]),
        icon([255, 255, 255, 255]),
        icon([40, 40, 230, 255]),
    );
    for ((ink, panel), hidden, visible) in [
        ((dark_ink, dark_panel), &black, &white),
        ((light_ink, light_panel), &white, &black),
    ] {
        let shown = readable_on(hidden.clone(), ink, panel);
        assert_eq!(shown.bgra[..4], [ink.2, ink.1, ink.0, 255]);
        let alpha = |icon: &FlyoutIcon| icon.bgra.iter().skip(3).step_by(4).copied().collect();
        let (before, after): (Vec<u8>, Vec<u8>) = (alpha(hidden), alpha(&shown));
        assert_eq!(before, after);
        // What already stands out, and artwork with a colour of its own, is left alone.
        assert_eq!(&readable_on(visible.clone(), ink, panel), visible);
        assert_eq!(readable_on(red.clone(), ink, panel), red);
    }

    // Saturated blue and yellow, including dark/light tints within MAX_TONE_SPREAD, stay untouched.
    let (blue, yellow) = (icon([255, 0, 0, 255]), icon([0, 255, 255, 255]));
    let (dark_blue, light_blue) = (icon([32, 0, 0, 255]), icon([255, 240, 223, 255]));
    assert_eq!(readable_on(blue.clone(), dark_ink, dark_panel), blue);
    assert_eq!(readable_on(yellow.clone(), light_ink, light_panel), yellow);
    assert_eq!(
        readable_on(dark_blue.clone(), dark_ink, dark_panel),
        dark_blue
    );
    assert_eq!(
        readable_on(light_blue.clone(), light_ink, light_panel),
        light_blue
    );
    // A black or white logo keeps its status badge, but noise in a faint edge is no colour.
    let with_corner = |glyph: [u8; 4], corner: [u8; 4]| {
        let mut pixels = [glyph; 36];
        pixels[..12].fill([0; 4]);
        pixels[35] = corner;
        FlyoutIcon {
            width: 6,
            height: 6,
            bgra: pixels.concat().into(),
        }
    };
    for ((ink, panel), glyph) in [
        ((dark_ink, dark_panel), [0, 0, 0, 255]),
        ((light_ink, light_panel), [255; 4]),
    ] {
        for badge in [[40, 40, 230, 255], [128, 128, 128, 255]] {
            let badged = with_corner(glyph, badge);
            assert_eq!(readable_on(badged.clone(), ink, panel), badged);
        }
        let noisy = with_corner(glyph, [40, 40, 230, 8]);
        assert_ne!(readable_on(noisy.clone(), ink, panel), noisy);
    }

    // Anti-aliased greyscale glyphs within neutral chroma and spread still take the text colour.
    let aa_dark = with_corner([0, 0, 0, 255], [24, 24, 27, 255]);
    assert_ne!(readable_on(aa_dark.clone(), dark_ink, dark_panel), aa_dark);

    // A glyph may fill nearly the whole icon. The colours of the panel decide, not the theme.
    let mut pixels = [[0, 0, 0, 255]; 256];
    pixels[..16].fill([0; 4]);
    let full = FlyoutIcon {
        width: 16,
        height: 16,
        bgra: pixels.concat().into(),
    };
    let (yellow, black, white) = ((255, 255, 0), (0, 0, 0), (255, 255, 255));
    let shown = readable_on(full.clone(), yellow, black);
    assert_eq!(shown.bgra[1020..], [0, 255, 255, 255]);
    assert_eq!(readable_on(full.clone(), black, white), full);
    assert_eq!(single_grey_tone(&[0; 16]), None);
}

#[test]
fn transparent_flashing_tray_icon_falls_back_to_visible_artwork() {
    use opentaskbar_platform::icon_cache::RawIcon;

    let blank = RawIcon {
        width: 2,
        height: 2,
        pixels: vec![0; 16].into(),
    };
    let visible = RawIcon {
        width: 2,
        height: 2,
        pixels: vec![255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0].into(),
    };
    assert!(!super::has_visible_pixels(&blank));
    assert!(super::has_visible_pixels(&visible));
}

#[test]
fn tray_owner_is_found_when_the_app_uses_its_window_handle_as_icon_uid() {
    let windows = [(7, 100), (7, 200)];
    // The recorded uid wins when a window still owns it.
    let recorded = |hwnd: usize, uid: u32| (hwnd, uid) == (100, 5);
    assert_eq!(
        registered_tray_owner(&windows, 5, recorded),
        Some((7, 100, 5))
    );
    // Per-run uid: the registry holds the handle of an earlier run.
    let per_run = |hwnd: usize, uid: u32| (hwnd, uid) == (200, 200);
    assert_eq!(
        registered_tray_owner(&windows, 5, per_run),
        Some((7, 200, 200))
    );
    // No icon at all, and an ambiguous owner, stay hidden.
    assert_eq!(registered_tray_owner(&windows, 5, |_, _| false), None);
    assert_eq!(registered_tray_owner(&windows, 5, |_, uid| uid == 5), None);
}

#[test]
fn dedupe_drops_registry_row_sharing_live_display_name() {
    // NVIDIA: one live icon plus a registry supplement from another binary,
    // same display name and tooltip. Only the live row may remain.
    let live = BackgroundApp {
        name: "NVIDIA Container".into(),
        tooltip: Some("NVIDIA 設定".into()),
        exe_path: r"C:\Windows\System32\nvcontainer.exe".into(),
        pid: 100,
        tray_hwnd: 10,
        tray_uid: Some(1),
        callback_message: 0x8000,
        ..Default::default()
    };
    let registry = BackgroundApp {
        name: "NVIDIA Container".into(),
        tooltip: Some("NVIDIA 設定".into()),
        exe_path: r"C:\Program Files\NVIDIA Corporation\NVIDIA App\NVIDIA App.exe".into(),
        pid: 200,
        ..Default::default()
    };
    let other = BackgroundApp {
        name: "Other App".into(),
        tooltip: Some("Other".into()),
        exe_path: r"C:\Apps\Other.exe".into(),
        pid: 300,
        ..Default::default()
    };
    let out = dedupe_background_rows(vec![live, registry, other]);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out.iter()
            .filter(|app| app.name == "NVIDIA Container")
            .count(),
        1
    );
    assert!(out.iter().any(|app| app.tray_hwnd == 10));
}

fn live_row(name: &str, tooltip: Option<&str>, exe: &str, hwnd: usize) -> BackgroundApp {
    BackgroundApp {
        name: name.into(),
        tooltip: tooltip.map(str::to_owned),
        exe_path: exe.into(),
        pid: hwnd as u32,
        tray_hwnd: hwnd,
        tray_uid: Some(hwnd as u32),
        callback_message: 0x8000,
        ..Default::default()
    }
}

#[test]
fn dedupe_collapses_same_name_live_rows_when_one_tooltip_is_empty() {
    // NVIDIA/MAONO-style: two binaries, same display name, and only one
    // row carries a tooltip, so the pair is indistinguishable in the grid.
    let out = dedupe_background_rows(vec![
        live_row(
            "NVIDIA Container",
            Some("NVIDIA 設定"),
            r"C:\Windows\System32\nvcontainer.exe",
            10,
        ),
        live_row(
            "NVIDIA Container",
            None,
            r"C:\Program Files\NVIDIA Corporation\NVIDIA App\NVIDIA App.exe",
            20,
        ),
    ]);
    assert_eq!(out.len(), 1);
}

#[test]
fn dedupe_keeps_same_name_live_rows_with_distinct_tooltips() {
    // Same name and artwork but different functions with different
    // tooltips: both stay.
    let out = dedupe_background_rows(vec![
        live_row(
            "Maono",
            Some("Maono Link"),
            r"C:\Apps\Maono\MaonoLink.exe",
            10,
        ),
        live_row(
            "Maono",
            Some("Maono AI noise reduction"),
            r"C:\Apps\Maono\MaonoAIServices.exe",
            20,
        ),
    ]);
    assert_eq!(out.len(), 2);
}

#[test]
fn dedupe_collapses_same_exe_live_rows_sharing_a_tooltip() {
    // Name source differs per row (PE name vs tooltip) while the tooltip
    // itself is identical: one app, one icon.
    let out = dedupe_background_rows(vec![
        live_row("Container", Some("NVIDIA 設定"), r"C:\Apps\host.exe", 10),
        live_row("NVIDIA 設定", Some("NVIDIA 設定"), r"C:\Apps\host.exe", 20),
    ]);
    assert_eq!(out.len(), 1);
}

#[test]
fn dedupe_drops_registry_row_with_swapped_name_and_tooltip() {
    let live = live_row(
        "NVIDIA Container",
        Some("NVIDIA 設定"),
        r"C:\Windows\System32\nvcontainer.exe",
        10,
    );
    let registry = BackgroundApp {
        name: "NVIDIA 設定".into(),
        tooltip: Some("NVIDIA Container".into()),
        exe_path: r"C:\Program Files\NVIDIA Corporation\NVIDIA App\NVIDIA App.exe".into(),
        pid: 200,
        ..Default::default()
    };
    let out = dedupe_background_rows(vec![live, registry]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].tray_hwnd, 10);
}

#[test]
fn dedupe_winner_keeps_its_own_tooltip_when_lower_score_row_is_discarded() {
    // Regression: a discarded empty-tooltip duplicate (B) must not overwrite
    // the kept winner's tooltip (A) and cause a distinct third row (C) to be
    // collapsed against A.
    let winner = BackgroundApp {
        name: "Maono".into(),
        tooltip: Some("Maono Link".into()),
        exe_path: r"C:\Apps\Maono\MaonoLink.exe".into(),
        pid: 10,
        hwnd: 1,
        tray_hwnd: 10,
        tray_uid: Some(1),
        tray_guid: Some("guid-a".into()),
        callback_message: 0x8000,
        tray_version: Some(4),
        key: Some("k-a".into()),
        ..Default::default()
    };
    let empty_duplicate = live_row("Maono", None, r"C:\Apps\Maono\Other.exe", 20);
    let distinct = BackgroundApp {
        name: "Maono".into(),
        tooltip: Some("Maono AI noise reduction".into()),
        exe_path: r"C:\Apps\Maono\MaonoAIServices.exe".into(),
        pid: 30,
        tray_hwnd: 30,
        tray_uid: Some(3),
        callback_message: 0x8000,
        ..Default::default()
    };
    let out = dedupe_background_rows(vec![empty_duplicate, winner, distinct]);
    assert_eq!(out.len(), 2);
    assert!(out.iter().any(|app| app.tray_hwnd == 10));
    assert!(out.iter().any(|app| app.tray_hwnd == 30));
}

#[test]
fn dedupe_higher_score_winner_leaves_no_stale_index_entries() {
    // A low-score row sharing a GUID with a higher-score row must not poison
    // the name/tooltip index and suppress an unrelated row that matches the
    // discarded row's labels.
    let low = BackgroundApp {
        name: "Old Name".into(),
        tooltip: Some("Old Tip".into()),
        exe_path: r"C:\Apps\Host.exe".into(),
        pid: 1,
        tray_hwnd: 10,
        tray_uid: Some(1),
        tray_guid: Some("  1234-ABCD ".into()),
        callback_message: 0x8000,
        ..Default::default()
    };
    let high = BackgroundApp {
        name: "New Name".into(),
        tooltip: Some("New Tip".into()),
        exe_path: r"C:\Apps\Host.exe".into(),
        pid: 2,
        hwnd: 200,
        tray_hwnd: 20,
        tray_uid: Some(2),
        tray_guid: Some("1234-abcd".into()),
        callback_message: 0x8000,
        tray_version: Some(4),
        key: Some("k-high".into()),
        ..Default::default()
    };
    let unrelated = live_row("Old Name", Some("Old Tip"), r"C:\Apps\Other.exe", 30);
    let out = dedupe_background_rows(vec![low, unrelated, high]);
    assert_eq!(out.len(), 2);
    assert!(out.iter().any(|app| app.tray_hwnd == 20));
    assert!(out.iter().any(|app| app.tray_hwnd == 30));
}

#[test]
fn dedupe_preserves_registry_row_with_distinct_tooltip_on_same_or_different_exe() {
    let live = live_row("Sync", Some("Sync - work"), r"C:\Apps\Sync\sync.exe", 10);
    let same_exe_registry = BackgroundApp {
        name: "Sync".into(),
        tooltip: Some("Sync - personal".into()),
        exe_path: r"C:\Apps\Sync\sync.exe".into(),
        pid: 10,
        tray_uid: Some(2),
        ..Default::default()
    };
    let other_exe_registry = BackgroundApp {
        name: "Sync".into(),
        tooltip: Some("Sync - archive".into()),
        exe_path: r"C:\Apps\Sync\sync-archive.exe".into(),
        pid: 20,
        tray_uid: Some(3),
        ..Default::default()
    };
    let out = dedupe_background_rows(vec![live, same_exe_registry, other_exe_registry]);
    assert_eq!(out.len(), 3);
}

#[test]
fn dedupe_preserves_registry_row_on_non_swapped_cross_binary_label_collision() {
    let live = live_row("Helper", Some("Main UI"), r"C:\Apps\Main\main.exe", 10);
    let registry = BackgroundApp {
        name: "Control".into(),
        tooltip: Some("Helper".into()),
        exe_path: r"C:\Apps\Control\control.exe".into(),
        pid: 20,
        tray_uid: Some(2),
        ..Default::default()
    };
    let out = dedupe_background_rows(vec![live, registry]);
    assert_eq!(out.len(), 2);
}

#[test]
fn is_spawned_helper_host_matches_only_script_and_console_hosts() {
    assert!(super::is_spawned_helper_host(
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
    ));
    assert!(super::is_spawned_helper_host(
        r"C:\Program Files\PowerShell\7\pwsh.exe"
    ));
    assert!(super::is_spawned_helper_host(
        r"C:\Windows\System32\conhost.exe"
    ));
    assert!(super::is_spawned_helper_host(
        r"C:\Windows\System32\cmd.exe"
    ));
    assert!(super::is_spawned_helper_host(
        r"C:\Windows\System32\wscript.exe"
    ));
    assert!(super::is_spawned_helper_host(
        r"C:\Windows\System32\cscript.exe"
    ));
    assert!(super::is_spawned_helper_host(
        r"C:\Windows\System32\mshta.exe"
    ));
    assert!(super::is_spawned_helper_host(
        r"C:\Windows\System32\rundll32.exe"
    ));
    assert!(!super::is_spawned_helper_host(
        r"C:\Program Files\App\app.exe"
    ));
    assert!(!super::is_spawned_helper_host(r"C:\Windows\explorer.exe"));
}
