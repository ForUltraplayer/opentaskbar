use super::*;

#[test]
fn ordinary_click_uses_desktop_only_when_host_is_elevated_or_unknown() {
    use ProcessElevation::{Elevated, NotElevated, Unknown};
    for (host, delegated) in [(Elevated, true), (Unknown, true), (NotElevated, false)] {
        let used_desktop = std::cell::Cell::new(None);
        dispatch_launch(
            false,
            host,
            || {
                used_desktop.set(Some(false));
                Ok(())
            },
            || {
                used_desktop.set(Some(true));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(used_desktop.get(), Some(delegated));
    }
}

#[test]
fn explicit_run_as_admin_always_preserves_the_runas_path() {
    use ProcessElevation::{Elevated, NotElevated, Unknown};
    for host in [Elevated, NotElevated, Unknown] {
        dispatch_launch(true, host, || Ok(()), || panic!("unexpected delegation")).unwrap();
    }
}

#[test]
fn failed_desktop_call_never_retries_an_ordinary_click_as_admin() {
    use windows::Win32::Foundation::E_ACCESSDENIED;
    let result = dispatch_launch(
        false,
        ProcessElevation::Elevated,
        || panic!("ordinary click must not fall back to the administrator"),
        || Err(E_ACCESSDENIED.into()),
    );
    assert_eq!(result.unwrap_err().code(), E_ACCESSDENIED);
}

#[test]
fn steam_helper_prefers_the_launcher_shortcut_without_special_arguments() {
    let helper = Path::new(r"C:\Apps\Steam\bin\cef\steamwebhelper.exe");
    let launcher = Path::new(r"C:\Apps\Steam\steam.exe");
    let ancestors: Vec<_> = helper.ancestors().skip(1).take(4).collect();
    assert!(is_helper(helper));
    assert_eq!(
        shortcut_rank(launcher, &ancestors, Some(launcher), false),
        Some((0, false))
    );
    assert_eq!(
        shortcut_rank(launcher, &ancestors, Some(launcher), true),
        Some((0, true))
    );
    assert_eq!(
        shortcut_rank(helper, &ancestors, Some(launcher), false),
        None
    );
    assert!(shortcut_rank(launcher, &ancestors, None, false).is_some());
    assert_eq!(
        shortcut_rank(
            Path::new(r"C:\Apps\Other\Other.exe"),
            &ancestors,
            None,
            false
        ),
        None
    );
}

#[test]
fn modern_helper_process_names_are_detected_without_matching_normal_apps() {
    for name in [
        "crashpad_handler.exe",
        "CrashpadHandler.exe",
        "chrome_crashpad_handler.exe",
        "gpu-process.exe",
        "gpu_process.exe",
        "utility.exe",
        "renderer.exe",
        "zygote.exe",
        "steamwebhelper.exe",
        "webhelper.exe",
        "cef103.exe",
        "cef.dll.exe",
        "CefSharp.BrowserSubprocess.exe",
    ] {
        assert!(is_helper_name(name), "{name} must be treated as a helper");
    }
    for name in [
        "steam.exe",
        "explorer.exe",
        "notepad.exe",
        "HelpSelector.exe",
        "Cefalo.exe",
        "MyUtility Billing.exe",
        "GPU Dashboard.exe",
    ] {
        assert!(!is_helper_name(name), "{name} must stay a normal app");
    }

    // A generic `bin` directory alone is not a helper marker.
    assert!(!is_helper(Path::new(r"C:\Apps\MyApp\bin\MyApp.exe")));
    assert!(is_helper(Path::new(
        r"C:\Apps\Steam\bin\cef\steamwebhelper.exe"
    )));
    assert!(is_helper(Path::new(
        r"C:\Apps\Chrome\Application\crashpad_handler.exe"
    )));
}

#[test]
fn an_unresolved_helper_is_refused_instead_of_launched() {
    let helper = Path::new(r"C:\Apps\Unknown\crashpad_handler.exe");
    let refusal =
        helper_launch_result(helper, None).expect_err("unresolved helper must be refused");
    assert!(refusal.contains("Refusing to launch unresolved helper"));
    let launcher = Path::new(r"C:\Apps\Unknown\Unknown.exe");
    assert_eq!(
        helper_launch_result(helper, Some(launcher.to_path_buf())).expect("mapped launcher"),
        launcher.to_string_lossy()
    );
    // The launch path must route helpers through the refusal decision and
    // never hand an empty/unresolved target to ShellExecuteExW.
    let src = include_str!("../../../src/pins/launch.rs");
    let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
    assert!(prod.contains("helper_launch_result(Path::new(exe), resolve_helper_target"));
    assert!(prod.contains("target.trim().is_empty()"));
}

#[test]
fn dock_launch_preserves_internet_shortcuts_and_normalizes_store_targets() {
    let internet_shortcut = r"C:\Shortcuts\Steam game.url";
    assert_eq!(
        resolve_app_target(internet_shortcut.to_owned(), None),
        internet_shortcut
    );
    assert_eq!(
        resolve_app_target(
            r"  shell:appsfolder\Example.Product_0123456789abc!Client  ".to_owned(),
            None
        ),
        r"shell:AppsFolder\Example.Product_0123456789abc!Client"
    );
    assert_eq!(
        resolve_app_target(
            r"::{4234d49b-0245-4df3-b780-3893943456e1}\Microsoft.Windows.Explorer".to_owned(),
            None
        ),
        r"shell:AppsFolder\Microsoft.Windows.Explorer"
    );
    assert_eq!(
            resolve_app_target(
                r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel".to_owned(),
                None
            ),
            r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"
        );
}

fn write_shortcut(path: &Path, target: &Path, arguments: &str) {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};

    // SAFETY: the caller holds a COM STA on this thread; the shell link and its
    // IPersistFile view are released before the apartment is torn down.
    unsafe {
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).expect("create shell link");
        link.SetPath(&HSTRING::from(target.as_os_str()))
            .expect("set shortcut target");
        link.SetArguments(&HSTRING::from(arguments))
            .expect("set shortcut arguments");
        link.cast::<IPersistFile>()
            .expect("shell link persist")
            .Save(&HSTRING::from(path.as_os_str()), true)
            .expect("save shortcut");
    }
}

#[test]
fn argument_bearing_shortcuts_launch_through_the_shortcut() {
    // The launch worker resolves shortcuts on its own STA; mirror that here.
    let _com = crate::com::ComApartment::sta();
    let dir = std::env::temp_dir().join(format!("opentaskbar-launch-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    let target = dir.join("Update.exe");
    fs::write(&target, b"").expect("fake target");
    let with_args = dir.join("Discord.lnk");
    let without_args = dir.join("Plain.lnk");
    write_shortcut(&with_args, &target, "--processStart Discord.exe");
    write_shortcut(&without_args, &target, "");

    let squirrel = resolve_app_target(with_args.to_string_lossy().into_owned(), None);
    let plain = resolve_app_target(without_args.to_string_lossy().into_owned(), None);

    // Dropping `--processStart Discord.exe` would start a bare `Update.exe` that
    // exits without opening anything.
    assert_eq!(squirrel, with_args.to_string_lossy());
    // Compare canonical paths: CI's `%TEMP%` may be an 8.3 alias while the shell
    // returns the long form for the same file.
    assert_eq!(
        fs::canonicalize(&plain).expect("plain target resolves"),
        fs::canonicalize(&target).expect("fixture target exists"),
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn chrome_profile_shortcut_round_trips_identity_and_launch_arguments() {
    use super::super::{
        create_chrome_shortcut, find_chrome_shortcut, pin_from_path, spec_matches_pin,
    };

    let _com = crate::com::ComApartment::sta().expect("COM apartment");
    let dir = std::env::temp_dir().join(format!("opentaskbar-chrome-pin-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    let target = dir.join("chrome.exe");
    fs::write(&target, b"").expect("fake target");
    let exe = target.to_str().expect("target path");
    let id = "Chrome.UserData.Profile6";
    let args = r#"--profile-directory="Profile 6""#;
    let path = create_chrome_shortcut(&dir, id, exe, args).expect("profile shortcut");
    let other = create_chrome_shortcut(
        &dir,
        "Chrome.UserData.Profile7",
        exe,
        r#"--profile-directory="Profile 7""#,
    )
    .expect("second profile shortcut");
    assert_ne!(path, other);
    let pin = pin_from_path(&path).expect("reload profile pin");
    assert_eq!(pin.aumid.as_deref(), Some(id));
    assert!(!spec_matches_pin(exe, &pin));
    assert!(spec_matches_pin(&path, &pin));
    assert_eq!(
        find_chrome_shortcut(&dir, exe, id, 0).as_deref(),
        Some(path.as_str())
    );
    assert_eq!(resolve_app_target(path.clone(), None), path);
    assert!(resolve_shortcut(&path).has_arguments);
    assert!(find_chrome_shortcut(&dir, exe, "Chrome.UserData.Profile8", 0).is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn disk_cleanup_drive_letter_validation_accepts_ascii_letters_and_rejects_untrusted_inputs() {
    for upper in 'A'..='Z' {
        let s = upper.to_string();
        assert_eq!(validate_drive_letter(&s), Some(upper));
    }
    for lower in 'a'..='z' {
        let s = lower.to_string();
        assert_eq!(
            validate_drive_letter(&s),
            Some(lower.to_ascii_uppercase()),
            "lowercase {lower} should normalize to uppercase"
        );
    }
    for bad in [
        "",
        " ",
        "C:",
        r"C:\",
        "CC",
        "1",
        "../",
        r"..\..\Windows",
        "C & calc.exe",
        "C;whoami",
        "C|dir",
        "C\0",
        "İ",
        "Ç",
    ] {
        assert_eq!(
            validate_drive_letter(bad),
            None,
            "{bad:?} must be rejected by drive-letter validation"
        );
    }
}

#[test]
fn disk_cleanup_target_resolves_cleanmgr_or_falls_back_to_storage_sense() {
    let sys_dir = Path::new(r"C:\Windows\System32");
    assert_eq!(
        resolve_disk_cleanup_target(Some(sys_dir), Some("c"), |_| true),
        DiskCleanupTarget::Cleanmgr(
            PathBuf::from(r"C:\Windows\System32\cleanmgr.exe"),
            "/d C".to_owned(),
        )
    );
    assert_eq!(
        resolve_disk_cleanup_target(Some(sys_dir), Some("D"), |_| true),
        DiskCleanupTarget::Cleanmgr(
            PathBuf::from(r"C:\Windows\System32\cleanmgr.exe"),
            "/d D".to_owned(),
        )
    );
    // Untrusted or missing drive letters never enter command arguments.
    assert_eq!(
        resolve_disk_cleanup_target(Some(sys_dir), Some("C & calc"), |_| true),
        DiskCleanupTarget::Cleanmgr(
            PathBuf::from(r"C:\Windows\System32\cleanmgr.exe"),
            String::new(),
        )
    );
    assert_eq!(
        resolve_disk_cleanup_target(Some(sys_dir), None, |_| true),
        DiskCleanupTarget::Cleanmgr(
            PathBuf::from(r"C:\Windows\System32\cleanmgr.exe"),
            String::new(),
        )
    );
    // Missing cleanmgr.exe (e.g. Server/LTSC) falls back to Storage Sense.
    assert_eq!(
        resolve_disk_cleanup_target(Some(sys_dir), Some("C"), |_| false),
        DiskCleanupTarget::StorageSenseFallback
    );
    // Missing or relative system directory falls back instead of using PATH.
    assert_eq!(
        resolve_disk_cleanup_target(None, Some("C"), |_| true),
        DiskCleanupTarget::StorageSenseFallback
    );
    assert_eq!(
        resolve_disk_cleanup_target(Some(Path::new("System32")), Some("C"), |_| true),
        DiskCleanupTarget::StorageSenseFallback
    );
}
