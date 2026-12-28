use super::*;

#[test]
fn package_name_in_buffer_validates_offsets() {
    let buffer: Vec<u16> = "ab\0\0cd\0".encode_utf16().collect();
    let base = buffer.as_ptr().addr();
    let unit = std::mem::size_of::<u16>();
    assert_eq!(
        package_name_in_buffer(&buffer, base, base),
        Some(&buffer[..3])
    );
    assert_eq!(
        package_name_in_buffer(&buffer, base, base + 4 * unit),
        Some(&buffer[4..7])
    );
    // Empty name, misaligned, before the buffer, past the end, unterminated tail.
    assert_eq!(package_name_in_buffer(&buffer, base, base + 2 * unit), None);
    assert_eq!(package_name_in_buffer(&buffer, base, base + 1), None);
    assert_eq!(package_name_in_buffer(&buffer, base, base - 1), None);
    assert_eq!(package_name_in_buffer(&buffer, base, 0), None);
    assert_eq!(package_name_in_buffer(&buffer, base, base + 7 * unit), None);
    assert_eq!(
        package_name_in_buffer(&buffer, base, base + 100 * unit),
        None
    );
    let unterminated = [1u16, 2, 3];
    let b = unterminated.as_ptr().addr();
    assert_eq!(package_name_in_buffer(&unterminated, b, b), None);
}

#[test]
fn stale_packaged_lnk_pin_is_detected_but_current_and_plain_pins_are_not() {
    let mk = |target: Option<&str>| PinnedApp {
        name: "WhatsApp".into(),
        launch_path: r"C:\Pins\WhatsApp.Root.lnk".into(),
        target_exe: target.map(str::to_owned),
        aumid: Some("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!WhatsApp".into()),
        icon_source: r"shell:AppsFolder\5319275A.WhatsAppDesktop_cv1g1gvanyjgm!WhatsApp".into(),
    };
    let stale = mk(Some(
        r"C:\Program Files\WindowsApps\5319275A.WhatsAppDesktop_2.2645.101.0_x64__cv1g1gvanyjgm\WhatsApp.Root.exe",
    ));
    assert!(
        is_stale_packaged_pin_with(&stale, |_| false),
        "superseded WindowsApps version folder must read as stale"
    );

    let current = mk(Some(
        r"C:\Program Files\WindowsApps\5319275A.WhatsAppDesktop_2.2647.101.0_x64__cv1g1gvanyjgm\WhatsApp.Root.exe",
    ));
    assert!(
        !is_stale_packaged_pin_with(&current, |_| true),
        "the installed version must survive"
    );

    let plain = mk(Some(r"C:\Apps\missing.exe"));
    assert!(
        !is_stale_packaged_pin_with(&plain, |_| false),
        "only WindowsApps targets are filtered; other missing exes stay"
    );

    let no_target = mk(None);
    assert!(!is_stale_packaged_pin_with(&no_target, |_| false));

    let forward_slashes = mk(Some(
        "C:/Program Files/WindowsApps/5319275A.WhatsAppDesktop_2.2645.101.0_x64__cv1g1gvanyjgm/WhatsApp.Root.exe",
    ));
    assert!(is_stale_packaged_pin_with(&forward_slashes, |_| false));
}

#[test]
fn legacy_pin_json_defaults_aumid_and_omits_it_when_serializing() {
    let json =
        r#"{"name":"App","launch_path":"app.exe","target_exe":null,"icon_source":"app.exe"}"#;
    let mut pin: PinnedApp = serde_json::from_str(json).unwrap();
    assert!(pin.aumid.is_none());
    assert!(serde_json::to_value(&pin).unwrap().get("aumid").is_none());
    pin.aumid = Some(EXPLORER_AUMID.to_owned());
    let decoded: PinnedApp = serde_json::from_value(serde_json::to_value(&pin).unwrap()).unwrap();
    assert_eq!(decoded.aumid.as_deref(), Some(EXPLORER_AUMID));
}

#[test]
fn tray_wake_target_resolves_plain_shortcuts_only() {
    // Plain executable pins wake themselves; non-executables never wake.
    assert_eq!(
        tray_wake_target_exe(r"C:\Apps\WinAuth.exe").as_deref(),
        Some(r"C:\Apps\WinAuth.exe")
    );
    assert_eq!(tray_wake_target_exe(r"C:\Apps\notes.txt"), None);
    assert_eq!(
        tray_wake_target_exe(r"C:\Windows\System32\ApplicationFrameHost.exe"),
        None
    );

    // A plain shortcut target is wakeable; arguments, an AUMID, a packaged
    // target or a non-executable target keep launch semantics instead.
    assert_eq!(
        tray_wake_target_from_meta(Some(r"C:\Apps\WinAuth.exe"), false, None).as_deref(),
        Some(r"C:\Apps\WinAuth.exe")
    );
    assert_eq!(
        tray_wake_target_from_meta(Some(r"C:\Apps\browser.exe"), true, None),
        None
    );
    assert_eq!(
        tray_wake_target_from_meta(Some(r"C:\Apps\app.exe"), false, Some("Example.App")),
        None
    );
    assert_eq!(
        tray_wake_target_from_meta(
            Some(r"C:\Program Files\WindowsApps\Example_1.0\app.exe"),
            false,
            None
        ),
        None
    );
    assert_eq!(
        tray_wake_target_from_meta(Some(r"C:\Apps\folder"), false, None),
        None
    );
    assert_eq!(tray_wake_target_from_meta(None, false, None), None);
}

#[test]
fn tray_wake_target_excludes_browsers_and_shell_hosts() {
    assert!(can_attempt_tray_wake(r"C:\Apps\WinAuth.exe"));
    assert!(can_attempt_tray_wake(r"C:\Pins\WinAuth.lnk"));
    assert!(!can_attempt_tray_wake(r"C:\Apps\notes.txt"));
    assert!(!can_attempt_tray_wake(
        r"shell:AppsFolder\Microsoft.Windows.Explorer"
    ));

    for path in [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Mozilla Firefox\firefox.exe",
        r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
        r"C:\Windows\System32\cmd.exe",
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        r"C:\Program Files\PowerShell\7\pwsh.exe",
        r"C:\Users\Me\AppData\Local\Microsoft\WindowsApps\wt.exe",
        r"C:\Windows\explorer.exe",
    ] {
        assert!(!can_attempt_tray_wake(path), "expected excluded: {path}");
        assert_eq!(tray_wake_target_exe(path), None, "expected None: {path}");
        assert_eq!(
            tray_wake_target_from_meta(Some(path), false, None),
            None,
            "expected meta None: {path}"
        );
    }
}

#[test]
fn icon_candidates_prefer_appsfolder_and_exclude_frame_host() {
    assert_eq!(
        icon_candidates_for_app(
            Some(EXPLORER_AUMID),
            r"C:\Windows\explorer.exe",
            Some("Explorer.lnk"),
        ),
        [
            r"shell:AppsFolder\Microsoft.Windows.Explorer",
            r"C:\Windows\explorer.exe",
            "Explorer.lnk",
        ]
    );
    assert_eq!(
        icon_candidates_for_app(
            Some("Example.App_0123456789abc!App"),
            r"C:\Windows\System32\ApplicationFrameHost.exe",
            None,
        ),
        [r"shell:AppsFolder\Example.App_0123456789abc!App"]
    );
    assert_eq!(
        icon_candidates_for_app(
            Some("Microsoft.VisualStudioCode"),
            r"C:\Apps\Code\Code.exe",
            Some(r"C:\Links\Code.lnk"),
        ),
        // The executable outranks the shortcut so a plated tile from shell
        // extraction of the `.lnk` cannot win over the plain exe glyph.
        [r"C:\Apps\Code\Code.exe", r"C:\Links\Code.lnk"]
    );
}

#[test]
fn icon_candidates_prefer_sibling_branded_ico() {
    let dir = std::env::temp_dir().join(format!(
        "ot-pins-sibling-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("LibreWolf.exe");
    let ico = dir.join("LibreWolf.ico");
    fs::write(&exe, b"exe").unwrap();
    fs::write(&ico, b"ico").unwrap();
    let exe_str = exe.to_string_lossy().into_owned();
    let ico_str = ico.to_string_lossy().into_owned();

    let candidates = icon_candidates_for_app(None, &exe_str, None);
    assert_eq!(
        candidates.first().map(String::as_str),
        Some(ico_str.as_str())
    );
    assert_eq!(
        candidates.last().map(String::as_str),
        Some(exe_str.as_str())
    );

    // Packaged apps keep AppsFolder artwork as the highest-priority source.
    let packaged = icon_candidates_for_app(Some(EXPLORER_AUMID), &exe_str, None);
    assert_eq!(
        packaged.first().map(String::as_str),
        Some(r"shell:AppsFolder\Microsoft.Windows.Explorer")
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn appsfolder_pins_bypass_filesystem_exists_checks() {
    let explorer = pin_from_path(r"shell:appsfolder\Microsoft.Windows.Explorer").unwrap();
    assert_eq!(explorer.aumid.as_deref(), Some(EXPLORER_AUMID));
    assert_eq!(
        explorer.launch_path,
        r"shell:AppsFolder\Microsoft.Windows.Explorer"
    );

    let settings = pin_from_path(
            r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
        )
        .unwrap();
    // The shell's localized display name ("Settings", "Ayarlar", ...) wins;
    // the package-name fallback must never leak through.
    assert_ne!(settings.name.trim(), "");
    assert!(!settings.name.contains("immersivecontrolpanel"));
    assert_eq!(
        settings.aumid.as_deref(),
        Some("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel")
    );
    assert_eq!(
        settings.icon_source,
        r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"
    );
}

#[test]
fn explorer_store_shortcut_preserves_non_default_application_id() {
    let args = r#"/separate,"SHELL:AppsFolder\Example.Product_0123456789abc!Client""#;
    assert_eq!(
        explorer_arguments_aumid(args),
        Some("Example.Product_0123456789abc!Client")
    );
    assert_eq!(
        explorer_arguments_aumid(r"shell:AppsFolder\Chrome.Profile"),
        None
    );
}

#[test]
fn package_manifest_selects_the_application_for_the_executable() {
    let xml = r#"<Package xmlns="urn:test">
            <Applications>
                <Application Id="Main" Executable="Main.exe"/>
                <Application Executable="tools/Second.exe" Id="Second"/>
            </Applications>
        </Package>"#;
    assert_eq!(
        manifest_app_id(xml, r"tools\SECOND.EXE").as_deref(),
        Some("Second")
    );
    assert_eq!(manifest_app_id(xml, "Unknown.exe"), None);
    assert_eq!(manifest_app_id("<invalid>", "Unknown.exe"), None);
}

#[test]
fn manifest_application_resolves_display_name_and_executable() {
    let xml = r#"<Package xmlns="urn:test">
            <Properties><DisplayName>Example App</DisplayName></Properties>
            <Applications>
                <Application Id="Client" Executable="Client.exe">
                    <VisualElements DisplayName="Example Client"/>
                </Application>
            </Applications>
        </Package>"#;
    assert_eq!(
        manifest_application(xml, "client"),
        Some((
            Some("Example Client".to_owned()),
            Some("Client.exe".to_owned())
        ))
    );
    assert_eq!(manifest_application(xml, "Missing"), None);
}

#[test]
fn packaged_pin_import_degrades_gracefully_without_taskband() {
    assert!(resolve_packaged_app("not-an-aumid").is_none());
    // No Explorer Taskband on CI: must return an empty list, never panic.
    let _ = import_packaged_pins();
}

#[test]
fn pin_identity_deduplicates_matching_launch_paths_and_aumids() {
    let aumid = "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App";
    let apps_folder = format!("{APPS_FOLDER_PREFIX}{aumid}");
    let taskband_pin = PinnedApp {
            name: "Terminal".into(),
            launch_path: apps_folder.clone(),
            target_exe: Some(
                r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.0_x64__8wekyb3d8bbwe\WindowsTerminal.exe"
                    .into(),
            ),
            aumid: Some(aumid.into()),
            icon_source: apps_folder.clone(),
        };
    let legacy_shortcut_pin = PinnedApp {
            name: "Windows Terminal".into(),
            launch_path: r"C:\Users\Test\Terminal.lnk".into(),
            target_exe: Some(
                r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.0_x64__8wekyb3d8bbwe\WindowsTerminal.exe"
                    .into(),
            ),
            aumid: Some(aumid.to_ascii_lowercase()),
            icon_source: apps_folder.clone(),
        };
    let apps_folder_no_aumid_field = PinnedApp {
        name: "Terminal".into(),
        launch_path: apps_folder.to_ascii_lowercase(),
        target_exe: None,
        aumid: None,
        icon_source: apps_folder,
    };
    let other_pin = PinnedApp {
        name: "Notepad".into(),
        launch_path: r"C:\Windows\System32\notepad.exe".into(),
        target_exe: Some(r"C:\Windows\System32\notepad.exe".into()),
        aumid: None,
        icon_source: r"C:\Windows\System32\notepad.exe".into(),
    };

    assert!(pins_share_identity(&taskband_pin, &legacy_shortcut_pin));
    assert!(pins_share_identity(
        &taskband_pin,
        &apps_folder_no_aumid_field
    ));
    assert!(pins_share_identity(
        &legacy_shortcut_pin,
        &apps_folder_no_aumid_field
    ));
    assert!(!pins_share_identity(&taskband_pin, &other_pin));
    assert!(spec_matches_pin(
        r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.0_x64__8wekyb3d8bbwe\WindowsTerminal.exe",
        &taskband_pin
    ));
    assert!(spec_matches_pin(
        r"SHELL:AppsFolder\microsoft.windowsterminal_8wekyb3d8bbwe!app",
        &legacy_shortcut_pin
    ));

    // Classic exe pin with no AUMID: the exe path spec must match via the
    // resolved target, and two shortcuts to the same exe share identity.
    let classic_pin = PinnedApp {
        name: "Tool".into(),
        launch_path: r"C:\Users\Test\Desktop\Tool.lnk".into(),
        target_exe: Some(r"C:\Tools\tool.exe".into()),
        aumid: None,
        icon_source: r"C:\Tools\tool.exe".into(),
    };
    let classic_copy = PinnedApp {
        name: "Tool copy".into(),
        launch_path: r"C:\Users\Test\Start Menu\Tool.lnk".into(),
        target_exe: Some(r"c:\tools\TOOL.exe".into()),
        aumid: None,
        icon_source: r"C:\Tools\tool.exe".into(),
    };
    assert!(spec_matches_pin(r"C:\Tools\tool.exe", &classic_pin));
    assert!(pins_share_identity(&classic_pin, &classic_copy));
    assert!(!pins_share_identity(&classic_pin, &other_pin));
}

#[test]
fn explorer_pins_launch_explorer_exe_directly() {
    // The default File Explorer pin must never be handed to the shell as a raw
    // AppsFolder spec: ShellExecuteExW on it shows an error dialog on some installs.
    let target = explorer_launch_target(r"shell:AppsFolder\Microsoft.Windows.Explorer")
        .expect("Explorer AppsFolder pin resolves to a direct explorer.exe target");
    assert!(target.to_ascii_lowercase().ends_with("explorer.exe"));
    // ASCII case-insensitive, whitespace-tolerant, both AppsFolder prefixes.
    assert_eq!(
        explorer_launch_target(r"  SHELL:AppsFolder\MICROSOFT.WINDOWS.EXPLORER  ").as_deref(),
        Some(target.as_str())
    );
    assert_eq!(
        explorer_launch_target(
            r"::{4234d49b-0245-4df3-b780-3893943456e1}\Microsoft.Windows.Explorer"
        )
        .as_deref(),
        Some(target.as_str())
    );
    // Packaged apps and plain executables keep their own launch contract.
    assert_eq!(
        explorer_launch_target(
            r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"
        ),
        None
    );
    assert_eq!(explorer_launch_target(r"C:\Windows\explorer.exe"), None);
}

#[test]
fn registered_app_name_skips_ids_the_shell_already_resolves() {
    // Packaged apps and Explorer keep their dedicated resolution paths; blank ids
    // never reach the shell.
    assert_eq!(registered_app_name(""), None);
    assert_eq!(registered_app_name("   "), None);
    assert_eq!(registered_app_name(EXPLORER_AUMID), None);
    assert_eq!(
        registered_app_name("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"),
        None
    );
}

#[test]
fn registered_app_name_misses_unregistered_classic_ids() {
    assert_eq!(
        registered_app_name("OpenTaskbar.Tests.Unregistered.5f0c2a"),
        None
    );
}

/// Serializes the tests that invalidate the process-wide identity memo, so one
/// cannot clear it between another test's warm lookup and its assertion.
static IDENTITY_MEMO_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn windowsapps_aumid_resolution_is_memoized_until_invalidation() {
    let _guard = IDENTITY_MEMO_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let root = std::env::temp_dir().join(format!("otb-memo-{}", std::process::id()));
    let package_root = root
        .join("WindowsApps")
        .join("OtbMemo.Test_1.2.3.4_x64__abcdefghjk1me");
    let app_dir = package_root.join("App");
    std::fs::create_dir_all(&app_dir).unwrap();
    let exe = app_dir.join("OtbApp.exe");
    let manifest = r#"<?xml version="1.0" encoding="utf-8"?><Package><Applications><Application Id="App" Executable="App\OtbApp.exe"/></Applications></Package>"#;
    std::fs::write(&exe, b"").unwrap();
    std::fs::write(package_root.join("AppxManifest.xml"), manifest).unwrap();
    let exe_path = exe.to_string_lossy().into_owned();

    let first = resolve_windowsapps_aumid(&exe_path);
    assert_eq!(
        first.as_deref(),
        Some("OtbMemo.Test_abcdefghjk1me!App"),
        "fresh resolution must read the manifest"
    );

    // Change the manifest on disk: a warm memo hit must still return the
    // resolved-at-insertion identity.
    std::fs::write(
        package_root.join("AppxManifest.xml"),
        manifest.replace("Id=\"App\"", "Id=\"Other\""),
    )
    .unwrap();
    assert_eq!(
        resolve_windowsapps_aumid(&exe_path).as_deref(),
        Some("OtbMemo.Test_abcdefghjk1me!App"),
        "memoized resolution must not reread the manifest"
    );

    invalidate_identity_memos();
    assert_eq!(
        resolve_windowsapps_aumid(&exe_path).as_deref(),
        Some("OtbMemo.Test_abcdefghjk1me!Other"),
        "invalidation must re-resolve from the manifest"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn packaged_app_resolution_is_stable_across_memo_warmup() {
    let _guard = IDENTITY_MEMO_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    invalidate_identity_memos();
    let aumid = "OtbMemo.Test_abcdefghjk1me!App";
    let first = resolve_packaged_app(aumid);
    let second = resolve_packaged_app(aumid);
    invalidate_identity_memos();
    let third = resolve_packaged_app(aumid);
    for pin in [&second, &third] {
        let first = first.as_ref().unwrap();
        let pin = pin.as_ref().unwrap();
        assert_eq!(pin.launch_path, first.launch_path);
        assert_eq!(pin.aumid, first.aumid);
        assert_eq!(pin.icon_source, first.icon_source);
        assert_eq!(pin.target_exe, first.target_exe);
    }
}

#[test]
fn pin_cache_roundtrips_and_revalidates_entries() {
    let root = std::env::temp_dir().join(format!("otb-pin-cache-{}", std::process::id()));
    let cache_path = root.join("nested").join("pin-cache.json");
    let shortcut = root.join("App.lnk");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&shortcut, b"shortcut-bytes").unwrap();
    let launch_path = shortcut.to_string_lossy().into_owned();
    let meta = std::fs::metadata(&shortcut).unwrap();
    let language = "en-US";

    // Missing cache is a miss.
    let mut cache = PinCache::load(&cache_path);
    assert!(cache.cached(&launch_path, &meta, language).is_none());

    // Store and persist atomically (the directory is created on demand).
    let entry = PinCacheEntry {
        schema: PIN_CACHE_SCHEMA,
        launch_path: launch_path.clone(),
        lnk_len: meta.len(),
        lnk_mtime_ns: file_mtime_ns(&meta),
        language: language.to_owned(),
        resolved_at: now_unix(),
        name: "App".to_owned(),
        target_exe: None,
        aumid: Some("Otb.Test_abcdefghjk1me!App".to_owned()),
        icon_source: "shell:AppsFolder\\Otb.Test_abcdefghjk1me!App".to_owned(),
    };
    cache
        .entries
        .insert(launch_path.to_lowercase(), entry.clone());
    cache.dirty = true;
    cache.save(&cache_path);
    assert!(cache_path.is_file());

    let cache = PinCache::load(&cache_path);
    assert_eq!(cache.cached(&launch_path, &meta, language), Some(&entry));
    // A different UI language must not reuse the localized name.
    assert!(cache.cached(&launch_path, &meta, "tr-TR").is_none());

    // An entry older than the TTL is a miss even when everything else matches.
    let mut stale = PinCache::load(&cache_path);
    stale
        .entries
        .get_mut(&launch_path.to_lowercase())
        .unwrap()
        .resolved_at = now_unix() - PIN_CACHE_MAX_AGE_SECS - 1;
    assert!(stale.cached(&launch_path, &meta, language).is_none());

    // A changed shortcut (different length) is a miss.
    std::fs::write(&shortcut, b"shortcut-bytes-changed").unwrap();
    let changed = std::fs::metadata(&shortcut).unwrap();
    assert!(cache.cached(&launch_path, &changed, language).is_none());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pin_cache_ignores_corrupt_or_foreign_schema_files() {
    let root = std::env::temp_dir().join(format!("otb-pin-cache-corrupt-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let cache_path = root.join("pin-cache.json");

    std::fs::write(&cache_path, b"{not json").unwrap();
    let cache = PinCache::load(&cache_path);
    assert!(cache.entries.is_empty());
    assert!(cache.dirty, "a corrupt cache must be rewritten on save");

    std::fs::write(
        &cache_path,
        format!(r#"{{"schema":{},"entries":[]}}"#, PIN_CACHE_SCHEMA + 1),
    )
    .unwrap();
    let cache = PinCache::load(&cache_path);
    assert!(cache.dirty, "a foreign schema must be rewritten on save");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pin_cache_rejects_entries_whose_target_disappeared() {
    let root = std::env::temp_dir().join(format!("otb-pin-cache-target-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let shortcut = root.join("App.lnk");
    std::fs::write(&shortcut, b"x").unwrap();
    let meta = std::fs::metadata(&shortcut).unwrap();
    let launch_path = shortcut.to_string_lossy().into_owned();
    let missing_target = root.join("gone.exe");

    let mut cache = PinCache::default();
    cache.entries.insert(
        launch_path.to_lowercase(),
        PinCacheEntry {
            schema: PIN_CACHE_SCHEMA,
            launch_path: launch_path.clone(),
            lnk_len: meta.len(),
            lnk_mtime_ns: file_mtime_ns(&meta),
            language: "en-US".to_owned(),
            resolved_at: now_unix(),
            name: "App".to_owned(),
            target_exe: Some(missing_target.to_string_lossy().into_owned()),
            aumid: None,
            icon_source: "App.exe".to_owned(),
        },
    );
    assert!(
        cache.cached(&launch_path, &meta, "en-US").is_none(),
        "an uninstalled target must force a live re-resolution"
    );
    std::fs::write(&missing_target, b"").unwrap();
    assert!(cache.cached(&launch_path, &meta, "en-US").is_some());

    // WindowsApps targets are ACL-protected: a non-elevated process cannot
    // stat them even when installed, so they must not invalidate the entry.
    cache
        .entries
        .get_mut(&launch_path.to_lowercase())
        .unwrap()
        .target_exe = Some(r"C:\Program Files\WindowsApps\Pkg_1.0_x64__abc\App.exe".to_owned());
    assert!(cache.cached(&launch_path, &meta, "en-US").is_some());

    let _ = std::fs::remove_dir_all(&root);
}

fn test_cache_entry(target_exe: Option<&str>, aumid: Option<&str>) -> PinCacheEntry {
    PinCacheEntry {
        schema: PIN_CACHE_SCHEMA,
        launch_path: r"C:\App.lnk".to_owned(),
        lnk_len: 1,
        lnk_mtime_ns: 1,
        language: "en-US".to_owned(),
        resolved_at: 1_000,
        name: "App".to_owned(),
        target_exe: target_exe.map(str::to_owned),
        aumid: aumid.map(str::to_owned),
        icon_source: String::new(),
    }
}

#[test]
fn pin_cache_fallback_entries_expire_sooner_and_future_stamps_never_count_as_fresh() {
    let complete = test_cache_entry(Some(r"C:\App.exe"), None);
    let fallback = test_cache_entry(None, None);
    let now = complete.resolved_at;
    // A complete entry lives for the full TTL.
    assert!(entry_fresh(&complete, now));
    assert!(entry_fresh(&complete, now + PIN_CACHE_MAX_AGE_SECS - 1));
    assert!(!entry_fresh(&complete, now + PIN_CACHE_MAX_AGE_SECS));
    // A fallback (nothing resolved) is retried after an hour.
    assert!(entry_fresh(
        &fallback,
        now + PIN_CACHE_FALLBACK_MAX_AGE_SECS - 1
    ));
    assert!(!entry_fresh(
        &fallback,
        now + PIN_CACHE_FALLBACK_MAX_AGE_SECS
    ));
    // A future timestamp (clock moved back) is expired, not age zero.
    assert!(!entry_fresh(&complete, now - 1));
}

#[test]
fn pin_cache_evicts_the_oldest_entry_instead_of_clearing() {
    let mut cache = PinCache::default();
    for index in 0..PIN_CACHE_MAX_ENTRIES {
        let mut entry = test_cache_entry(Some(r"C:\App.exe"), None);
        entry.launch_path = format!(r"C:\pin-{index:04}.lnk");
        entry.resolved_at = 1_000 + index as u64;
        cache
            .entries
            .insert(entry.launch_path.to_lowercase(), entry);
    }
    cache.evict_for_insert(r"c:\new.lnk");
    assert_eq!(cache.entries.len(), PIN_CACHE_MAX_ENTRIES - 1);
    assert!(!cache.entries.contains_key(r"c:\pin-0000.lnk"));
    assert!(cache.entries.contains_key(r"c:\pin-0001.lnk"));
    // Inserting an existing key never evicts.
    let existing = cache.entries.keys().next().unwrap().clone();
    cache.evict_for_insert(&existing);
    assert_eq!(cache.entries.len(), PIN_CACHE_MAX_ENTRIES - 1);
}

#[test]
fn pin_cache_load_bounds_file_size_and_entry_count() {
    let root = std::env::temp_dir().join(format!("otb-pin-cache-bounds-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("pin-cache.json");

    // An oversized file is rejected without being deserialized.
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(PIN_CACHE_MAX_BYTES + 1).unwrap();
    drop(file);
    let cache = PinCache::load(&path);
    assert!(cache.entries.is_empty());
    assert!(cache.dirty);

    // More entries than the cap are truncated, with the excess scheduled for
    // rewrite.
    let entries: Vec<PinCacheEntry> = (0..PIN_CACHE_MAX_ENTRIES + 5)
        .map(|index| {
            let mut entry = test_cache_entry(Some(r"C:\App.exe"), None);
            entry.launch_path = format!(r"C:\pin-{index}.lnk");
            entry
        })
        .collect();
    let json = serde_json::to_vec(&PinCacheFile {
        schema: PIN_CACHE_SCHEMA,
        entries,
    })
    .unwrap();
    std::fs::write(&path, json).unwrap();
    let cache = PinCache::load(&path);
    assert_eq!(cache.entries.len(), PIN_CACHE_MAX_ENTRIES);
    assert!(cache.dirty);

    let _ = std::fs::remove_dir_all(&root);
}
