use super::*;
use std::time::Instant;

fn entry(
    display_name: &str,
    parsing_name: &str,
    link_target: Option<&str>,
    resolved_target: Option<&str>,
) -> AppsFolderEntry {
    AppsFolderEntry {
        display_name: display_name.to_owned(),
        parsing_name: parsing_name.to_owned(),
        aumid_property: None,
        link_target: link_target.map(str::to_owned),
        resolved_target: resolved_target.map(str::to_owned),
    }
}

fn app(name: &str, launch_spec: &str, aumid: Option<&str>, exe_path: Option<&str>) -> InstalledApp {
    InstalledApp {
        name: name.to_owned(),
        launch_spec: launch_spec.to_owned(),
        icon_source: launch_spec.to_owned(),
        identity: AppIdentityKeys {
            aumid: aumid.map(str::to_lowercase),
            exe_path: exe_path.map(str::to_lowercase),
            shortcut_path: None,
            apps_folder_parsing_name: None,
        },
    }
}

#[test]
fn classify_parsing_name_covers_every_apps_folder_shape() {
    // Packaged / explicit AUMIDs.
    assert_eq!(
        classify_parsing_name("Example.ExampleSuite_3g4h5j6k7l8m9!App"),
        Some(ParsingNameKind::Aumid(
            "Example.ExampleSuite_3g4h5j6k7l8m9!App"
        ))
    );
    assert_eq!(
        classify_parsing_name("ExampleViewer"),
        Some(ParsingNameKind::Aumid("ExampleViewer"))
    );
    assert_eq!(
        classify_parsing_name("ExampleAutoGen.{1A2B3C4D-5E6F-4A5B-8C9D-0E1F2A3B4C5D}"),
        Some(ParsingNameKind::Aumid(
            "ExampleAutoGen.{1A2B3C4D-5E6F-4A5B-8C9D-0E1F2A3B4C5D}"
        ))
    );
    // Known-folder relative items.
    assert_eq!(
        classify_parsing_name("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\cmd.exe"),
        Some(ParsingNameKind::KnownFolderRelative {
            guid: "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}",
            relative: "cmd.exe"
        })
    );
    assert_eq!(
        classify_parsing_name("{6D809377-6AF0-444B-8957-A3773F02200E}\\Suite\\tool.exe"),
        Some(ParsingNameKind::KnownFolderRelative {
            guid: "{6D809377-6AF0-444B-8957-A3773F02200E}",
            relative: "Suite\\tool.exe"
        })
    );
    // Filesystem paths.
    assert_eq!(
        classify_parsing_name(r"C:\Tools\Example\example.exe"),
        Some(ParsingNameKind::AbsolutePath(
            r"C:\Tools\Example\example.exe"
        ))
    );
    // URL protocol links are not apps.
    assert_eq!(
        classify_parsing_name("https://example.org/faq"),
        Some(ParsingNameKind::Url)
    );
    assert_eq!(
        classify_parsing_name("ms-settings:privacy"),
        Some(ParsingNameKind::Url)
    );
    assert_eq!(
        classify_parsing_name("http://example.org/"),
        Some(ParsingNameKind::Url)
    );
    // Shell namespace items.
    assert_eq!(
        classify_parsing_name("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"),
        Some(ParsingNameKind::ShellNamespace)
    );
    // Unusable: blank, guid-shaped but malformed, or path-shaped junk.
    assert_eq!(classify_parsing_name("   "), None);
    assert_eq!(classify_parsing_name("{not-a-guid}\\app.exe"), None);
    assert_eq!(classify_parsing_name("{1AC14E77}\\app.exe"), None);
    assert_eq!(classify_parsing_name("relative\\no-prefix.exe"), None);
}

#[test]
fn parse_shell_guid_accepts_only_canonical_hex_guids() {
    assert!(parse_shell_guid("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}").is_some());
    assert!(parse_shell_guid("{00000000-0000-0000-0000-000000000000}").is_some());
    // Lowercase hex is still canonical.
    assert!(parse_shell_guid("{6d809377-6af0-444b-8957-a3773f02200e}").is_some());
    // Missing braces, wrong group sizes, non-hex digits.
    assert_eq!(
        parse_shell_guid("1AC14E77-02E7-4E5D-B744-2EB1AE5198B7"),
        None
    );
    assert_eq!(
        parse_shell_guid("{1AC14E77-2E7-4E5D-B744-2EB1AE5198B7}"),
        None
    );
    assert_eq!(
        parse_shell_guid("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B}"),
        None
    );
    assert_eq!(
        parse_shell_guid("{1AC14E7X-02E7-4E5D-B744-2EB1AE5198B7}"),
        None
    );
    assert_eq!(parse_shell_guid("{}"), None);
    assert_eq!(parse_shell_guid(""), None);
}

#[test]
fn excluded_item_paths_are_documents_and_uninstallers_only() {
    // Documents from the spec's exclusion list.
    for path in [
        r"C:\Apps\Readme.txt",
        r"C:\Apps\Manual.pdf",
        r"C:\Apps\Help.chm",
        r"C:\Apps\Page.html",
        r"C:\Apps\Page.htm",
        r"C:\Apps\Link.url",
        r"C:\Apps\Notes.rtf",
        r"C:\Apps\Notes.md",
        "{6D809377-6AF0-444B-8957-A3773F02200E}\\Docs\\help.chm",
    ] {
        assert!(is_excluded_item_path(path), "expected exclusion: {path}");
    }
    // Uninstaller executables, case-insensitive stems.
    assert!(is_excluded_item_path(r"C:\Apps\unins000.exe"));
    assert!(is_excluded_item_path(r"C:\Apps\Uninstall Example.exe"));
    assert!(is_excluded_item_path(r"C:\Apps\UNINS000.EXE"));
    assert!(is_excluded_item_path(
        "{6D809377-6AF0-444B-8957-A3773F02200E}\\unins000.exe"
    ));
    // Apps and tools stay. Uninstaller prefixes only apply to executables.
    for path in [
        r"C:\Apps\Example.exe",
        r"C:\Apps\Uninstallable.cfg",
        r"C:\Apps\reuninstaller.exe",
        r"C:\Apps\Console.msc",
        r"C:\Apps\Setup.dll",
        r"C:\Apps\unins.dat",
    ] {
        assert!(!is_excluded_item_path(path), "unexpected exclusion: {path}");
    }
}

#[test]
fn aumid_items_map_to_apps_folder_specs_with_target_identity() {
    let parsed = installed_app_from_apps_folder_entry(&entry(
        "Example Viewer",
        "ExampleViewer",
        Some(r"C:\Apps\Example\viewer.exe"),
        None,
    ))
    .expect("aumid item maps");
    assert_eq!(parsed.name, "Example Viewer");
    assert_eq!(parsed.launch_spec, "shell:AppsFolder\\ExampleViewer");
    assert_eq!(parsed.icon_source, parsed.launch_spec);
    assert_eq!(parsed.identity.aumid.as_deref(), Some("exampleviewer"));
    assert_eq!(
        parsed.identity.exe_path.as_deref(),
        Some(r"c:\apps\example\viewer.exe")
    );
    assert_eq!(
        parsed.identity.apps_folder_parsing_name.as_deref(),
        Some("exampleviewer")
    );
    assert_eq!(parsed.identity.shortcut_path, None);

    // A packaged AUMID with no link target keeps the AUMID identity only.
    let packaged = installed_app_from_apps_folder_entry(&entry(
        "Example Suite",
        "Example.ExampleSuite_3g4h5j6k7l8m9!App",
        None,
        None,
    ))
    .expect("packaged item maps");
    assert_eq!(
        packaged.launch_spec,
        "shell:AppsFolder\\Example.ExampleSuite_3g4h5j6k7l8m9!App"
    );
    assert_eq!(packaged.identity.exe_path, None);

    // A property AUMID is preferred when it is a real AUMID.
    let mut with_property = entry("Example Viewer", "ExampleViewer", None, None);
    with_property.aumid_property = Some("Example.Viewer.Example".to_owned());
    let parsed = installed_app_from_apps_folder_entry(&with_property).expect("maps");
    assert_eq!(
        parsed.identity.aumid.as_deref(),
        Some("example.viewer.example")
    );
}

#[test]
fn known_folder_items_map_to_existing_exe_paths() {
    const SYSTEM_LIKE: &str = "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}";
    let parsed = installed_app_from_apps_folder_entry(&entry(
        "Example Tool",
        &format!("{SYSTEM_LIKE}\\example.exe"),
        None,
        Some(r"C:\System Dir\example.exe"),
    ))
    .expect("existing exe maps");
    assert_eq!(parsed.launch_spec, r"C:\System Dir\example.exe");
    assert_eq!(parsed.icon_source, r"C:\System Dir\example.exe");
    assert_eq!(
        parsed.identity.exe_path.as_deref(),
        Some(r"c:\system dir\example.exe")
    );
    assert_eq!(
        parsed.identity.apps_folder_parsing_name,
        Some(format!("{SYSTEM_LIKE}\\example.exe").to_lowercase())
    );

    // Missing executable falls back to the AppsFolder parsing-name spec.
    let parsed = installed_app_from_apps_folder_entry(&entry(
        "Missing Tool",
        &format!("{SYSTEM_LIKE}\\missing.exe"),
        Some(r"C:\System Dir\missing.exe"),
        None,
    ))
    .expect("missing exe still maps");
    assert_eq!(
        parsed.launch_spec,
        format!("shell:AppsFolder\\{SYSTEM_LIKE}\\missing.exe")
    );
    assert_eq!(
        parsed.identity.exe_path.as_deref(),
        Some(r"c:\system dir\missing.exe")
    );

    // Non-executable tools keep the AppsFolder spec.
    let parsed = installed_app_from_apps_folder_entry(&entry(
        "Console Tool",
        &format!("{SYSTEM_LIKE}\\console.msc"),
        None,
        Some(r"C:\System Dir\console.msc"),
    ))
    .expect("msc maps");
    assert_eq!(
        parsed.launch_spec,
        format!("shell:AppsFolder\\{SYSTEM_LIKE}\\console.msc")
    );
    assert_eq!(parsed.identity.exe_path, None);

    // Shortcut-shaped targets keep the AppsFolder spec but record the shortcut.
    let parsed = installed_app_from_apps_folder_entry(&entry(
        "Shortcut Tool",
        &format!("{SYSTEM_LIKE}\\Apps\\tool.lnk"),
        Some(r"C:\System Dir\Apps\tool.exe"),
        Some(r"C:\System Dir\Apps\tool.lnk"),
    ))
    .expect("lnk maps");
    assert_eq!(
        parsed.launch_spec,
        format!("shell:AppsFolder\\{SYSTEM_LIKE}\\Apps\\tool.lnk")
    );
    assert_eq!(
        parsed.identity.shortcut_path.as_deref(),
        Some(r"c:\system dir\apps\tool.lnk")
    );
}

#[test]
fn excluded_apps_folder_items_map_to_none() {
    // URL links, documents, uninstallers, and nameless items are skipped.
    let cases = [
        entry("Faq", "https://example.org/faq", None, None),
        entry("Settings Page", "ms-settings:privacy", None, None),
        entry(
            "Help",
            "{6D809377-6AF0-444B-8957-A3773F02200E}\\Help\\help.chm",
            None,
            Some(r"C:\Apps\Help\help.chm"),
        ),
        entry(
            "Uninstall Example",
            "{6D809377-6AF0-444B-8957-A3773F02200E}\\unins000.exe",
            None,
            Some(r"C:\Apps\unins000.exe"),
        ),
        entry(
            "Help Shortcut",
            "ExampleAutoGen.{1A2B3C4D-5E6F-4A5B-8C9D-0E1F2A3B4C5D}",
            Some(r"C:\Apps\Help\help.chm"),
            None,
        ),
        entry("", "ExampleViewer", None, None),
    ];
    for case in &cases {
        assert!(
            installed_app_from_apps_folder_entry(case).is_none(),
            "expected exclusion for {}",
            case.parsing_name
        );
    }
}

#[test]
fn identity_keys_match_stored_specs_without_touching_the_system() {
    let keys = AppIdentityKeys {
        aumid: Some("example.exampleviewer".to_owned()),
        exe_path: Some(r"c:\apps\example\viewer.exe".to_owned()),
        shortcut_path: Some(r"c:\menu\example viewer.lnk".to_owned()),
        apps_folder_parsing_name: Some("example.exampleviewer".to_owned()),
    };
    // Exact keys, case-insensitive.
    assert!(keys.matches_spec("Example.ExampleViewer"));
    assert!(keys.matches_spec(r"C:\Apps\Example\Viewer.exe"));
    assert!(keys.matches_spec(r"C:\Menu\Example Viewer.lnk"));
    // AppsFolder specs by AUMID and by parsing name, both prefix forms.
    assert!(keys.matches_spec("shell:AppsFolder\\Example.ExampleViewer"));
    assert!(keys.matches_spec("shell:AppsFolder\\example.exampleviewer"));
    assert!(keys.matches_spec("::{4234d49b-0245-4df3-b780-3893943456e1}\\Example.ExampleViewer"));
    // Whitespace is trimmed; empty specs never match.
    assert!(keys.matches_spec("  shell:AppsFolder\\Example.ExampleViewer  "));
    assert!(!keys.matches_spec(""));
    assert!(!keys.matches_spec("   "));
    // A different app never matches, even when resolved through the importer.
    assert!(!keys.matches_spec("shell:AppsFolder\\Other.OtherApp"));
    assert!(!keys.matches_spec(r"C:\Apps\Other\other.exe"));
    assert!(!keys.matches_spec(r"C:\Menu\Other.lnk"));

    // Path-shaped parsing names only match their own AppsFolder spec.
    let path_keys = AppIdentityKeys {
        aumid: None,
        exe_path: Some(r"c:\system dir\tool.exe".to_owned()),
        shortcut_path: None,
        apps_folder_parsing_name: Some(
            r"{1ac14e77-02e7-4e5d-b744-2eb1ae5198b7}\tool.exe".to_owned(),
        ),
    };
    assert!(
        path_keys
            .matches_spec("shell:AppsFolder\\{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\TOOL.EXE")
    );
    assert!(!path_keys.matches_spec("shell:AppsFolder\\SomethingElse"));
}

#[test]
fn apps_folder_tail_extracts_prefix_case_insensitively() {
    assert_eq!(
        apps_folder_tail("shell:AppsFolder\\Example.App"),
        Some("Example.App")
    );
    assert_eq!(
        apps_folder_tail("SHELL:APPSFOLDER\\Example.App"),
        Some("Example.App")
    );
    assert_eq!(
        apps_folder_tail("::{4234d49b-0245-4df3-b780-3893943456e1}\\Example.App"),
        Some("Example.App")
    );
    assert_eq!(apps_folder_tail("shell:ControlFolder\\Example.App"), None);
    assert_eq!(apps_folder_tail(""), None);
    assert_eq!(apps_folder_tail("shell:AppsFolder"), None);
}

#[test]
fn finalize_dedupes_by_identity_and_sorts_by_folded_name() {
    // Two entries for one app: the better display name wins. The first entry's
    // name just echoes its raw parsing name, so it ranks lower.
    let mut apps = vec![
        app(
            "example.exampleviewer",
            "shell:AppsFolder\\Example.ExampleViewer",
            Some("Example.ExampleViewer"),
            None,
        ),
        app(
            "Example Viewer",
            r"C:\Apps\Example\viewer.exe",
            Some("Example.ExampleViewer"),
            Some(r"C:\Apps\Example\viewer.exe"),
        ),
        app(
            "Zebra App",
            "shell:AppsFolder\\Zebra.App",
            Some("Zebra.App"),
            None,
        ),
        app(
            "Görev Izleyici",
            "shell:AppsFolder\\Gorev.App",
            Some("Gorev.App"),
            None,
        ),
    ];
    apps[0].identity.apps_folder_parsing_name = Some("example.exampleviewer".to_owned());
    // The duplicate carries the same exe target, so it collapses to one entry.
    apps[0].identity.exe_path = Some(r"c:\apps\example\viewer.exe".to_owned());
    let finalized = finalize_installed_apps(apps);
    assert_eq!(finalized.len(), 3);
    assert_eq!(finalized[0].name, "Example Viewer");
    // Folded sort: diacritics and case collapse before the plain comparison.
    assert_eq!(finalized[1].name, "Görev Izleyici");
    assert_eq!(finalized[2].name, "Zebra App");

    // Distinct apps sharing nothing stay; equal folded names tie-break by spec.
    let finalized = finalize_installed_apps(vec![
        app("Same Name", "shell:AppsFolder\\B.App", Some("B.App"), None),
        app("same name", "shell:AppsFolder\\A.App", Some("A.App"), None),
        app("Other", "shell:AppsFolder\\C.App", Some("C.App"), None),
    ]);
    assert_eq!(finalized.len(), 3);
    // Folded "other" sorts before folded "same name"; the two equal folded
    // names tie-break by launch spec.
    assert_eq!(finalized[0].name, "Other");
    assert_eq!(finalized[0].launch_spec, "shell:AppsFolder\\C.App");
    assert_eq!(finalized[1].launch_spec, "shell:AppsFolder\\A.App");
    assert_eq!(finalized[2].launch_spec, "shell:AppsFolder\\B.App");
}

#[test]
fn display_name_rank_prefers_localized_names_over_raw_ids() {
    assert_eq!(display_name_rank("", None), 0);
    assert_eq!(display_name_rank("  ", Some("Id")), 0);
    assert_eq!(display_name_rank("Id", Some("id")), 1);
    assert_eq!(display_name_rank("Id", None), 2);
    assert_eq!(display_name_rank("Localized Name", Some("raw.id")), 2);
}

#[test]
fn rasterize_rejects_empty_sources_and_zero_sizes() {
    assert!(rasterize_app_icon("", 40).is_none());
    assert!(rasterize_app_icon("   ", 40).is_none());
    // An invented spec cannot resolve without the machine; zero size never can.
    assert!(rasterize_app_icon(r"C:\Apps\Example\example.exe", 0).is_none());
}

#[test]
#[ignore = "enumerates the real machine app list; run with --ignored --nocapture"]
fn smoke_enumerate_installed_apps_reports_count_and_names() {
    let started = Instant::now();
    let apps = enumerate_installed_apps();
    let elapsed = started.elapsed();
    println!("installed apps: {} in {elapsed:?}", apps.len());
    for app in apps.iter().take(8) {
        println!("  {} | {}", app.name, app.launch_spec);
    }
    assert_ne!(apps.len(), 0, "the shell app list must not be empty");
    // Folded-name sort holds on the real list.
    let sorted = apps
        .iter()
        .map(|app| fold_search_text(&app.name))
        .collect::<Vec<_>>();
    let mut sorted_copy = sorted.clone();
    sorted_copy.sort();
    assert_eq!(sorted, sorted_copy);
    // Every parsed identity key is lowercased, and specs are non-empty.
    for app in &apps {
        assert_ne!(app.launch_spec.trim(), "");
        assert_ne!(app.name.trim(), "");
        for key in [
            app.identity.aumid.as_deref(),
            app.identity.exe_path.as_deref(),
            app.identity.shortcut_path.as_deref(),
            app.identity.apps_folder_parsing_name.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            assert_eq!(key, key.to_lowercase());
        }
    }
}
