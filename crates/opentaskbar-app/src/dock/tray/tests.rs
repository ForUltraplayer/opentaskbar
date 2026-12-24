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
    let pins = Vec::new();
    let loading =
        build_tray_flyout_spec(TrayView::Manage, None, &TrayDiscoveryState::Loading, &pins);
    assert!(loading.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text) if text == loc::t(loc::Key::QuickLoading)
    )));

    let unavailable =
        build_tray_flyout_spec(TrayView::Manage, None, &TrayDiscoveryState::Failed, &pins);
    assert!(unavailable.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text) if text == loc::t(loc::Key::SystemDataUnavailable)
    )));

    let empty = TrayFlyoutSnapshot {
        apps: Vec::new(),
        rows: Vec::new(),
        icons: HashMap::new(),
    };
    let ready = build_tray_flyout_spec(
        TrayView::Manage,
        Some(&empty),
        &TrayDiscoveryState::Loading,
        &pins,
    );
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
    for view in [TrayView::Grid, TrayView::Manage] {
        assert_double_click_survives_refresh(&first, &second, view);
    }
}

fn assert_double_click_survives_refresh(
    first: &BackgroundApp,
    second: &BackgroundApp,
    view: TrayView,
) {
    let spec_for = |apps: &[BackgroundApp]| {
        let snapshot = TrayFlyoutSnapshot {
            apps: apps.to_vec(),
            rows: build_tray_flyout_rows(apps, &[], false),
            icons: HashMap::new(),
        };
        build_tray_flyout_spec(view, Some(&snapshot), &TrayDiscoveryState::Loading, &[])
    };
    let initial = spec_for(&[first.clone(), second.clone()]);
    let refreshed = spec_for(&[second.clone(), first.clone()]);
    let first_id = APP_ROW_ID_BASE;
    let second_id = APP_ROW_ID_BASE + APP_ROW_ID_STRIDE;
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
        spec_for(std::slice::from_ref(second)),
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
fn app_row_ids_follow_the_four_action_stride() {
    // open | pin | stop | close — contiguous ids per row, never overlapping.
    for i in 0..8u32 {
        let base = APP_ROW_ID_BASE + i * APP_ROW_ID_STRIDE;
        assert_eq!(
            app_row_ids(base),
            (base, base + 1, base + 2, base + 3),
            "row {i} must allocate four distinct action ids"
        );
        if i > 0 {
            let prev = app_row_ids(base - APP_ROW_ID_STRIDE).3;
            assert!(prev < app_row_ids(base).0, "rows must not share ids");
        }
    }
    // Footer ButtonBar ids (1, 2) and native-menu ids (>= 5000) are outside the row range.
    const {
        assert!(APP_ROW_ID_BASE > 2);
        assert!(5_000 > APP_ROW_ID_BASE + APP_ROW_ID_STRIDE * 100);
    }
}

#[test]
fn app_row_id_decoding_recovers_row_and_action_without_collisions() {
    for i in 0..8usize {
        let base = APP_ROW_ID_BASE + i as u32 * APP_ROW_ID_STRIDE;
        let (open, pin, stop, close) = app_row_ids(base);
        assert_eq!(decode_app_row_id(open), Some((i, APP_ROW_OPEN_OFFSET)));
        assert_eq!(decode_app_row_id(pin), Some((i, APP_ROW_PIN_OFFSET)));
        assert_eq!(decode_app_row_id(stop), Some((i, APP_ROW_STOP_OFFSET)));
        assert_eq!(decode_app_row_id(close), Some((i, APP_ROW_CLOSE_OFFSET)));
    }
    // Ids below the row base (footer) and the native-menu remap are not row ids.
    assert_eq!(decode_app_row_id(0), None);
    assert_eq!(decode_app_row_id(1), None);
    assert_eq!(decode_app_row_id(2), None);
    assert_eq!(decode_app_row_id(99), None);
    // Native command ids are deliberately not special-cased by the pure decoder;
    // the context-menu handler resolves them separately from the native map.
    assert_eq!(
        decode_app_row_id(5_000),
        Some((((5_000 - APP_ROW_ID_BASE) / APP_ROW_ID_STRIDE) as usize, 0))
    );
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

fn button_ids(spec: &FlyoutSpec) -> Vec<u32> {
    spec.blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::ButtonBar(buttons) => Some(buttons),
            _ => None,
        })
        .flatten()
        .map(|button| button.id)
        .collect()
}

#[test]
fn grid_view_has_no_heading_and_two_actions_below_the_icons() {
    let snapshot = snapshot_of(vec![
        named_app("Alpha", 1, None),
        named_app("Beta", 1, None),
    ]);
    let spec = build_tray_flyout_spec(
        TrayView::default(),
        Some(&snapshot),
        &TrayDiscoveryState::Loading,
        &[],
    );
    assert_eq!(spec.title, "");
    assert_eq!(spec.subtitle, None);
    assert!(matches!(
        spec.blocks.as_slice(),
        [
            FlyoutBlock::TrayIconGrid(cells),
            FlyoutBlock::Separator,
            FlyoutBlock::ButtonBar(_),
        ] if cells.len() == 2
    ));
    assert_eq!(button_ids(&spec), [MANAGE_APPS_ID, WINDOWS_TRAY_ID]);
}

#[test]
fn grid_keeps_the_actions_while_loading_unavailable_or_empty() {
    let empty = snapshot_of(Vec::new());
    for (snapshot, state, key) in [
        (None, TrayDiscoveryState::Loading, "QuickLoading"),
        (None, TrayDiscoveryState::Failed, "SystemDataUnavailable"),
        (Some(&empty), TrayDiscoveryState::Loading, "TrayEmpty"),
    ] {
        let spec = build_tray_flyout_spec(TrayView::Grid, snapshot, &state, &[]);
        assert_eq!(
            spec.blocks.first(),
            Some(&FlyoutBlock::Note(Cow::Borrowed(loc::t(key))))
        );
        assert_eq!(button_ids(&spec), [MANAGE_APPS_ID, WINDOWS_TRAY_ID]);
    }
}

#[test]
fn view_switches_only_on_its_two_buttons() {
    assert_eq!(TrayView::default(), TrayView::Grid);
    assert_eq!(
        TrayView::selected_by(MANAGE_APPS_ID),
        Some(TrayView::Manage)
    );
    assert_eq!(TrayView::selected_by(SHOW_GRID_ID), Some(TrayView::Grid));
    for id in [
        TASK_MANAGER_ID,
        WINDOWS_TRAY_ID,
        APP_ROW_ID_BASE,
        APP_ROW_ID_BASE + 1,
    ] {
        assert_eq!(TrayView::selected_by(id), None);
    }
}

#[test]
fn manage_view_is_the_list_with_a_way_back_to_the_grid() {
    let snapshot = snapshot_of(vec![named_app("Alpha", 1, None)]);
    let spec = build_tray_flyout_spec(
        TrayView::Manage,
        Some(&snapshot),
        &TrayDiscoveryState::Loading,
        &[],
    );
    assert_eq!(spec.title, loc::t(loc::Key::TrayApps));
    assert_eq!(
        spec.subtitle,
        Some(loc::t(loc::Key::TrayAppsRunningOne).to_owned())
    );
    assert!(matches!(
        spec.blocks.as_slice(),
        [
            FlyoutBlock::HeaderAction {
                id: SHOW_GRID_ID,
                ..
            },
            FlyoutBlock::AppRow {
                id: APP_ROW_ID_BASE,
                ..
            },
            FlyoutBlock::Separator,
            FlyoutBlock::ButtonBar(_),
        ]
    ));
    assert_eq!(button_ids(&spec), [TASK_MANAGER_ID, WINDOWS_TRAY_ID]);
}

#[test]
fn grid_cells_follow_the_list_order_and_share_its_open_ids() {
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
    let state = TrayDiscoveryState::Loading;
    let grid = build_tray_flyout_spec(TrayView::Grid, Some(&snapshot), &state, &pins);
    let list = build_tray_flyout_spec(TrayView::Manage, Some(&snapshot), &state, &pins);
    let Some(FlyoutBlock::TrayIconGrid(cells)) = grid.blocks.first() else {
        panic!("grid view starts with the icon grid");
    };
    let rows: Vec<_> = list
        .blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::AppRow {
                id,
                identity,
                title,
                ..
            } => Some((*id, identity.clone(), title.clone())),
            _ => None,
        })
        .collect();
    let from_grid: Vec<_> = cells
        .iter()
        .map(|cell| (cell.id, cell.identity.clone(), cell.name.clone()))
        .collect();
    assert_eq!(from_grid, rows);
    assert_eq!(cells[0].name, "Gamma");
}

#[test]
fn icons_sharing_an_app_name_are_named_by_their_own_tooltip() {
    let snapshot = snapshot_of(vec![
        named_app("Sync", 1, Some("Sync - work")),
        named_app("Sync", 2, Some("Sync - personal")),
        named_app("Chat", 1, Some("Chat - 3 unread")),
    ]);
    let names: Vec<_> = tray_grid_cells(&snapshot, &[])
        .into_iter()
        .map(|cell| cell.name)
        .collect();
    assert_eq!(names, ["Sync - work", "Sync - personal", "Chat"]);
}

#[test]
fn grid_actions_stack_only_when_a_translation_is_too_long() {
    let side_by_side = tray_grid_actions("Manage apps", "Windows tray");
    assert!(matches!(
        side_by_side.as_slice(),
        [FlyoutBlock::ButtonBar(buttons)] if buttons.len() == 2
            && buttons.iter().all(|button| !button.full_width)
    ));

    for (manage, system_tray) in [
        ("Gérer les apps", "Zone de notification Windows"),
        ("Gerenciar apps", "Área de notificação do Windows"),
    ] {
        let stacked = tray_grid_actions(manage, system_tray);
        let [
            FlyoutBlock::ButtonBar(first),
            FlyoutBlock::ButtonBar(second),
        ] = stacked.as_slice()
        else {
            panic!("long labels get one row each");
        };
        for (bar, id, label) in [
            (first, MANAGE_APPS_ID, manage),
            (second, WINDOWS_TRAY_ID, system_tray),
        ] {
            assert_eq!(bar.len(), 1);
            assert_eq!(bar[0].id, id);
            assert_eq!(bar[0].label, label);
            assert!(bar[0].full_width);
        }
    }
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
