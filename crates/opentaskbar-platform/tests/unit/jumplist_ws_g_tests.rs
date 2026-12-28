use super::*;

#[test]
fn build_launch_info_shell_execute_and_working_dir() {
    let mut info = BuildLaunchInfo::new(r"C:\Program Files\App\app.exe");
    info.arguments = "--flag \"two words\"".into();
    info.working_directory = r"C:\Program Files\App".into();
    assert!(info.needs_shell());
    info.use_shell_execute = false;
    assert!(!info.needs_shell());
    assert_eq!(
        resolve_working_directory(r"C:\Tools\x.exe", ""),
        r"C:\Tools"
    );
    assert_eq!(resolve_working_directory("x.exe", r"D:\work"), r"D:\work");
}

#[test]
fn argument_splitting_and_quoting() {
    assert_eq!(
        split_arguments(r#"--path "C:\Program Files\x" --n 2"#),
        vec!["--path", r"C:\Program Files\x", "--n", "2"]
    );
    assert_eq!(split_arguments(r#"a\"b c"#), vec![r#"a"b"#, "c"]);
    assert_eq!(quote_argument("plain"), "plain");
    assert_eq!(
        quote_argument(r#"a "quoted" path"#),
        r#""a \"quoted\" path""#
    );
}

#[test]
fn explorer_select_uses_shell_execute() {
    let info = explorer_select(r"C:\Users\me\file.txt");
    assert!(info.needs_shell());
    assert!(info.arguments.starts_with("/select,"));
    assert_eq!(info.display_name, "file.txt");
}

#[test]
fn resolve_packaged_target_preserves_document_and_maps_task_or_empty() {
    let aumid = "Vendor.App_1234567890abc!App";
    assert_eq!(
        resolve_packaged_target(r"C:\Docs\notes.txt".to_owned(), aumid, false),
        r"C:\Docs\notes.txt"
    );
    assert_eq!(
        resolve_packaged_target(r"C:\Apps\app.exe".to_owned(), aumid, true),
        format!(r"shell:AppsFolder\{aumid}")
    );
    assert_eq!(
        resolve_packaged_target(String::new(), aumid, false),
        format!(r"shell:AppsFolder\{aumid}")
    );
    assert_eq!(
        resolve_packaged_target(r"C:\Docs\notes.txt".to_owned(), "PlainAppId", true),
        r"C:\Docs\notes.txt"
    );
}
