use super::*;

#[test]
fn status_variants_are_comparable_and_distinct() {
    let all = [
        JumpListStatus::Ready,
        JumpListStatus::Empty,
        JumpListStatus::IdentityUnavailable,
        JumpListStatus::Unsupported,
        JumpListStatus::Unavailable,
    ];
    for (index, status) in all.iter().enumerate() {
        for (other_index, other) in all.iter().enumerate() {
            assert_eq!(status == other, index == other_index);
        }
    }
}

#[test]
fn entries_and_groups_preserve_titles_and_separators() {
    let source = JumpListIconSource {
        icon_path: r"C:\Program Files\App\app.exe".to_owned(),
        icon_index: -101,
        target_path: r"C:\Program Files\App\app.exe".to_owned(),
        app_user_model_id: String::new(),
        is_task: true,
        fallback_app_id: String::new(),
    };
    let entry = JumpListEntry {
        command_id: 7,
        title: "Private window".to_owned(),
        icon: None,
        icon_source: Some(source.clone()),
        is_separator: false,
    };
    let separator = JumpListEntry {
        command_id: 0,
        title: String::new(),
        icon: None,
        icon_source: None,
        is_separator: true,
    };
    let group = JumpListGroup {
        kind: JumpListGroupKind::Tasks,
        title: "Tasks".to_owned(),
        entries: vec![entry.clone(), separator.clone()],
    };
    assert_eq!(group.entries.len(), 2);
    assert_eq!(group.entries[0].title, "Private window");
    assert_eq!(group.entries[0].command_id, 7);
    assert_eq!(group.entries[0].icon_source.as_ref(), Some(&source));
    assert!(group.entries[1].is_separator);
    assert_eq!(group.entries[1].command_id, 0);
    assert_eq!(entry, group.entries[0].clone());
    assert_eq!(separator, group.entries[1].clone());
}

#[test]
fn wide_strings_round_trip_including_non_ascii() {
    let original = "Özel Görevler, özel pencere";
    let encoded = wide(original);
    assert_eq!(encoded.last(), Some(&0));
    assert_eq!(from_wide(encoded.as_ptr()), original);
    assert_eq!(from_wide_buffer(&encoded), original);
}

#[test]
fn icon_source_cache_keys_distinguish_positive_negative_and_fallback_tiers() {
    let pos = JumpListIconSource {
        icon_path: r"C:\Apps\Foo, Bar\app.dll".to_owned(),
        icon_index: 3,
        ..Default::default()
    };
    let neg = JumpListIconSource {
        icon_path: r"C:\Apps\Foo, Bar\app.dll".to_owned(),
        icon_index: -101,
        ..Default::default()
    };
    assert_ne!(pos.cache_key(), neg.cache_key());
    assert_eq!(
        pos.cache_key().as_deref(),
        Some(r"jl:loc:c:\apps\foo, bar\app.dll#3")
    );
    assert_eq!(
        neg.cache_key().as_deref(),
        Some(r"jl:loc:c:\apps\foo, bar\app.dll#-101")
    );

    let target_only = JumpListIconSource {
        target_path: r"C:\Docs\Notes.docx".to_owned(),
        ..Default::default()
    };
    assert_eq!(
        target_only.cache_key().as_deref(),
        Some(r"jl:tgt:c:\docs\notes.docx")
    );

    let aumid_only = JumpListIconSource {
        app_user_model_id: "OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0!App".to_owned(),
        ..Default::default()
    };
    assert_eq!(
        aumid_only.cache_key().as_deref(),
        Some("jl:aumid:openai.chatgpt-desktop_2p2nqsd0c76g0!app")
    );

    // Parent app fallback is only active for Tasks, never for document items.
    let doc_fallback = JumpListIconSource {
        is_task: false,
        fallback_app_id: "OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0!App".to_owned(),
        ..Default::default()
    };
    assert_eq!(doc_fallback.cache_key(), None);

    let task_fallback = JumpListIconSource {
        is_task: true,
        fallback_app_id: "OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0!App".to_owned(),
        ..Default::default()
    };
    assert_eq!(
        task_fallback.cache_key().as_deref(),
        Some("jl:app:openai.chatgpt-desktop_2p2nqsd0c76g0!app")
    );
}

#[test]
fn env_expansion_and_icon_path_normalization_handle_quotes_and_system_root() {
    assert_eq!(expand_env_vars("plain/path.ico"), "plain/path.ico");
    let expanded = expand_env_vars(r"%SystemRoot%\System32\imageres.dll");
    assert!(!expanded.contains('%'));
    assert!(
        expanded
            .to_ascii_lowercase()
            .ends_with(r"\system32\imageres.dll")
    );

    let quoted = normalize_icon_path(r#" "%SystemRoot%\System32\shell32.dll" "#, "", "");
    assert!(!quoted.starts_with('"'));
    assert!(!quoted.ends_with('"'));
    assert!(
        quoted
            .to_ascii_lowercase()
            .ends_with(r"\system32\shell32.dll")
    );
}

#[test]
fn jumplist_icon_px_for_dpi_buckets_sharply_across_scales() {
    use crate::icon_cache::jumplist_icon_px_for_dpi;
    assert_eq!(jumplist_icon_px_for_dpi(1.0), 32);
    assert_eq!(jumplist_icon_px_for_dpi(1.25), 32);
    assert_eq!(jumplist_icon_px_for_dpi(1.5), 32);
    assert_eq!(jumplist_icon_px_for_dpi(2.0), 32);
    assert_eq!(jumplist_icon_px_for_dpi(2.5), 48);
    assert_eq!(jumplist_icon_px_for_dpi(3.0), 48);
    assert_eq!(jumplist_icon_px_for_dpi(4.0), 64);
    assert_eq!(jumplist_icon_px_for_dpi(0.0), 32);
    assert_eq!(jumplist_icon_px_for_dpi(f32::NAN), 32);
}

#[test]
fn resolve_icon_supports_positive_index_negative_resource_id_shell_and_file_fallbacks() {
    // Positive 0-based index in system DLL.
    let positive = JumpListIconSource {
        icon_path: expand_env_vars(r"%SystemRoot%\System32\imageres.dll"),
        icon_index: 2,
        ..Default::default()
    };
    let pos_icon = positive
        .resolve_icon(32)
        .expect("positive icon index in imageres.dll must resolve");
    assert_eq!((pos_icon.width, pos_icon.height), (32, 32));
    assert_eq!(pos_icon.pixels.len(), 32 * 32 * 4);
    assert!(positive.lookup_cached_icon(32).is_some());

    // Negative Win32 resource ID in system DLL (folder icon -3).
    let negative = JumpListIconSource {
        icon_path: expand_env_vars(r"%SystemRoot%\System32\imageres.dll"),
        icon_index: -3,
        ..Default::default()
    };
    let neg_icon = negative
        .resolve_icon(32)
        .expect("negative resource ID in imageres.dll must resolve");
    assert_eq!((neg_icon.width, neg_icon.height), (32, 32));
    assert_ne!(pos_icon.pixels, neg_icon.pixels);

    // Executable target with no explicit GetIconLocation.
    let exe_target = JumpListIconSource {
        target_path: expand_env_vars(r"%SystemRoot%\explorer.exe"),
        ..Default::default()
    };
    let exe_icon = exe_target
        .resolve_icon(32)
        .expect("explorer.exe target fallback must resolve");
    assert_eq!((exe_icon.width, exe_icon.height), (32, 32));

    // Offline/non-existent document falls back to Windows default extension icon.
    let offline_doc = JumpListIconSource {
        target_path: r"C:\OpenTaskbarNonExistent\report.txt".to_owned(),
        ..Default::default()
    };
    let doc_icon = offline_doc
        .resolve_icon(32)
        .expect("offline .txt document must resolve Windows default file icon");
    assert_eq!((doc_icon.width, doc_icon.height), (32, 32));

    // Virtual shell parsing name (This PC).
    let shell_item = JumpListIconSource {
        target_path: "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".to_owned(),
        ..Default::default()
    };
    let shell_icon = shell_item
        .resolve_icon(32)
        .expect("virtual shell parsing name must resolve via IShellItemImageFactory");
    assert_eq!((shell_icon.width, shell_icon.height), (32, 32));

    // Empty source must never fabricate a hardcoded icon.
    assert!(JumpListIconSource::default().resolve_icon(32).is_none());
}

#[test]
fn packaged_uri_cache_keys_are_scoped_by_owning_package() {
    let app_a = JumpListIconSource {
        icon_path: "ms-appx:///ProfileIcons/pwsh.png".to_owned(),
        fallback_app_id: "PackageA_123!App".to_owned(),
        ..Default::default()
    };
    let app_b = JumpListIconSource {
        icon_path: "ms-appx:///ProfileIcons/pwsh.png".to_owned(),
        fallback_app_id: "PackageB_456!App".to_owned(),
        ..Default::default()
    };
    assert_ne!(app_a.cache_key(), app_b.cache_key());
    assert_eq!(
        app_a.cache_key().as_deref(),
        Some("jl:pkg:packagea_123!app|ms-appx:///profileicons/pwsh.png")
    );
}

#[test]
fn explorer_quick_access_splits_pinned_and_capped_frequent_folders() {
    let folder = |title: &str, pinned: bool| QuickAccessFolder {
        title: title.to_owned(),
        target: format!("C:/{title}"),
        pinned,
    };
    let mut folders = vec![folder("Desktop", true), folder("Downloads", true)];
    folders.extend((0..12).map(|index| folder(&format!("Project{index}"), false)));
    let mut commands = HashMap::new();
    let mut next_command = 1;

    let groups = quick_access_groups(folders, EXPLORER_APP_ID, &mut commands, &mut next_command);

    let kinds: Vec<_> = groups.iter().map(|group| group.kind).collect();
    assert_eq!(
        kinds,
        [JumpListGroupKind::Pinned, JumpListGroupKind::Frequent]
    );
    assert_eq!(groups[0].entries.len(), 2);
    assert_eq!(groups[1].entries.len(), MAX_FREQUENT_FOLDERS);
    assert_eq!(commands.len(), 2 + MAX_FREQUENT_FOLDERS);
    let first = &groups[0].entries[0];
    assert_eq!(first.title, "Desktop");
    assert_eq!(commands[&first.command_id].target, "C:/Desktop");
    let source = first
        .icon_source
        .as_ref()
        .expect("Quick Access icon source");
    assert_eq!(source.target_path, "C:/Desktop");
    assert!(source.cache_key().is_some());
    assert!(source.lookup_cached_icon(32).is_none());
}

#[test]
fn explorer_quick_access_without_folders_has_no_groups() {
    let mut commands = HashMap::new();
    let mut next_command = 1;
    let groups = quick_access_groups(
        Vec::new(),
        EXPLORER_APP_ID,
        &mut commands,
        &mut next_command,
    );
    assert_eq!(groups, Vec::new());
    assert_eq!(commands.len(), 0);
}

#[test]
fn explorer_quick_access_groups_pinned_first_even_when_enumerated_mixed() {
    let folder = |title: &str, pinned: bool| QuickAccessFolder {
        title: title.to_owned(),
        target: format!("C:/{title}"),
        pinned,
    };
    let folders = vec![
        folder("RecentA", false),
        folder("PinnedB", true),
        folder("RecentC", false),
        folder("PinnedD", true),
    ];
    let mut commands = HashMap::new();
    let mut next_command = 1;

    let groups = quick_access_groups(folders, EXPLORER_APP_ID, &mut commands, &mut next_command);

    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].kind, JumpListGroupKind::Pinned);
    assert_eq!(
        groups[0]
            .entries
            .iter()
            .map(|entry| entry.title.as_str())
            .collect::<Vec<_>>(),
        ["PinnedB", "PinnedD"]
    );
    assert_eq!(groups[1].kind, JumpListGroupKind::Frequent);
    assert_eq!(
        groups[1]
            .entries
            .iter()
            .map(|entry| entry.title.as_str())
            .collect::<Vec<_>>(),
        ["RecentA", "RecentC"]
    );
    for entry in groups.iter().flat_map(|group| &group.entries) {
        assert_eq!(
            commands[&entry.command_id].target,
            format!("C:/{}", entry.title)
        );
        assert!(entry.icon_source.is_some());
    }
}

#[test]
fn invoke_command_dispatch_clones_descriptor_and_handles_missing_or_failed_dispatch() {
    let session_id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let mut commands = HashMap::new();
    commands.insert(
        7,
        Launch {
            target: "wt.exe".to_owned(),
            args: "-p PowerShell".to_owned(),
            working_dir: r"C:\Windows".to_owned(),
        },
    );
    commands.insert(
        8,
        Launch {
            target: "   ".to_owned(),
            args: String::new(),
            working_dir: String::new(),
        },
    );
    assert!(register_session(
        session_id,
        Session {
            commands,
            activation_hwnd: 123,
            retained: false,
        },
    ));

    // Missing session, missing command, and blank target never reach the dispatcher.
    let mut called = false;
    assert!(!invoke_command_with(i64::MAX, 7, 999, |_, _| {
        called = true;
        Ok(())
    }));
    assert!(!invoke_command_with(session_id, 99, 999, |_, _| {
        called = true;
        Ok(())
    }));
    assert!(!invoke_command_with(session_id, 8, 999, |_, _| {
        called = true;
        Ok(())
    }));
    assert!(!called);

    // Worker spawn failure returns false cleanly.
    assert!(!invoke_command_with(session_id, 7, 999, |_, _| {
        Err(std::io::Error::other("spawn failed"))
    }));

    // Owned launch descriptor and activation_hwnd survive immediate session release.
    let mut captured = None;
    assert!(invoke_command_with(session_id, 7, 999, |launch, hwnd| {
        release_session(session_id);
        captured = Some((launch, hwnd));
        Ok(())
    }));
    let (launch, hwnd) = captured.expect("dispatcher received cloned launch");
    assert_eq!(launch.target, "wt.exe");
    assert_eq!(launch.args, "-p PowerShell");
    assert_eq!(launch.working_dir, r"C:\Windows");
    assert_eq!(hwnd, 123);

    // When activation_hwnd is 0, owner_hwnd is passed through as fallback.
    let fallback_session_id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let mut fallback_commands = HashMap::new();
    fallback_commands.insert(
        1,
        Launch {
            target: "explorer.exe".to_owned(),
            args: String::new(),
            working_dir: String::new(),
        },
    );
    assert!(register_session(
        fallback_session_id,
        Session {
            commands: fallback_commands,
            activation_hwnd: 0,
            retained: false,
        },
    ));
    let mut fallback_hwnd = None;
    assert!(invoke_command_with(
        fallback_session_id,
        1,
        456,
        |_, hwnd| {
            fallback_hwnd = Some(hwnd);
            Ok(())
        },
    ));
    release_session(fallback_session_id);
    assert_eq!(fallback_hwnd, Some(456));
}
