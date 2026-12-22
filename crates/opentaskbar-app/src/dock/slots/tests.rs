#![allow(clippy::redundant_closure_for_method_calls)]
use super::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};

#[test]
fn canonical_spec_keeps_launchable_paths_untouched() {
    assert_eq!(
        canonical_background_pin_spec(r"  C:\Apps\Tray App.EXE  "),
        r"C:\Apps\Tray App.EXE"
    );
    assert_eq!(
        canonical_background_pin_spec(
            r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        ),
        r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
    );
    assert_eq!(canonical_background_pin_spec("   "), "");
}

#[test]
fn background_pin_stores_a_single_canonical_spec() {
    let mut settings = DockSettings::default();
    update_background_pin(&mut settings, r"C:\Apps\Tray.EXE", true);
    assert_eq!(
        settings.user_pinned_background_apps,
        vec![r"C:\Apps\Tray.EXE".to_owned()]
    );
    // Case-only re-pin must not create a duplicate row.
    update_background_pin(&mut settings, r"c:\apps\tray.exe", true);
    assert_eq!(settings.user_pinned_background_apps.len(), 1);

    // A wildcard legacy path can still be unpinned using its path form.
    update_background_pin(&mut settings, r"path:c:\apps\tray.exe", false);
    assert_eq!(
        settings.user_pinned_background_apps,
        [] as [std::string::String; 0]
    );
}

#[test]
fn background_pin_preserves_an_ordinary_pin_with_the_same_executable() {
    let mut settings = DockSettings::default();
    settings
        .user_pinned_apps
        .push(r"c:\apps\tray.exe".to_owned());
    settings.pin_order = Some(vec![r"c:\apps\tray.exe".to_owned()]);
    update_background_pin(&mut settings, r"C:\Apps\Tray.exe", true);
    assert_eq!(settings.user_pinned_apps, [r"c:\apps\tray.exe"]);
    assert_eq!(
        settings.pin_order,
        Some(vec![r"c:\apps\tray.exe".to_owned()])
    );
}

#[test]
fn chromium_browser_and_pwa_stay_separate_even_when_aggregating_by_exe() {
    let vivaldi = RunningWindow {
        hwnd: 101,
        pid: 1001,
        title: "Vivaldi".into(),
        exe_path: r"C:\Users\u\AppData\Local\Vivaldi\Application\vivaldi.exe".into(),
        aumid: "Vivaldi".into(),
        is_foreground: false,
    };
    let muse_pwa = RunningWindow {
        hwnd: 102,
        pid: 1001,
        title: "Muse".into(),
        exe_path: r"C:\Users\u\AppData\Local\Vivaldi\Application\vivaldi.exe".into(),
        aumid: "Vivaldi._crx_abcdef123456".into(),
        is_foreground: false,
    };
    let key_browser = running_group_key(&vivaldi, true);
    let key_pwa = running_group_key(&muse_pwa, true);
    assert_ne!(
        key_browser, key_pwa,
        "Vivaldi browser and its PWA must keep separate group keys"
    );
    assert_eq!(key_browser, "aumid:vivaldi");
    assert_eq!(key_pwa, "aumid:vivaldi._crx_abcdef123456");

    // Even an unlisted browser fork's `_crx_` PWA stays separated by AUMID.
    let custom_pwa = RunningWindow {
        hwnd: 103,
        pid: 1002,
        title: "Custom PWA".into(),
        exe_path: r"C:\Apps\MyBrowser\mybrowser.exe".into(),
        aumid: "MyBrowser._crx_deadbeef".into(),
        is_foreground: false,
    };
    assert_eq!(
        running_group_key(&custom_pwa, true),
        "aumid:mybrowser._crx_deadbeef"
    );

    // Executable-only Vivaldi pin matches Vivaldi's browser AUMID but never absorbs its PWA.
    assert!(browser_pin_matches_aumid(
        r"C:\Users\u\AppData\Local\Vivaldi\Application\vivaldi.exe",
        None,
        "vivaldi"
    ));
    assert!(!browser_pin_matches_aumid(
        r"C:\Users\u\AppData\Local\Vivaldi\Application\vivaldi.exe",
        None,
        "vivaldi._crx_abcdef123456"
    ));
}

#[test]
fn preview_order_survives_activation_zorder_changes() {
    fn win(hwnd: usize, title: &str, foreground: bool) -> RunningWindow {
        RunningWindow {
            hwnd,
            pid: 4242,
            title: title.into(),
            exe_path: r"C:\Apps\test.exe".into(),
            aumid: "testapp".into(),
            is_foreground: foreground,
        }
    }
    let settings = DockSettings::default();
    let first = vec![
        win(11, "A", false),
        win(22, "B", false),
        win(33, "C", false),
    ];
    let slots = build_slot_list(&[], &first, None, &settings);
    let hwnds = |slots: &[DockSlot]| -> Vec<usize> {
        slots
            .iter()
            .find(|s| !s.windows.is_empty())
            .expect("one running slot")
            .windows
            .iter()
            .map(|w| w.hwnd)
            .collect()
    };
    assert_eq!(hwnds(&slots), [11, 22, 33]);

    // Activating B promotes it to the front of EnumWindows z-order; the
    // preview cards must keep their established positions anyway.
    let second = vec![win(22, "B", true), win(11, "A", false), win(33, "C", false)];
    let slots = build_slot_list(&[], &second, Some(&slots), &settings);
    assert_eq!(hwnds(&slots), [11, 22, 33]);

    // A window opened afterwards appends at the end instead of jumping to
    // the front just because it starts out active.
    let third = vec![
        win(44, "D", true),
        win(22, "B", false),
        win(11, "A", false),
        win(33, "C", false),
    ];
    let slots = build_slot_list(&[], &third, Some(&slots), &settings);
    assert_eq!(hwnds(&slots), [11, 22, 33, 44]);
}

fn test_pin(name: &str) -> PinnedApp {
    PinnedApp {
        name: name.to_owned(),
        launch_path: format!(r"C:\Apps\{name}.exe"),
        target_exe: Some(format!(r"C:\Apps\{name}.exe")),
        aumid: None,
        icon_source: format!(r"C:\Apps\{name}.exe"),
    }
}

fn test_window(hwnd: usize, title: &str) -> RunningWindow {
    RunningWindow {
        hwnd,
        pid: 4242,
        title: title.into(),
        exe_path: r"C:\Apps\test.exe".into(),
        aumid: "testapp".into(),
        is_foreground: false,
    }
}

#[test]
fn slot_build_signature_tracks_every_build_input() {
    let settings = DockSettings::default();
    let pins = [test_pin("alpha")];
    let running = [test_window(11, "A")];
    let base = slot_build_signature(&pins, &running, &settings, false, false, true);
    assert_eq!(
        base,
        slot_build_signature(&pins, &running, &settings, false, false, true)
    );

    let mut changed_pin = pins.clone();
    changed_pin[0].name.push('x');
    assert_ne!(
        base,
        slot_build_signature(&changed_pin, &running, &settings, false, false, true)
    );
    for field in 0..5 {
        let mut pin = pins.clone();
        match field {
            0 => pin[0].launch_path.push('x'),
            1 => pin[0].target_exe = Some(r"C:\Apps\other.exe".to_owned()),
            2 => pin[0].aumid = Some("alpha.app".to_owned()),
            3 => pin[0].icon_source.push('x'),
            _ => pin[0].name.clear(),
        }
        assert_ne!(
            base,
            slot_build_signature(&pin, &running, &settings, false, false, true)
        );
    }

    let mut window = running.clone();
    window[0].hwnd += 1;
    assert_ne!(
        base,
        slot_build_signature(&pins, &window, &settings, false, false, true)
    );
    window = running.clone();
    window[0].pid += 1;
    assert_ne!(
        base,
        slot_build_signature(&pins, &window, &settings, false, false, true)
    );
    window = running.clone();
    window[0].title = format!("{}{}", window[0].title, '!').into();
    assert_ne!(
        base,
        slot_build_signature(&pins, &window, &settings, false, false, true)
    );
    window = running.clone();
    window[0].exe_path = format!("{}{}", window[0].exe_path, 'x').into();
    assert_ne!(
        base,
        slot_build_signature(&pins, &window, &settings, false, false, true)
    );
    window = running.clone();
    window[0].aumid = format!("{}{}", window[0].aumid, 'x').into();
    assert_ne!(
        base,
        slot_build_signature(&pins, &window, &settings, false, false, true)
    );
    window = running.clone();
    window[0].is_foreground = true;
    assert_ne!(
        base,
        slot_build_signature(&pins, &window, &settings, false, false, true)
    );

    // Every settings field the slot builder reads is part of the digest.
    let mut edited = settings.clone();
    edited.animations_enabled = !edited.animations_enabled;
    assert_ne!(
        base,
        slot_build_signature(&pins, &running, &edited, false, false, true)
    );
    let mut edited = settings.clone();
    edited.focus_mode = !edited.focus_mode;
    assert_ne!(
        base,
        slot_build_signature(&pins, &running, &edited, false, false, true)
    );
    let mut edited = settings.clone();
    edited.icon_animations.appear.duration_ms += 1;
    assert_ne!(
        base,
        slot_build_signature(&pins, &running, &edited, false, false, true)
    );
    let mut edited = settings.clone();
    edited.icon_animations.vanish.duration_ms += 1;
    assert_ne!(
        base,
        slot_build_signature(&pins, &running, &edited, false, false, true)
    );
    let mut edited = settings.clone();
    edited
        .app_groups
        .push(opentaskbar_core::settings::DockAppGroup {
            id: "group-1".to_owned(),
            name: "Group".to_owned(),
            executable_paths: vec![r"C:\Apps\alpha.exe".to_owned()],
        });
    assert_ne!(
        base,
        slot_build_signature(&pins, &running, &edited, false, false, true)
    );
    let mut edited = settings.clone();
    edited.extra.insert(
        "AggregateByExecutablePath".to_owned(),
        serde_json::Value::Bool(false),
    );
    assert_ne!(
        base,
        slot_build_signature(&pins, &running, &edited, false, false, true)
    );

    assert_ne!(
        base,
        slot_build_signature(&pins, &running, &settings, true, false, true)
    );
    assert_ne!(
        base,
        slot_build_signature(&pins, &running, &settings, false, true, true)
    );
    assert_ne!(
        base,
        slot_build_signature(&pins, &running, &settings, false, false, false)
    );
}

#[test]
fn slot_list_rebuild_from_its_own_output_is_a_fixpoint() {
    let settings = DockSettings::default();
    let pins = [test_pin("alpha"), test_pin("beta")];
    let running = [
        RunningWindow {
            hwnd: 11,
            pid: 1,
            title: "Alpha one".into(),
            exe_path: r"C:\Apps\alpha.exe".into(),
            aumid: "alpha".into(),
            is_foreground: true,
        },
        RunningWindow {
            hwnd: 22,
            pid: 2,
            title: "Alpha two".into(),
            exe_path: r"C:\Apps\alpha.exe".into(),
            aumid: "alpha".into(),
            is_foreground: false,
        },
        RunningWindow {
            hwnd: 33,
            pid: 3,
            title: "Other".into(),
            exe_path: r"C:\Apps\other.exe".into(),
            aumid: "".into(),
            is_foreground: false,
        },
    ];
    let first = build_slot_list(&pins, &running, None, &settings);
    assert!(!first.is_empty());
    let second = build_slot_list(&pins, &running, Some(&first), &settings);
    assert_eq!(first.len(), second.len());
    for (a, b) in first.iter().zip(&second) {
        macro_rules! same {
            ($($field:ident),* $(,)?) => {
                $(assert_eq!(a.$field, b.$field, "field {}", stringify!($field));)*
            };
        }
        same!(
            key,
            pinned,
            label,
            launch_path,
            aumid,
            icon_source,
            icon_candidates,
            rep_hwnd,
            is_foreground,
            scale,
            scale_velocity,
            slide_x,
            slide_vel_x,
            press_scale,
            press_vel,
            bounce_started,
            bounce_kind,
            open_started,
            close_started,
            open_duration,
            close_duration,
            indicator_presence,
            indicator_presence_vel,
            indicator_active,
            indicator_active_vel,
            attention_started,
            attention_active,
            attention_dimmed,
            alert_badge,
            badge,
            group_index,
            group_id,
            secondary_icon_source,
        );
        let windows = |slot: &DockSlot| {
            slot.windows
                .iter()
                .map(|w| (w.hwnd, w.pid, w.title.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(windows(a), windows(b), "field windows");
        let members = |slot: &DockSlot| {
            slot.group_members
                .iter()
                .map(|m| {
                    (
                        m.launch_path.clone(),
                        m.aumid.clone(),
                        m.icon_source.clone(),
                        m.icon_candidates.clone(),
                        m.rep_hwnd,
                        m.label.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(members(a), members(b), "field group_members");
    }
}

#[test]
fn stable_preview_order_matches_map_reference() {
    fn win(hwnd: usize) -> RunningWindow {
        RunningWindow {
            hwnd,
            pid: 1,
            title: Arc::from(""),
            exe_path: Arc::from(r"C:\Apps\test.exe"),
            aumid: Arc::from("testapp"),
            is_foreground: false,
        }
    }
    // The original map-based implementation, kept as the behavioral reference.
    fn reference<'w>(list: &[&'w RunningWindow], old: &DockSlot) -> Vec<&'w RunningWindow> {
        let mut ordered = list.to_vec();
        if ordered.len() < 2 || old.windows.len() < 2 {
            return ordered;
        }
        let previous_pos: HashMap<usize, usize> = old
            .windows
            .iter()
            .enumerate()
            .map(|(pos, item)| (item.hwnd, pos))
            .collect();
        ordered.sort_by_key(|w| previous_pos.get(&w.hwnd).copied().unwrap_or(usize::MAX));
        ordered
    }

    let settings = DockSettings::default();
    let first: Vec<RunningWindow> = [11, 22, 33].into_iter().map(win).collect();
    let slots = build_slot_list(&[], &first, None, &settings);
    let old = slots
        .iter()
        .find(|s| !s.windows.is_empty())
        .expect("running slot");

    // Empty, single-window (fast path), and reordered/new-window mixtures.
    for hwnds in [&[][..], &[22][..], &[44, 22, 11, 33][..], &[33, 44, 11][..]] {
        let windows: Vec<RunningWindow> = hwnds.iter().copied().map(win).collect();
        let list: Vec<&RunningWindow> = windows.iter().collect();
        let ordered: Vec<usize> = stable_preview_order(&list, old)
            .iter()
            .map(|w| w.hwnd)
            .collect();
        let expected: Vec<usize> = reference(&list, old).iter().map(|w| w.hwnd).collect();
        assert_eq!(ordered, expected, "input {hwnds:?}");
    }
}

#[test]
fn different_notification_ids_have_independent_pins() {
    let mut settings = DockSettings::default();
    let first = r"path:c:\apps\tray.exe|7";
    let second = r"path:c:\apps\tray.exe|8";
    update_background_pin(&mut settings, first, true);
    update_background_pin(&mut settings, second, true);
    assert_eq!(settings.user_pinned_background_apps, [first, second]);
    update_background_pin(&mut settings, first, false);
    assert_eq!(settings.user_pinned_background_apps, [second]);
}

/// Hidden STATIC owner for the accessible child BUTTON windows, mirroring the
/// flyout accessibility tests: the pool manages real child windows, so its
/// reuse and teardown behavior is proven against real HWNDs.
struct TestOwner(usize);

impl TestOwner {
    fn new() -> Self {
        let class = wide("STATIC");
        // SAFETY: creates a plain top-level STATIC window on this test thread;
        // the class string outlives the call and nothing is retained.
        let owner = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                320,
                200,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!owner.is_null(), "STATIC owner window");
        Self(owner as usize)
    }

    fn hwnd(&self) -> HWND {
        self.0 as HWND
    }
}

impl Drop for TestOwner {
    fn drop(&mut self) {
        // SAFETY: the window was created on this thread and is no longer used.
        unsafe {
            DestroyWindow(self.0 as HWND);
        }
    }
}

const SLOT: DockAccessibleKind = DockAccessibleKind::Slot;
const PIN: DockAccessibleKind = DockAccessibleKind::TrayPin;
const RECT: ClientRect = (0, 0, 40, 32);

fn seeded(owner: HWND, keys: &[&str]) -> DockAccessibleElements {
    let mut accessible = DockAccessibleElements::default();
    accessible.begin();
    for key in keys {
        accessible.want(owner, key, SLOT, key, RECT);
    }
    accessible.finish(owner, false);
    accessible
}

fn wanted_keys(accessible: &DockAccessibleElements) -> Vec<&str> {
    accessible
        .pool
        .items
        .iter()
        .map(|item| item.key.as_str())
        .collect()
}

#[test]
fn accessible_pool_reuses_the_child_of_an_unchanged_element() {
    let owner = TestOwner::new();
    let mut accessible = seeded(owner.hwnd(), &["app:a"]);
    let token = accessible.pool.items[0].token;
    let child = accessible.pool.items[0].hwnd;

    for _ in 0..3 {
        accessible.begin();
        accessible.want(owner.hwnd(), "app:a", SLOT, "app:a", RECT);
        accessible.finish(owner.hwnd(), false);
    }

    assert_eq!(
        accessible.pool.items.len(),
        1,
        "same identity, same element"
    );
    assert_eq!(accessible.pool.items[0].token, token);
    assert_eq!(
        accessible.pool.items[0].hwnd, child,
        "child window is reused"
    );
    assert_eq!(accessible.pool.by_kind[&SLOT]["app:a"], 0);
    accessible.clear(owner.hwnd());
}

#[test]
fn accessible_pool_applies_changed_name_and_geometry_in_place() {
    let owner = TestOwner::new();
    let mut accessible = seeded(owner.hwnd(), &["app:a"]);
    let token = accessible.pool.items[0].token;

    accessible.begin();
    accessible.want(owner.hwnd(), "app:a", SLOT, "Renamed", (5, 6, 50, 44));
    accessible.finish(owner.hwnd(), false);

    assert_eq!(accessible.pool.items.len(), 1);
    assert_eq!(accessible.pool.items[0].token, token);
    assert_eq!(accessible.pool.items[0].name, "Renamed");
    assert_eq!(accessible.pool.items[0].rect, (5, 6, 50, 44));
    accessible.clear(owner.hwnd());
}

#[test]
fn accessible_pool_indexes_kinds_separately_for_a_shared_key() {
    let owner = TestOwner::new();
    let mut accessible = DockAccessibleElements::default();
    accessible.begin();
    accessible.want(owner.hwnd(), "shared", SLOT, "Slot", RECT);
    accessible.want(owner.hwnd(), "shared", PIN, "Pin", RECT);
    accessible.finish(owner.hwnd(), false);
    assert_eq!(accessible.pool.items.len(), 2);
    assert_eq!(accessible.pool.by_kind[&SLOT]["shared"], 0);
    assert_eq!(accessible.pool.by_kind[&PIN]["shared"], 1);

    // The next frame visits them in the opposite order and must still resolve
    // each kind to its own element instead of creating duplicates.
    accessible.begin();
    accessible.want(owner.hwnd(), "shared", PIN, "Pin", RECT);
    accessible.want(owner.hwnd(), "shared", SLOT, "Slot", RECT);
    accessible.finish(owner.hwnd(), false);
    assert_eq!(accessible.pool.items.len(), 2);
    assert_eq!(wanted_keys(&accessible), ["shared", "shared"]);
    accessible.clear(owner.hwnd());
}

#[test]
fn accessible_pool_reindexes_after_an_element_leaves() {
    let owner = TestOwner::new();
    let mut accessible = seeded(owner.hwnd(), &["app:a", "app:b", "app:c"]);
    let token_b = accessible.pool.items[1].token;

    accessible.begin();
    accessible.want(owner.hwnd(), "app:a", SLOT, "app:a", RECT);
    accessible.want(owner.hwnd(), "app:c", SLOT, "app:c", RECT);
    accessible.finish(owner.hwnd(), true);

    assert_eq!(wanted_keys(&accessible), ["app:a", "app:c"]);
    assert_eq!(accessible.pool.by_kind[&SLOT]["app:a"], 0);
    assert_eq!(accessible.pool.by_kind[&SLOT]["app:c"], 1);
    assert!(!accessible.pool.by_kind[&SLOT].contains_key("app:b"));
    assert!(
        accessible.target(token_b).is_none(),
        "removed token is gone"
    );

    // A later frame in another order resolves both survivors without creating
    // a second child for either.
    accessible.begin();
    accessible.want(owner.hwnd(), "app:c", SLOT, "app:c", RECT);
    accessible.want(owner.hwnd(), "app:a", SLOT, "app:a", RECT);
    accessible.finish(owner.hwnd(), false);
    assert_eq!(wanted_keys(&accessible).len(), 2);
    assert_eq!(accessible.pool.items.len(), 2);
    accessible.clear(owner.hwnd());
}

#[test]
fn accessible_pool_repairs_a_stale_index_entry() {
    let owner = TestOwner::new();
    let mut accessible = seeded(owner.hwnd(), &["app:a", "app:b"]);
    // Simulate a shifted entry: "app:b" claims the position of "app:a".
    accessible
        .pool
        .by_kind
        .get_mut(&SLOT)
        .unwrap()
        .insert("app:b".to_owned(), 0);

    accessible.begin();
    accessible.want(owner.hwnd(), "app:a", SLOT, "app:a", RECT);
    accessible.want(owner.hwnd(), "app:b", SLOT, "app:b", RECT);
    accessible.finish(owner.hwnd(), false);

    assert_eq!(
        accessible.pool.items.len(),
        2,
        "a stale index must not create a duplicate child"
    );
    assert_eq!(accessible.pool.by_kind[&SLOT]["app:b"], 1, "index repaired");
    accessible.clear(owner.hwnd());
}

#[test]
fn accessible_pool_never_reuses_a_token_of_a_destroyed_element() {
    let owner = TestOwner::new();
    let mut accessible = seeded(owner.hwnd(), &["app:a"]);
    let old_token = accessible.pool.items[0].token;

    accessible.begin();
    accessible.finish(owner.hwnd(), false);
    assert!(accessible.pool.items.is_empty());

    accessible.want(owner.hwnd(), "app:a", SLOT, "app:a", RECT);
    accessible.finish(owner.hwnd(), true);
    assert_eq!(accessible.pool.items.len(), 1);
    let new_token = accessible.pool.items[0].token;
    assert!(new_token > old_token);
    assert!(accessible.target(old_token).is_none());
    assert!(accessible.target(new_token).is_some());
    accessible.clear(owner.hwnd());
}

#[test]
fn accessible_pool_tracks_visibility_for_invocation_and_focus() {
    let owner = TestOwner::new();
    let mut accessible = DockAccessibleElements::default();
    accessible.begin();
    accessible.want(owner.hwnd(), "x", PIN, "X", RECT);
    accessible.finish(owner.hwnd(), false);
    let token = accessible.pool.items[0].token;

    assert!(
        accessible.target(token).is_none(),
        "hidden elements never invoke"
    );
    assert!(accessible.item_for_focus_token("tray-pin:x").is_none());

    accessible.finish(owner.hwnd(), true);
    assert!(accessible.target(token).is_some());
    assert_eq!(
        accessible
            .item_for_focus_token("tray-pin:x")
            .map(|item| item.token),
        Some(token)
    );

    accessible.finish(owner.hwnd(), false);
    assert!(accessible.target(token).is_none());
    assert!(accessible.item_for_focus_token("tray-pin:x").is_none());
    accessible.clear(owner.hwnd());
}

#[test]
fn effective_pins_derives_from_the_loaded_base_without_reloading() {
    // Not present on disk: a pin-directory reload would drop it, while a
    // derivation from the shared base keeps it.
    let base = vec![test_pin("Synthetic")];
    let derived = effective_pins(&base, &DockSettings::default());
    assert_eq!(derived.len(), 1);
    assert_eq!(derived[0].launch_path, base[0].launch_path);
}

#[test]
fn effective_pins_applies_monitor_overrides_to_the_shared_base() {
    let base = vec![test_pin("a"), test_pin("b")];
    let mut settings = DockSettings::default();
    settings
        .user_unpinned_apps
        .push(r"C:\Apps\a.exe".to_owned());
    settings.pin_order = Some(vec![r"C:\Apps\b.exe".to_owned()]);
    let derived = effective_pins(&base, &settings);
    assert_eq!(derived.len(), 1);
    assert_eq!(derived[0].launch_path, r"C:\Apps\b.exe");
}
