use super::*;

#[test]
fn rust_log_rotation_uses_the_shared_backup_name() {
    let log = Path::new(r"C:\Users\Test\AppData\Local\OpenTaskbar\log.txt");
    assert_eq!(
        rotated_log_path(log),
        log.with_file_name(RUST_LOG_BACKUP_FILE_NAME)
    );
    // The alias and case differences resolve to the same backup name.
    let alias = log.with_file_name(crate::paths::LEGACY_RUST_LOG_FILE_NAME);
    assert_eq!(
        rotated_log_path(&alias),
        log.with_file_name(RUST_LOG_BACKUP_FILE_NAME)
    );
    // A relocated/custom log keeps its own name plus `.old`.
    let custom = Path::new(r"C:\Custom\app.log");
    assert_eq!(
        rotated_log_path(custom),
        Path::new(r"C:\Custom\app.log.old")
    );
}

#[test]
fn former_rust_only_log_is_migrated_to_the_shared_path_once() {
    let dir = std::env::temp_dir().join(format!(
        "ot-log-migration-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let shared = dir.join(crate::paths::RUST_LOG_FILE_NAME);
    let former = dir.join(PRE_SHARED_LOG_FILE_NAME);
    fs::write(&former, b"diagnostics").unwrap();

    assert_eq!(migration_source(&shared), Some(former.clone()));
    fs::rename(migration_source(&shared).unwrap(), &shared).unwrap();
    assert!(!former.exists());
    assert_eq!(migration_source(&shared), None);

    // A custom path is never migrated.
    let custom = dir.join("custom.log");
    assert_eq!(migration_source(&custom), None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn timestamp_prefix_carries_millisecond_resolution() {
    // Same-second event bursts (clear -> remove -> register -> degrade)
    // must stay orderable, so the prefix is seconds.millis, not bare seconds.
    assert_eq!(
        format_timestamp(std::time::Duration::from_millis(1_700_000_000_123)),
        "1700000000.123"
    );
    assert_eq!(
        format_timestamp(std::time::Duration::from_millis(5)),
        "0.005"
    );
}

#[test]
fn session_args_are_bounded_and_delimiter_safe() {
    let args = vec![
        "--extract-icons".to_owned(),
        "x".repeat(100),
        "a|b".to_owned(),
    ];
    let rendered = sanitized_args(&args);
    let parts: Vec<&str> = rendered.split('|').collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0], "--extract-icons");
    assert_eq!(parts[1].chars().count(), 48);
    assert_eq!(parts[2], "a/b", "embedded delimiters must not split fields");
    // At most eight arguments are rendered, however many were passed.
    let many: Vec<String> = (0..20).map(|i| i.to_string()).collect();
    assert_eq!(sanitized_args(&many).split('|').count(), 8);
    assert_eq!(sanitized_args(&[]), "");
}

#[test]
fn structured_events_always_carry_seq_and_writing_process() {
    let bare = event_fields(&[], 41, 8048);
    assert_eq!(bare[0], ("seq".to_owned(), "41".to_owned()));
    assert_eq!(bare[1], ("proc".to_owned(), "8048".to_owned()));

    // Callers that already supply seq (AppBarMessage) keep theirs exactly
    // once; proc is still added beside it.
    let with_seq = event_fields(&[("seq", "7".to_owned())], 41, 8048);
    assert_eq!(
        with_seq
            .iter()
            .filter(|(key, _)| key == "seq")
            .map(|(_, value)| value.as_str())
            .collect::<Vec<_>>(),
        vec!["7"]
    );
    assert!(
        with_seq
            .iter()
            .any(|(key, value)| key == "proc" && value == "8048")
    );
}

#[test]
fn telemetry_sequence_never_starts_at_zero() {
    assert!(next_sequence() > 0);
    assert!(next_sequence() > 0);
}

#[test]
fn resolve_message_substitutes_indexed_arguments_and_falls_back_to_key() {
    assert_eq!(resolve_message("ErrorFile", &["C:\\x"]), "ErrorFile");
    assert_eq!(resolve_message("Error {0} {1}", &["a", "b"]), "Error a b");
    assert_eq!(resolve_message("", &[]), "");
}

#[test]
fn resolve_message_is_single_pass_like_i18n_t_fmt() {
    // Sequential `replace` calls would rewrite the `{1}` coming from argument 0.
    assert_eq!(resolve_message("{0} {1}", &["{1}", "b"]), "{1} b");
    // Multi-digit indices must not be parsed as index 1 followed by a literal '0'.
    let args: Vec<String> = (0..11).map(|i| format!("a{i}")).collect();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    assert_eq!(resolve_message("{10} / {1}", &refs), "a10 / a1");
    assert_eq!(resolve_message("{0} {1}", &["{2}", "{3}"]), "{2} {3}");
}

#[test]
fn append_handle_follows_the_path_across_rotation_and_replacement() {
    let dir = std::env::temp_dir().join(format!(
        "ot-log-append-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("log.txt");
    let backup = dir.join("log.old.txt");
    let mut handle = AppendHandle::default();
    handle.append(&path, b"one\n").unwrap();
    handle.append(&path, b"two\n").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "one\ntwo\n");

    // Another process rotates: the kept handle must reopen the new file
    // instead of appending to the renamed one.
    fs::rename(&path, &backup).unwrap();
    handle.append(&path, b"three\n").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "three\n");
    assert_eq!(fs::read_to_string(&backup).unwrap(), "one\ntwo\n");

    // Deletion is also followed (the file is recreated).
    fs::remove_file(&path).unwrap();
    handle.append(&path, b"four\n").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "four\n");
    let _ = fs::remove_dir_all(&dir);
}
