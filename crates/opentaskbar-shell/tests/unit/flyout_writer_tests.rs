use super::*;

#[test]
fn generation_only_advances_on_restore() {
    set_enabled(Some(true));
    assert!(is_enabled());
    set_enabled(None);
    let before = generation();
    assert!(is_current(before));
    // Tray may be absent in CI; the generation still advances.
    restore_from_journal();
    assert_eq!(generation(), before + 1);
    assert!(!is_current(before));
}

#[test]
fn recovery_reader_accepts_extended_generation_lines() {
    let path = std::env::temp_dir().join(format!(
        "ot-flyout-writer-{}-extended.txt",
        std::process::id()
    ));
    fs::write(
        &path,
        "1234 56 -320 17\n9876 42 10 20 generation=11 seq=29\n0 1 2 3\nbroken line\n",
    )
    .expect("temp journal must be writable");
    let positions = read_from(&path);
    assert_eq!(
        positions,
        vec![
            FlyoutPosition {
                hwnd: 1234,
                pid: 56,
                left: -320,
                top: 17,
            },
            FlyoutPosition {
                hwnd: 9876,
                pid: 42,
                left: 10,
                top: 20,
            },
        ]
    );
    let _ = fs::remove_file(&path);
}

#[test]
fn journal_is_kept_for_late_or_foreign_owned_windows() {
    assert_eq!(
        classify_disposition([Some(true), Some(true)]),
        JournalDisposition::Restored
    );
    assert_eq!(
        classify_disposition([Some(true), Some(false)]),
        JournalDisposition::ForeignOwned
    );
    // A not-yet-created flyout window must win over a recycled handle.
    assert_eq!(
        classify_disposition([Some(false), None]),
        JournalDisposition::Deferred
    );
    assert_eq!(
        classify_disposition([None, Some(true)]),
        JournalDisposition::Deferred
    );
    assert_eq!(classify_disposition([]), JournalDisposition::Restored);
}

#[test]
fn journals_only_settled_rects() {
    assert!(!rect_is_journalable(99, 100));
    assert!(!rect_is_journalable(100, 99));
    assert!(rect_is_journalable(100, 100));
    assert!(rect_is_journalable(1920, 1080));
}

#[test]
fn journaled_flyout_hosts_are_shared_with_reposition_discovery() {
    assert_eq!(START_EXE, "startmenuexperiencehost.exe");
    assert_eq!(SEARCH_EXES, &["searchhost.exe", "searchapp.exe"]);
    assert_eq!(
        CONTROL_CENTER_EXES,
        &[
            "shellexperiencehost.exe",
            "shellhost.exe",
            "systemsettings.exe"
        ]
    );
    assert!(exe_name_matches(
        r"C:\Windows\System32\ShellHost.exe",
        CONTROL_CENTER_EXES
    ));
    assert!(exe_name_matches(
        r"C:\Windows\SystemApps\SearchHost.exe",
        SEARCH_EXES
    ));
    assert!(exe_name_matches(
        r"C:\Windows\SystemApps\SystemSettings.exe",
        CONTROL_CENTER_EXES
    ));
    assert!(!exe_name_matches(
        r"C:\Temp\evil-searchhost.exe",
        SEARCH_EXES
    ));
}

#[test]
fn both_flyout_writers_use_the_same_temporary_file_scheme() {
    let journal = journal_path();
    assert_eq!(
        journal,
        opentaskbar_core::paths::journal_path("flyout-positions.txt")
    );
    assert_eq!(journal.file_name().unwrap(), "flyout-positions.txt");
    // Both writers delegate to the shared unique-temp helper: same scheme,
    // and each call is unique so racing writers never share a temp file.
    let first = temp_path(&journal);
    let second = flyout_journal::tmp_path(&journal);
    assert_ne!(first, second);
    for tmp in [&first, &second] {
        assert_eq!(tmp.parent(), journal.parent());
        assert!(tmp.file_name().is_some_and(|name| {
            name.to_string_lossy()
                .starts_with("flyout-positions.txt.tmp-")
        }));
    }
    assert_eq!(
        opentaskbar_core::paths::settings_path(),
        opentaskbar_core::paths::shared_app_data_dir().join("settings.json")
    );
}

#[test]
fn executable_names_match_whole_file_name() {
    assert_eq!(
        exe_file_name(r"C:\Windows\SystemApps\StartMenuExperienceHost.exe"),
        "StartMenuExperienceHost.exe"
    );
    let names = ["startmenuexperiencehost.exe"];
    assert!(exe_name_matches(
        r"C:\Windows\SystemApps\StartMenuExperienceHost.exe",
        &names
    ));
    assert!(!exe_name_matches(
        r"C:\Temp\evil-startmenuexperiencehost.exe",
        &names
    ));
    assert!(!exe_name_matches(
        r"C:\Temp\startmenuexperiencehost.exe.bak",
        &names
    ));
}
