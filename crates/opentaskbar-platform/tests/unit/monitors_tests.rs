//! Tests for the monitor enumeration, fullscreen, and capture-overlay
//! probes extracted from the app crate's `platform::win32` module.

use super::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{WS_CAPTION, WS_THICKFRAME};

#[test]
fn migrate_display_profiles_preserves_stable_and_disconnected_bindings() {
    use opentaskbar_core::settings::{MonitorDockMode, MonitorDockProfile};

    let mut connected = monitor_from_raw(1, r"\\.\DISPLAY1".into(), (0, 0, 1920, 1080), 96, true);
    connected.stable_id = Some("monitor-connected".into());
    let profile = |mode| MonitorDockProfile {
        mode,
        ..MonitorDockProfile::default()
    };
    let mut settings = DockSettings::default();
    settings
        .monitor_dock_profiles
        .insert("DISPLAY1".into(), profile(MonitorDockMode::FullDock));
    let mut without_stable = settings.clone();
    assert!(migrate_monitor_bindings(
        &mut without_stable,
        std::slice::from_ref(&connected)
    ));
    assert_eq!(
        without_stable.monitor_dock_profiles["monitor-connected"].mode,
        MonitorDockMode::FullDock
    );
    settings.monitor_dock_profiles.insert(
        "MONITOR-CONNECTED".into(),
        profile(MonitorDockMode::WidgetsOnly),
    );
    settings
        .monitor_dock_profiles
        .insert("DISPLAY2".into(), profile(MonitorDockMode::Disabled));
    assert!(migrate_monitor_bindings(
        &mut settings,
        std::slice::from_ref(&connected)
    ));
    assert!(!settings.monitor_dock_profiles.contains_key("DISPLAY1"));
    assert_eq!(
        settings.monitor_dock_profiles["MONITOR-CONNECTED"].mode,
        MonitorDockMode::WidgetsOnly
    );
    assert_eq!(
        settings.monitor_dock_profiles["DISPLAY2"].mode,
        MonitorDockMode::Disabled
    );
    assert!(!migrate_monitor_bindings(&mut settings, &[connected]));
}

#[test]
fn explicit_display_modes_override_global_policy_without_reordering_main() {
    use opentaskbar_core::settings::{MonitorDockMode, MonitorDockProfile};

    let primary = monitor_from_raw(1, "DISPLAY1".into(), (0, 0, 1920, 1080), 96, true);
    let mut left = monitor_from_raw(2, "DISPLAY2".into(), (-1080, 0, 0, 1920), 144, false);
    let mut right = monitor_from_raw(3, "DISPLAY3".into(), (1920, 0, 3840, 1080), 96, false);
    left.stable_id = Some("display2".into());
    right.stable_id = Some("display3".into());
    let mut settings = DockSettings {
        show_on_all_monitors: false,
        ..DockSettings::default()
    };
    settings.monitor_dock_profiles.insert(
        "display2".into(),
        MonitorDockProfile {
            mode: MonitorDockMode::WidgetsOnly,
            ..MonitorDockProfile::default()
        },
    );
    settings.monitor_dock_profiles.insert(
        "display3".into(),
        MonitorDockProfile {
            mode: MonitorDockMode::Disabled,
            ..MonitorDockProfile::default()
        },
    );
    let resolved =
        resolve_dock_monitors(&[right.clone(), left.clone(), primary.clone()], &settings);
    assert_eq!(resolved, vec![(primary, true), (left, false)]);
    settings.show_on_all_monitors = true;
    assert_eq!(
        resolve_dock_monitors(
            &[right, resolved[1].0.clone(), resolved[0].0.clone()],
            &settings
        )
        .len(),
        2
    );
    // A transient CCD failure must not attach a saved profile to a reused GDI name.
    let mut unidentified = resolved[1].0.clone();
    unidentified.stable_id = None;
    settings.show_on_all_monitors = false;
    assert_eq!(
        resolve_dock_monitors(&[resolved[0].0.clone(), unidentified], &settings).len(),
        1
    );
}

#[test]
fn enumerate_monitors_seam_handles_negative_origins_and_dpi() {
    // Left-of-primary monitor: the virtual desktop origin is negative.
    let secondary = monitor_from_raw(
        7,
        r"\\.\DISPLAY2".to_owned(),
        (-1920, -120, 0, 960),
        192,
        false,
    );
    let primary = monitor_from_raw(9, r"\\.\DISPLAY1".to_owned(), (0, 0, 2560, 1440), 96, true);
    assert_eq!((secondary.left, secondary.right), (-1920, 0));
    assert_eq!((secondary.top, secondary.bottom), (-120, 960));
    assert_eq!(secondary.width(), 1920);
    assert_eq!(secondary.height(), 1080);
    assert_eq!(secondary.dpi_scale, 2.0);
    assert_eq!(primary.dpi_scale, 1.0);
    assert_eq!(primary.display_label(), "DISPLAY1");
    assert_eq!(secondary.left + secondary.width(), 0, "no gap at origin");

    // A zero DPI reading must not divide by zero or invert the scale.
    let fallback = monitor_from_raw(0, String::new(), (0, 0, 1366, 768), 0, true);
    assert_eq!(fallback.dpi_scale, 1.0);
    assert_eq!(fallback.display_label(), "Display");
}

#[test]
fn enumerate_monitors_seam_orders_primary_first_without_a_display() {
    let secondary = MonitorInfo {
        handle: 7,
        device_name: "DISPLAY2".to_owned(),
        stable_id: None,
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: false,
    };
    let primary = MonitorInfo {
        handle: 9,
        device_name: "DISPLAY1".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: true,
    };
    let ordered = order_monitors(vec![secondary.clone(), primary.clone()]);
    assert_eq!(ordered[0], primary);
    assert_eq!(ordered[1], secondary);
    assert_eq!(
        order_monitors(Vec::new()),
        [] as [crate::monitors::MonitorInfo; 0]
    );
}

#[test]
fn stable_monitor_ids_can_be_queried_across_apartment_lifetimes() {
    // Use a fresh thread so each call can initialize and uninitialize its own STA.
    // A headless session or unavailable display API may legitimately return no IDs.
    std::thread::spawn(|| {
        // An empty request never short-circuits on the session cache, so each
        // call still acquires a fresh factory in its own apartment lifetime.
        let _ = super::stable_monitor_ids(&[]);
        let _ = super::stable_monitor_ids(&[]);
    })
    .join()
    .unwrap();
}

#[test]
fn borderless_fullscreen_filter_excludes_normal_maximized_and_cloaked_windows() {
    let mon = MonitorInfo {
        handle: 1,
        device_name: r"\\.\DISPLAY1".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
        dpi_scale: 1.0,
        is_primary: true,
    };
    let full_rect = (0, 0, 1920, 1080);

    // Normal maximized captioned/resizable window covers rcMonitor when auto-hide
    // removes the AppBar work-area reservation, so it must NOT count as fullscreen.
    assert!(!is_borderless_fullscreen_candidate(
        WS_CAPTION | WS_THICKFRAME,
        true,
        false,
        full_rect,
        Some(full_rect),
        &mon,
    ));
    // Maximized frameless window that still keeps WS_THICKFRAME is not fullscreen.
    assert!(!is_borderless_fullscreen_candidate(
        WS_THICKFRAME,
        true,
        false,
        full_rect,
        None,
        &mon,
    ));
    // Cloaked UWP app on another virtual desktop is never fullscreen.
    assert!(!is_borderless_fullscreen_candidate(
        0, false, true, full_rect, None, &mon,
    ));
    // Genuine borderless/exclusive fullscreen (game, video, F11) qualifies.
    assert!(is_borderless_fullscreen_candidate(
        0, false, false, full_rect, None, &mon,
    ));
    // Non-covering borderless window does not qualify.
    assert!(!is_borderless_fullscreen_candidate(
        0,
        false,
        false,
        (0, 0, 1280, 720),
        None,
        &mon,
    ));
    // Borderless fullscreen game that keeps WS_CAPTION (no WS_THICKFRAME, not zoomed)
    // and pushes the title bar off-screen so its client area covers the full monitor.
    assert!(is_borderless_fullscreen_candidate(
        WS_CAPTION,
        false,
        false,
        (-1, -31, 1921, 1081),
        Some(full_rect),
        &mon,
    ));
    // Normal captioned window with a visible title bar has client_top > monitor.top.
    assert!(!is_borderless_fullscreen_candidate(
        WS_CAPTION,
        false,
        false,
        full_rect,
        Some((0, 31, 1920, 1080)),
        &mon,
    ));
    // Maximized captioned window without WS_THICKFRAME must still be excluded.
    assert!(!is_borderless_fullscreen_candidate(
        WS_CAPTION,
        true,
        false,
        full_rect,
        Some(full_rect),
        &mon,
    ));
    // Resizable custom-titlebar window (WS_CAPTION | WS_THICKFRAME) must be excluded.
    assert!(!is_borderless_fullscreen_candidate(
        WS_CAPTION | WS_THICKFRAME,
        false,
        false,
        full_rect,
        Some(full_rect),
        &mon,
    ));
    // Captioned window with missing or empty client rect must be excluded.
    assert!(!is_borderless_fullscreen_candidate(
        WS_CAPTION,
        false,
        false,
        (-1, -31, 1921, 1081),
        None,
        &mon,
    ));
    assert!(!is_borderless_fullscreen_candidate(
        WS_CAPTION,
        false,
        false,
        (-1, -31, 1921, 1081),
        Some((0, 0, 0, 0)),
        &mon,
    ));
}

#[test]
fn fullscreen_hides_only_while_it_is_the_top_window_on_its_monitor() {
    // Each entry is one application window on the monitor, top of the z-order
    // first: (is borderless fullscreen, is always-on-top).
    let top_is_fullscreen = |windows: &[(bool, bool)]| {
        windows
            .iter()
            .find_map(|&(fullscreen, topmost)| fullscreen_scan_verdict(fullscreen, topmost))
            .unwrap_or(false)
    };
    // The game is in front.
    assert!(top_is_fullscreen(&[(true, false), (false, false)]));
    // Alt-tab to a browser while the game keeps running behind it.
    assert!(!top_is_fullscreen(&[(false, false), (true, false)]));
    // Back to the game.
    assert!(top_is_fullscreen(&[(true, false), (false, false)]));
    // A small always-on-top window (picture-in-picture, overlay) over the game.
    assert!(top_is_fullscreen(&[(false, true), (true, false)]));
    // An always-on-top fullscreen app counts too.
    assert!(top_is_fullscreen(&[(true, true)]));
    // No fullscreen window on this monitor, or none at all.
    assert!(!top_is_fullscreen(&[(false, true), (false, false)]));
    assert!(!top_is_fullscreen(&[]));
}

/// Runs the scan policy over `(ex_style, style, pid)` windows that all cover the
/// monitor exactly, top-most first, and returns the pid that hides the dock.
fn covering_windows_verdict(windows: &[(u32, u32, u32)]) -> u32 {
    let mon = monitor_from_raw(1, String::new(), (0, 0, 1920, 1080), 96, false);
    let rect = (mon.left, mon.top, mon.right, mon.bottom);
    let mut tops = FullscreenTops::new();
    for &(ex_style, style, pid) in windows {
        if joins_fullscreen_scan(ex_style, false) {
            record_fullscreen_step(
                &mut tops,
                mon.handle,
                is_borderless_fullscreen_candidate(style, false, false, rect, None, &mon),
                (ex_style & WS_EX_TOPMOST) != 0,
                pid,
            );
        }
    }
    fullscreen_pid_on_monitor(&tops, mon.handle)
}

#[test]
fn click_through_overlay_is_not_a_fullscreen_app() {
    const OVERLAY: u32 = 11;
    const GAME: u32 = 22;
    // A borderless desktop overlay: NOACTIVATE | LAYERED | APPWINDOW | TRANSPARENT |
    // ACCEPTFILES | TOPMOST over the whole monitor.
    let overlay = (0x080C_0038, 0x1408_0000, OVERLAY);
    assert_eq!(covering_windows_verdict(&[overlay]), 0);
    // The overlay does not hide the fullscreen app under it from the walk either.
    assert_eq!(covering_windows_verdict(&[overlay, (0, 0, GAME)]), GAME);
    // Neither does a click-through overlay that is not topmost.
    let not_topmost = (overlay.0 & !WS_EX_TOPMOST, overlay.1, OVERLAY);
    assert_eq!(covering_windows_verdict(&[not_topmost, (0, 0, GAME)]), GAME);
}

#[test]
fn borderless_windows_that_take_input_still_count_as_fullscreen() {
    for ex_style in [
        0,
        WS_EX_TOPMOST,
        WS_EX_LAYERED,
        WS_EX_LAYERED | WS_EX_TOPMOST,
        WS_EX_TRANSPARENT,
    ] {
        assert_eq!(
            covering_windows_verdict(&[(ex_style, 0, 7)]),
            7,
            "{ex_style:#x}"
        );
    }
}

#[test]
fn fullscreen_scan_keeps_the_taskbar_button_rule() {
    assert!(joins_fullscreen_scan(0, false));
    assert!(!joins_fullscreen_scan(0, true));
    assert!(joins_fullscreen_scan(WS_EX_APPWINDOW, true));
    assert!(!joins_fullscreen_scan(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_APPWINDOW,
        true
    ));
    assert!(!joins_fullscreen_scan(WS_EX_NOACTIVATE, false));
    assert!(joins_fullscreen_scan(
        WS_EX_NOACTIVATE | WS_EX_APPWINDOW,
        false
    ));
    assert!(!joins_fullscreen_scan(
        WS_EX_TOOLWINDOW | WS_EX_APPWINDOW,
        false
    ));
}

#[test]
fn fullscreen_hides_the_dock_only_while_it_owns_the_foreground() {
    const GAME: u32 = 4242;
    const OTHER: u32 = 9001;
    // Game in front: suppress the dock.
    assert!(fullscreen_suppresses_dock(GAME, GAME, false));
    // Alt-tabbed to another app (or to the desktop/start menu): keep it visible.
    assert!(!fullscreen_suppresses_dock(GAME, OTHER, false));
    // A screen-capture overlay over the fullscreen app keeps the dock hidden.
    assert!(fullscreen_suppresses_dock(GAME, OTHER, true));
    // No fullscreen window was found, or the foreground is unknown.
    assert!(!fullscreen_suppresses_dock(0, OTHER, false));
    assert!(!fullscreen_suppresses_dock(0, OTHER, true));
    assert!(!fullscreen_suppresses_dock(GAME, 0, false));
}

#[test]
fn single_pass_fullscreen_walk_matches_per_monitor_walks() {
    // Interleaved z-order across two monitors, top first:
    // (monitor, is borderless fullscreen, is always-on-top, pid).
    let z_order: &[(usize, bool, bool, u32)] = &[
        (1, false, true, 10),  // overlay above the game on monitor 1: keep walking
        (2, false, false, 20), // browser on top of monitor 2
        (1, true, false, 30),  // the game on monitor 1
        (2, true, false, 40),  // fullscreen app behind the browser on monitor 2
        (1, false, false, 50),
    ];
    let mut tops = FullscreenTops::new();
    for &(monitor, fullscreen, topmost, pid) in z_order {
        record_fullscreen_step(&mut tops, monitor, fullscreen, topmost, pid);
    }
    // Same verdicts as a dedicated walk per monitor.
    for monitor in [1, 2] {
        let per_monitor = z_order
            .iter()
            .filter(|window| window.0 == monitor)
            .find_map(|&(_, fullscreen, topmost, pid)| {
                fullscreen_scan_verdict(fullscreen, topmost).map(|found| found.then_some(pid))
            })
            .flatten()
            .unwrap_or(0);
        assert_eq!(fullscreen_pid_on_monitor(&tops, monitor), per_monitor);
    }
    assert_eq!(fullscreen_pid_on_monitor(&tops, 1), 30);
    assert_eq!(fullscreen_pid_on_monitor(&tops, 2), 0);
    // A monitor with no eligible window is never fullscreen.
    assert_eq!(fullscreen_pid_on_monitor(&tops, 3), 0);
}

#[test]
fn fullscreen_scan_cache_is_shared_until_generation_or_fallback_expires() {
    let mut cache = FullscreenScanCache::default();
    let mut scans = 0;
    let start = std::time::Instant::now();
    let mut scan_at = |cache: &mut FullscreenScanCache, at, force, generation, pid| {
        cache
            .tops_with(at, force, generation, || {
                scans += 1;
                vec![(1, pid)]
            })
            .to_vec()
    };
    assert_eq!(scan_at(&mut cache, start, false, 1, 7), vec![(1, 7)]);
    // Every other dock (and the island) reuses the same walk while the shell is quiet.
    let inside = start + FULLSCREEN_SCAN_FALLBACK_TTL / 2;
    assert_eq!(scan_at(&mut cache, inside, false, 1, 8), vec![(1, 7)]);
    // A window-set change reported by the shell refreshes on the next call.
    assert_eq!(scan_at(&mut cache, inside, false, 2, 9), vec![(1, 9)]);
    // An explicit recheck refreshes immediately.
    assert_eq!(scan_at(&mut cache, inside, true, 2, 10), vec![(1, 10)]);
    // The fallback covers events the shell did not deliver.
    let expired = inside + FULLSCREEN_SCAN_FALLBACK_TTL;
    assert_eq!(scan_at(&mut cache, expired, false, 2, 0), vec![(1, 0)]);
    let _ = scan_at;
    assert_eq!(scans, 4);
}

#[test]
fn capture_scan_reuses_its_answer_between_shell_changes_and_rate_limits_storms() {
    let start = std::time::Instant::now();
    let entry = |at, generation| {
        Some(CaptureScanEntry {
            at,
            monitor: 1,
            generation,
            found: true,
        })
    };
    assert_eq!(capture_scan_cached(None, start, 1, 1), None);
    // Within the rate floor even a changed window set reuses the answer.
    assert_eq!(
        capture_scan_cached(entry(start, 1), start + Duration::from_millis(100), 1, 2),
        Some(true)
    );
    // A quiet shell keeps the answer until the slow fallback expires.
    let quiet = start + CAPTURE_SCAN_MIN_INTERVAL;
    assert_eq!(
        capture_scan_cached(entry(start, 1), quiet, 1, 1),
        Some(true)
    );
    assert_eq!(
        capture_scan_cached(
            entry(start, 1),
            start + CAPTURE_SCAN_FALLBACK_TTL - Duration::from_millis(1),
            1,
            1
        ),
        Some(true)
    );
    assert_eq!(
        capture_scan_cached(entry(start, 1), start + CAPTURE_SCAN_FALLBACK_TTL, 1, 1),
        None
    );
    // A shell change past the floor scans again.
    assert_eq!(capture_scan_cached(entry(start, 1), quiet, 1, 2), None);
    // Another monitor never reuses the entry.
    assert_eq!(capture_scan_cached(entry(start, 1), quiet, 2, 1), None);
}

#[test]
fn snipping_tool_capture_surface_counts_as_an_overlay_but_its_editor_does_not() {
    use windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TOPMOST;
    let mon = MonitorInfo {
        handle: 1,
        device_name: "DISPLAY1".to_owned(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 3840,
        bottom: 2160,
        dpi_scale: 2.0,
        is_primary: true,
    };
    let snip = r"C:\Program Files\WindowsApps\Microsoft.ScreenSketch\SnippingTool.exe";
    // Win+Shift+S surface: topmost and covering the monitor (it keeps a caption style).
    assert!(is_capture_app_overlay(
        snip,
        WS_EX_TOPMOST,
        false,
        (0, 0, 3840, 2160),
        &mon
    ));
    // The editor left after a capture: a normal window, not topmost or monitor-sized.
    assert!(!is_capture_app_overlay(
        snip,
        0,
        false,
        (200, 100, 1800, 1200),
        &mon
    ));
    assert!(!is_capture_app_overlay(
        snip,
        WS_EX_TOPMOST,
        false,
        (200, 100, 1800, 1200),
        &mon
    ));
    assert!(!is_capture_app_overlay(
        snip,
        WS_EX_TOPMOST,
        true,
        (0, 0, 3840, 2160),
        &mon
    ));
    // Other topmost fullscreen apps are not capture overlays.
    assert!(!is_capture_app_overlay(
        r"C:\Games\game.exe",
        WS_EX_TOPMOST,
        false,
        (0, 0, 3840, 2160),
        &mon
    ));
}

#[test]
fn desktop_and_shell_classes_classify_as_desktop_or_empty() {
    for class_name in [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
    ] {
        assert!(is_desktop_or_shell_window_class(class_name));
        assert_eq!(
            classify_foreground_window(0x1234, false, Some(class_name)),
            ForegroundProbe::DesktopOrEmpty
        );
    }
    assert_eq!(
        classify_foreground_window(0, false, Some("Notepad")),
        ForegroundProbe::DesktopOrEmpty
    );
    assert_eq!(
        classify_foreground_window(0x1234, true, Some("OpenTaskbarDock")),
        ForegroundProbe::OwnProcess
    );
    for app_class in ["Notepad", "CabinetWClass", "Chrome_WidgetWin_1", ""] {
        assert!(!is_desktop_or_shell_window_class(app_class));
        assert_eq!(
            classify_foreground_window(0x1234, false, Some(app_class)),
            ForegroundProbe::Window(0x1234)
        );
    }
    assert_eq!(
        classify_foreground_window(0x1234, false, None),
        ForegroundProbe::Window(0x1234)
    );
}

#[test]
fn saved_monitor_migration_reports_only_real_rewrites() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-monitors-saved-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let path = dir.join("settings.json");
    let mut monitor = monitor_from_raw(1, r"\\.\DISPLAY1".into(), (0, 0, 1920, 1080), 96, true);
    monitor.stable_id = Some("monitor-aabb".into());

    let legacy = DockSettings {
        target_display: Some(monitor.device_name.clone()),
        ..DockSettings::default()
    };
    opentaskbar_core::settings::save_to(&path, &legacy)?;
    assert!(migrate_saved_monitor_bindings(
        &path,
        std::slice::from_ref(&monitor)
    ));
    assert_eq!(
        opentaskbar_core::settings::try_load_from(&path)?
            .target_display
            .as_deref(),
        Some("monitor-aabb")
    );
    // Already migrated: the call reads but reports no rewrite.
    assert!(!migrate_saved_monitor_bindings(
        &path,
        std::slice::from_ref(&monitor)
    ));

    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn click_through_transparent_overlays_do_not_trigger_capture_passthrough() {
    let mon = MonitorInfo {
        handle: 1,
        device_name: "DISPLAY1".into(),
        stable_id: None,
        left: 0,
        top: 0,
        right: 3840,
        bottom: 2160,
        dpi_scale: 1.0,
        is_primary: true,
    };
    let full = (0, 0, 3840, 2160);
    assert!(is_topmost_fullscreen_overlay(
        0,
        WS_EX_TOPMOST,
        false,
        full,
        &mon
    ));
    assert!(!is_topmost_fullscreen_overlay(
        0,
        WS_EX_TOPMOST | WS_EX_TRANSPARENT,
        false,
        full,
        &mon
    ));
    assert!(!is_capture_app_overlay(
        r"C:\Windows\System32\SnippingTool.exe",
        WS_EX_TOPMOST | WS_EX_TRANSPARENT,
        false,
        full,
        &mon
    ));
}

#[test]
fn stable_id_cache_skips_the_winrt_query_when_every_path_is_known() {
    use std::collections::HashMap;

    let mut cache = HashMap::from([("path-a".to_owned(), "id-a".to_owned())]);
    let resolved = cached_stable_ids(&mut cache, &["path-a".to_owned()], || {
        panic!("a fully cached request must not query WinRT")
    });
    assert_eq!(resolved["path-a"], "id-a");

    let resolved = cached_stable_ids(
        &mut cache,
        &["path-a".to_owned(), "path-b".to_owned()],
        || HashMap::from([("path-b".to_owned(), "id-b".to_owned())]),
    );
    assert_eq!(resolved["path-b"], "id-b");
    assert_eq!(
        resolved["path-a"], "id-a",
        "existing entries survive a merge"
    );
}

#[test]
fn stable_id_cache_retries_paths_a_failed_query_could_not_resolve() {
    use std::collections::HashMap;

    let mut cache = HashMap::new();
    let first = cached_stable_ids(&mut cache, &["path-a".to_owned()], HashMap::new);
    assert!(first.is_empty());
    let mut queried = false;
    let second = cached_stable_ids(&mut cache, &["path-a".to_owned()], || {
        queried = true;
        HashMap::from([("path-a".to_owned(), "id-a".to_owned())])
    });
    assert!(queried, "an unresolved path must be retried");
    assert_eq!(second["path-a"], "id-a");
}

#[test]
fn spanning_fullscreen_window_suppresses_every_covered_monitor() {
    let monitors = vec![
        monitor_from_raw(1, "DISPLAY1".to_owned(), (0, 0, 1920, 1080), 96, true),
        monitor_from_raw(2, "DISPLAY2".to_owned(), (1920, 0, 3840, 1080), 96, false),
    ];
    let mut tops = Vec::new();
    record_window_fullscreen_steps(
        &mut tops,
        &monitors,
        &FullscreenWindowProbe {
            nearest: 1,
            style: 0,
            is_zoomed: false,
            cloaked: false,
            rect: (0, 0, 3840, 1080),
            client_rect: None,
            topmost: false,
            pid: 42,
        },
    );
    assert_eq!(fullscreen_pid_on_monitor(&tops, 1), 42);
    assert_eq!(fullscreen_pid_on_monitor(&tops, 2), 42);
}
