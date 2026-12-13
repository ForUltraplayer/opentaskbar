#![allow(clippy::redundant_closure_for_method_calls)]
use super::*;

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
        title: "Vivaldi".to_owned(),
        exe_path: r"C:\Users\u\AppData\Local\Vivaldi\Application\vivaldi.exe".to_owned(),
        aumid: "Vivaldi".to_owned(),
        is_foreground: false,
    };
    let muse_pwa = RunningWindow {
        hwnd: 102,
        pid: 1001,
        title: "Muse".to_owned(),
        exe_path: r"C:\Users\u\AppData\Local\Vivaldi\Application\vivaldi.exe".to_owned(),
        aumid: "Vivaldi._crx_abcdef123456".to_owned(),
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
        title: "Custom PWA".to_owned(),
        exe_path: r"C:\Apps\MyBrowser\mybrowser.exe".to_owned(),
        aumid: "MyBrowser._crx_deadbeef".to_owned(),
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
            title: title.to_owned(),
            exe_path: r"C:\Apps\test.exe".to_owned(),
            aumid: "testapp".to_owned(),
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
