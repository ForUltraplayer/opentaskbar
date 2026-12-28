use super::*;

const GUID: &str = "6D2B4F40-1234-4ABC-9DEF-0123456789AB";

#[test]
fn pin_key_prefers_canonical_guid() {
    let key = pin_key(
        Some(&format!("{{{GUID}}}")),
        Some(r"C:\Apps\Tray.EXE"),
        Some(7),
    );
    assert_eq!(key, "guid:6d2b4f40-1234-4abc-9def-0123456789ab");
}

#[test]
fn pin_key_falls_back_to_lowercase_path() {
    assert_eq!(
        pin_key(None, Some(r"C:\Apps\Tray.EXE"), Some(7)),
        r"path:c:\apps\tray.exe|7"
    );
    assert_eq!(pin_key(None, None, None), "");
    assert_eq!(
        pin_key(Some("not-a-guid"), Some("  X:\\A.EXE "), None),
        "path:x:\\a.exe"
    );
}

#[test]
fn matches_pin_supports_guid_path_and_legacy_uid() {
    let info = TrayIconInfo {
        key: pin_key(Some(GUID), Some(r"C:\Apps\Tray.exe"), Some(7)),
        name: "Tray".to_owned(),
        executable_path: r"C:\Apps\Tray.exe".to_owned(),
        guid: Some(GUID.to_lowercase()),
        uid: Some(7),
        is_promoted: false,
        snapshot: None,
    };
    assert!(matches_pin(
        &info,
        "guid:6d2b4f40-1234-4abc-9def-0123456789ab"
    ));
    assert!(matches_pin(&info, r"path:c:\apps\tray.exe"));
    assert!(matches_pin(
        &info,
        "GUID:6D2B4F40-1234-4ABC-9DEF-0123456789AB"
    ));
    assert!(matches_pin(&info, r"path:c:\apps\tray.exe|7"));
    assert!(matches_pin(&info, r"path:c:\apps\tray.exe|*"));
    assert!(!matches_pin(&info, r"path:c:\apps\other.exe"));
    assert!(!matches_pin(&info, r"path:c:\apps\tray.exe|8"));
    assert!(!matches_pin(&info, "  "));
}

#[test]
fn path_only_icon_does_not_match_guid_key() {
    let info = TrayIconInfo {
        key: pin_key(None, Some(r"C:\Apps\Tray.exe"), None),
        name: "Tray".to_owned(),
        executable_path: r"C:\Apps\Tray.exe".to_owned(),
        guid: None,
        uid: None,
        is_promoted: false,
        snapshot: None,
    };
    assert!(matches_pin(&info, r"path:c:\apps\tray.exe"));
    assert!(!matches_pin(
        &info,
        "guid:6d2b4f40-1234-4abc-9def-0123456789ab"
    ));
}

#[test]
fn normalize_guid_rejects_junk() {
    assert!(normalize_guid("1234").is_none());
    assert!(normalize_guid("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz").is_none());
    assert!(normalize_guid(GUID).is_some());
}

#[test]
fn clean_title_takes_first_line_and_removes_bidi_marks() {
    let title = clean_title(
        Some("\u{202a} My App \u{202c}\r\nsecond line"),
        r"C:\Apps\fallback.exe",
    );
    assert_eq!(title, "My App");
    assert_eq!(
        clean_title(Some(" \n "), r"C:\Apps\fallback.exe"),
        "fallback"
    );
}

#[test]
fn expand_env_keeps_unknown_variables() {
    assert_eq!(expand_env(r"C:\Apps\Tool.exe"), r"C:\Apps\Tool.exe");
    assert_eq!(
        expand_env(r"%OT_TEST_UNKNOWN_12345%\x"),
        r"%OT_TEST_UNKNOWN_12345%\x"
    );
}

#[test]
fn resolve_path_handles_known_folders_and_unresolved_guids() {
    let mut folders = HashMap::new();
    folders.insert(
        "{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}".to_owned(),
        r"C:\Users\Me\AppData".to_owned(),
    );
    assert_eq!(
        resolve_path(
            r"{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}\Local\app.exe",
            &folders
        ),
        r"C:\Users\Me\AppData\Local\app.exe"
    );
    assert_eq!(
        resolve_path(r"{11111111-2222-3333-4444-555555555555}\x.exe", &folders),
        ""
    );
}

#[test]
fn resolves_standard_windows_known_folders_without_registry_overrides() {
    let folders = HashMap::new();
    for (id, expected) in [
        (
            "6D809377-6AF0-444B-8957-A3773F02200E",
            windows::Win32::UI::Shell::FOLDERID_ProgramFilesX64,
        ),
        (
            "7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E",
            windows::Win32::UI::Shell::FOLDERID_ProgramFilesX86,
        ),
        (
            "1AC14E77-02E7-4E5D-B744-2EB1AE5198B7",
            windows::Win32::UI::Shell::FOLDERID_System,
        ),
        (
            "F38BF404-1D43-42F2-9305-67DE0B28FC23",
            windows::Win32::UI::Shell::FOLDERID_Windows,
        ),
        (
            "F1B32785-6FBA-4FCF-9D55-7B8E7F157091",
            windows::Win32::UI::Shell::FOLDERID_LocalAppData,
        ),
    ] {
        let resolved = resolve_path(&format!("{{{id}}}\\tray.exe"), &folders);
        // A 32-bit process cannot query FOLDERID_ProgramFilesX64 directly.
        // WOW64 provides ProgramW6432, while native x86 has no x64 directory.
        #[cfg(target_pointer_width = "32")]
        if expected == windows::Win32::UI::Shell::FOLDERID_ProgramFilesX64 {
            let fallback = std::env::var("ProgramW6432")
                .ok()
                .filter(|root| !root.is_empty())
                .map_or_else(String::new, |root| {
                    format!("{}\\tray.exe", root.trim_end_matches('\\'))
                });
            assert_eq!(resolved, fallback);
            continue;
        }
        // SAFETY: a built-in known folder and a valid output pointer.
        let path = unsafe {
            windows::Win32::UI::Shell::SHGetKnownFolderPath(
                &expected,
                windows::Win32::UI::Shell::KF_FLAG_DONT_VERIFY,
                None,
            )
        }
        .expect("standard known folder");
        // SAFETY: the shell returned a NUL-terminated string.
        let root = unsafe { path.to_string() }.expect("valid UTF-16 path");
        // SAFETY: free the shell allocation once.
        unsafe { CoTaskMemFree(Some(path.0.cast())) };
        assert_eq!(
            resolved,
            format!("{}\\tray.exe", root.trim_end_matches('\\'))
        );
    }
}

#[test]
fn duplicate_icon_keeps_promotion_and_first_nonempty_tooltip() {
    let mut icons = Vec::new();
    let mut seen = HashMap::new();
    for (tooltip, uid, promoted) in [
        (None, Some(7), false),
        (Some("Tray tooltip"), Some(7), true),
        (Some("Later tooltip"), Some(7), false),
        (None, Some(9), false),
    ] {
        let icon = registry_icon_record(
            Some(r"C:\Apps\Tray.exe"),
            tooltip,
            None,
            uid,
            promoted,
            &HashMap::new(),
        )
        .expect("valid tray icon");
        merge_registry_icon(&mut icons, &mut seen, icon, tooltip.is_some());
    }
    assert_eq!(icons.len(), 2);
    assert!(icons[0].is_promoted);
    assert_eq!(icons[0].name, "Tray tooltip");
    assert!(!icons[1].is_promoted);
}

#[test]
fn a_guid_belongs_to_the_recorded_executable_only() {
    assert_eq!(
        guid_record_ownership(Some(r"C:\Apps\Chat.exe"), r"c:\apps\chat.exe"),
        GuidOwnership::Confirmed
    );
    assert_eq!(
        guid_record_ownership(Some(r"C:\Apps\Chat.exe"), r"C:\Apps\Other.exe"),
        GuidOwnership::Denied
    );
    assert_eq!(
        guid_record_ownership(Some(r"C:\Apps\Chat.exe"), ""),
        GuidOwnership::Denied
    );
    assert_eq!(
        guid_record_ownership(None, r"C:\Apps\Chat.exe"),
        GuidOwnership::Denied
    );
    assert_eq!(
        guid_record_ownership(
            Some(r"{11111111-2222-3333-4444-555555555555}\app.exe"),
            r"C:\Apps\Chat.exe"
        ),
        GuidOwnership::Denied
    );
    assert_eq!(
        guid_ownership("not-a-guid", r"C:\Apps\Chat.exe"),
        GuidOwnership::Denied
    );
    assert_eq!(guid_ownership(GUID, ""), GuidOwnership::Denied);
}

#[test]
fn canonical_pin_key_unifies_raw_paths_and_legacy_keys() {
    let expected = r"path:c:\apps\tray.exe";
    assert_eq!(canonical_pin_key(r"C:\Apps\Tray.EXE"), expected);
    assert_eq!(canonical_pin_key(r"path:C:\Apps\Tray.exe"), expected);
    assert_eq!(
        canonical_pin_key(r"path:c:\apps\tray.exe|7"),
        r"path:c:\apps\tray.exe|7"
    );
    assert_eq!(canonical_pin_key(r"path:c:\apps\tray.exe|*"), expected);
    assert_eq!(
        canonical_pin_key(&format!("uid:7|{{{GUID}}}")),
        format!("guid:{}", GUID.to_lowercase())
    );
    assert_eq!(canonical_pin_key("  "), "");
}

#[test]
fn new_raw_path_pin_resolves_to_its_hosted_icon() {
    let info = TrayIconInfo {
        key: pin_key(Some(GUID), Some(r"C:\Apps\Tray.exe"), Some(9)),
        name: "Tray".to_owned(),
        executable_path: r"C:\Apps\Tray.exe".to_owned(),
        guid: Some(GUID.to_lowercase()),
        uid: Some(9),
        is_promoted: true,
        snapshot: None,
    };
    // Raw paths are what DockSettings stores for new pins.
    assert!(matches_pin(&info, r"C:\Apps\Tray.EXE"));
    assert!(pin_key_matches_path(
        r"C:\Apps\Tray.exe",
        r"c:\apps\TRAY.exe"
    ));
    assert!(!pin_keys_equal(
        r"path:c:\apps\tray.exe|9",
        r"C:\Apps\Tray.exe"
    ));
    assert!(!matches_pin(&info, r"C:\Apps\Other.exe"));
}

#[test]
fn registry_icon_record_keeps_system32_apps_but_drops_helpers() {
    let folders = HashMap::new();
    let record = registry_icon_record(
        Some(r"C:\Windows\System32\SecurityHealthSystray.exe"),
        Some("Windows Security"),
        Some(GUID),
        Some(3),
        true,
        &folders,
    )
    .expect("System32 tray icons are legitimate");
    assert_eq!(record.name, "Windows Security");
    assert_eq!(record.key, format!("guid:{}", GUID.to_lowercase()));
    assert!(record.is_promoted);

    let unpromoted = registry_icon_record(
        Some(r"C:\Apps\Discord.exe"),
        Some("Discord"),
        None,
        None,
        false,
        &folders,
    )
    .expect("normal tray app");
    assert!(!unpromoted.is_promoted);
    assert!(!is_helper_executable(r"C:\Apps\Other-x86.exe"));

    for helper in [
        r"C:\Windows\explorer.exe",
        r"C:\Windows\System32\rundll32.exe",
        r"C:\Apps\OpenTaskBar.exe",
        r"D:\Portable\OpenTaskbar-x86.exe",
        r"D:\Portable\OpenTaskBar-X86.EXE,0",
        r"C:\Windows\SystemApps\Microsoft.Windows.Cortana_cw5n1h2txyewy\SearchHost.exe",
    ] {
        assert!(registry_icon_record(Some(helper), None, None, None, false, &folders).is_none());
    }
    assert!(registry_icon_record(None, None, None, None, false, &folders).is_none());
    assert!(
        registry_icon_record(
            Some(r"{11111111-2222-3333-4444-555555555555}\app.exe"),
            None,
            None,
            None,
            false,
            &folders
        )
        .is_none()
    );
}

#[test]
fn legacy_uid_mismatch_does_not_match_icon() {
    let info = TrayIconInfo {
        key: pin_key(None, Some(r"C:\Apps\Tray.exe"), Some(7)),
        name: "Tray".to_owned(),
        executable_path: r"C:\Apps\Tray.exe".to_owned(),
        guid: None,
        uid: Some(7),
        is_promoted: false,
        snapshot: None,
    };
    assert!(matches_pin(&info, r"path:c:\apps\tray.exe|*"));
    assert!(!matches_pin(&info, r"path:c:\apps\tray.exe|8"));
}

#[test]
fn registry_snapshot_preserves_native_icon_pixels_and_alpha() {
    let rgba = image::RgbaImage::from_raw(2, 1, vec![10, 20, 30, 255, 40, 50, 60, 0]).unwrap();
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let icon = decode_icon_snapshot(encoded.get_ref()).unwrap();
    assert_eq!((icon.width, icon.height), (2, 1));
    assert_eq!(&*icon.pixels, &[30, 20, 10, 255, 60, 50, 40, 0]);
    assert!(decode_icon_snapshot(b"invalid PNG").is_none());
}
