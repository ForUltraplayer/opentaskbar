use super::*;

#[test]
fn run_commands_parse_quoted_and_unquoted_paths() {
    assert_eq!(
        parse_run_command(r#""C:\Program Files\OpenTaskbar\OpenTaskbar.exe" --flag"#),
        (
            Some(r"C:\Program Files\OpenTaskbar\OpenTaskbar.exe".to_owned()),
            "--flag".to_owned()
        )
    );
    assert_eq!(
        parse_run_command(r"C:\Program Files\OpenTaskbar\OpenTaskbar.exe --flag"),
        (
            Some(r"C:\Program Files\OpenTaskbar\OpenTaskbar.exe".to_owned()),
            "--flag".to_owned()
        )
    );
    assert_eq!(parse_run_command(""), (None, String::new()));
}

#[test]
fn shortcut_targets_expand_environment_variables() {
    assert_eq!(
        expand_env_with(r"%LOCALAPPDATA%\OpenTaskbar\OpenTaskbar.exe", |name| {
            (name == "LOCALAPPDATA").then(|| r"C:\Users\Test\AppData\Local".to_owned())
        }),
        r"C:\Users\Test\AppData\Local\OpenTaskbar\OpenTaskbar.exe"
    );
    assert_eq!(
        expand_env_with("%MISSING%-kept", |_| None),
        "%MISSING%-kept"
    );
    assert_eq!(expand_env_with("100%%", |_| None), "100%%");
}

#[test]
fn version_tuples_compare_component_wise() {
    assert!((0, 1, 2, 0) < (0, 1, 3, 0));
    assert!((1, 0, 0, 0) > (0, 9, 9, 9));
    assert!((1, 0, 0, 0) >= (1, 0, 0, 0));
}

#[test]
fn sync_all_is_safe_to_call_repeatedly() {
    // The real registry path must be idempotent and never panic, even when
    // the current executable is the test runner (not a startup target).
    let _ = sync_all();
    let _ = sync_all();
}

#[test]
fn startup_approved_flag_uses_low_bit() {
    assert!(is_startup_approved_enabled(None));
    assert!(is_startup_approved_enabled(Some(&[2, 0, 0, 0])));
    assert!(!is_startup_approved_enabled(Some(&[3, 0, 0, 0])));
    assert!(is_explicit_startup_approved_disabled(Some(&[
        3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8
    ])));
    assert!(!is_explicit_startup_approved_disabled(Some(&[
        3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
    ])));
    assert!(!is_explicit_startup_approved_disabled(Some(&[
        2, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8
    ])));
    assert!(is_startup_path(r"C:\Apps\OpenTaskbar-1.exe"));
    assert!(!is_startup_path(r"C:\Apps\Other.exe"));
}

#[test]
fn startup_paths_with_multibyte_stems_do_not_panic() {
    // `ğ` occupies bytes 10..12, so a naive `name[..11]` slice panics here.
    assert!(!is_startup_path(r"C:\Apps\OpenTaskbağ.exe"));
    assert!(!is_startup_path(r"C:\Apps\OpenTaskbarğ.exe"));
    assert!(!is_startup_path(r"C:\Apps\OpenTaskb.exe"));
    assert!(!is_startup_path("C:\\Apps\\OpenTaskba\u{0131}.exe"));
    assert!(is_startup_path(r"C:\Apps\OPENTASKBAR.exe"));
    assert!(is_startup_path(r"C:\Apps\OpenTaskbar-2.exe"));
    assert!(!is_startup_path(r"C:\Apps\OpenTaskbarX.exe"));
}
