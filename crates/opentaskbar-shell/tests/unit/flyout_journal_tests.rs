use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

fn test_path(tag: &str) -> PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "ot-flyout-journal-{}-{tag}-{id}.txt",
        std::process::id()
    ))
}

#[test]
fn journal_and_tmp_paths_match_the_shared_reference_contract() {
    assert_eq!(
        journal_path(),
        opentaskbar_core::paths::journal_path("flyout-positions.txt")
    );
    assert_eq!(journal_path().file_name().unwrap(), "flyout-positions.txt");
    assert_eq!(
        journal_path().parent(),
        Some(opentaskbar_core::paths::shared_app_data_dir().as_path())
    );
    let tmp = tmp_path(&journal_path());
    let tmp_name = tmp.file_name().unwrap().to_string_lossy();
    assert!(
        tmp_name.starts_with("flyout-positions.txt.tmp-"),
        "{tmp_name}"
    );
    assert_eq!(tmp.parent(), journal_path().parent());
    // Every write gets its own temp file so racing writers cannot clobber
    // each other's in-flight journal.
    assert_ne!(tmp_path(&journal_path()), tmp_path(&journal_path()));
}

#[test]
fn round_trip_and_upsert() {
    let path = test_path("round-trip");
    clear_from(&path);
    assert_eq!(read_from(&path), [] as [FlyoutPosition; 0]);

    write_all_to(
        &path,
        &[
            FlyoutPosition {
                handle: 1234,
                pid: 56,
                left: -320,
                top: 17,
            },
            FlyoutPosition {
                handle: 9876,
                pid: 42,
                left: 0,
                top: 1080,
            },
        ],
    );
    let positions = read_from(&path);
    assert_eq!(positions.len(), 2);
    assert_eq!(
        positions[0],
        FlyoutPosition {
            handle: 1234,
            pid: 56,
            left: -320,
            top: 17
        }
    );
    assert_eq!(positions[1].top, 1080);

    // The same HWND is updated, no new entry is appended.
    write_all_to(
        &path,
        &[
            FlyoutPosition {
                handle: 1234,
                pid: 56,
                left: 10,
                top: 20,
            },
            FlyoutPosition {
                handle: 9876,
                pid: 42,
                left: 0,
                top: 1080,
            },
        ],
    );
    assert_eq!(read_from(&path)[0].left, 10);
    clear_from(&path);
    assert_eq!(read_from(&path), [] as [FlyoutPosition; 0]);
}

#[test]
fn recovery_defers_on_invalid_data_from_the_reader() {
    struct FailingReader;

    impl io::Read for FailingReader {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::InvalidData.into())
        }
    }

    // Even a complete first row cannot authorize recovery after a failed read.
    let partial = b"1234 56 -320 17\n".as_slice().chain(FailingReader);
    assert_eq!(read_positions(partial), None);
    assert_eq!(read_positions(FailingReader), None);
    assert_eq!(read_positions([0xff].as_slice()), Some(Vec::new()));
}

#[test]
fn recovery_reads_at_most_the_journal_limit() {
    let mut bytes = b"1234 56 -320 17\n".to_vec();
    bytes.resize(usize::try_from(MAX_JOURNAL_READ_BYTES).unwrap(), b' ');
    bytes.push(0xff);
    let mut reader = bytes.as_slice();
    let positions = read_positions(&mut reader).unwrap();
    assert_eq!(positions.len(), 1);
    assert_eq!(reader, &[0xff]);
}

#[test]
fn malformed_lines_are_skipped() {
    let path = test_path("malformed");
    let bad = "bogus line\n\
               0 1 2 3\n\
               12 not-a-pid 4 5\n\
               12 7 8 not-a-number\n\
               -1 7 8 9\n\
               42 7 -16 24\n";
    fs::write(&path, bad).unwrap();
    let positions = read_from(&path);
    assert_eq!(positions.len(), 1);
    assert_eq!(
        positions[0],
        FlyoutPosition {
            handle: 42,
            pid: 7,
            left: -16,
            top: 24
        }
    );
    clear_from(&path);
}

#[test]
fn write_replaces_via_temporary_file() {
    let path = test_path("atomic");
    clear_from(&path);
    write_all_to(
        &path,
        &[FlyoutPosition {
            handle: 7,
            pid: 8,
            left: 9,
            top: 10,
        }],
    );
    assert!(path.exists());
    assert!(!tmp_path(&path).exists());
    assert_eq!(fs::read_to_string(&path).unwrap(), "7 8 9 10\n");
    clear_from(&path);
}

#[test]
fn entry_count_is_capped() {
    let path = test_path("cap");
    let positions: Vec<FlyoutPosition> = (1..=20)
        .map(|i| FlyoutPosition {
            handle: i,
            pid: 1,
            left: 0,
            top: 0,
        })
        .collect();
    write_all_to(&path, &positions);
    assert_eq!(read_from(&path).len(), MAX_ENTRIES);
    clear_from(&path);
}

#[test]
fn kind_records_format_and_parse_all_three_reference_lines() {
    for (line, kind, generation, seq) in [
        ("START generation=42 seq=7", FlyoutKind::Start, 42, 7),
        ("SEARCH generation=1 seq=2", FlyoutKind::Search, 1, 2),
        (
            "CONTROL_CENTER generation=9 seq=3",
            FlyoutKind::ControlCenter,
            9,
            3,
        ),
    ] {
        let record = FlyoutKindRecord::from_line(line).expect("reference line must parse");
        assert_eq!(record.kind, kind);
        assert_eq!((record.generation, record.seq), (generation, seq));
        assert_eq!(record.to_line(), line);
    }
    for bad in [
        "",
        "UNKNOWN generation=1 seq=1",
        "START generation=x seq=1",
        "START generation=1",
        "START generation=1 seq=1 extra=a",
        "start generation=1 seq=1",
    ] {
        assert_eq!(FlyoutKindRecord::from_line(bad), None, "{bad}");
    }
}

#[test]
fn kind_journal_file_round_trips_generation_and_seq() {
    let path = test_path("kinds");
    clear_from(&path);
    let records = [
        FlyoutKindRecord {
            kind: FlyoutKind::Start,
            generation: 42,
            seq: 7,
        },
        FlyoutKindRecord {
            kind: FlyoutKind::Search,
            generation: 42,
            seq: 8,
        },
        FlyoutKindRecord {
            kind: FlyoutKind::ControlCenter,
            generation: 43,
            seq: 1,
        },
    ];
    write_kind_records_to(&path, &records);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "START generation=42 seq=7\nSEARCH generation=42 seq=8\nCONTROL_CENTER generation=43 seq=1\n"
    );
    assert_eq!(read_kind_records_from(&path), records);
    assert!(!tmp_path(&path).exists());
    clear_from(&path);
}

#[test]
fn position_journal_meta_is_backward_compatible() {
    let path = test_path("meta");
    clear_from(&path);

    // A legacy four-field line must still read, with default metadata.
    fs::write(&path, "1234 56 -320 17\n").unwrap();
    let (position, meta) = &read_from_with_meta(&path)[0];
    assert_eq!(
        *position,
        FlyoutPosition {
            handle: 1234,
            pid: 56,
            left: -320,
            top: 17
        }
    );
    assert_eq!(*meta, JournalMeta::default());
    assert_eq!(read_from(&path).len(), 1);

    // The extended line keeps the first four fields intact for the native
    // watchdog and round-trips generation/seq through the Rust reader.
    let meta = JournalMeta {
        generation: 11,
        seq: 29,
    };
    write_all_to_with_meta(&path, &[*position], meta);
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text, "1234 56 -320 17 generation=11 seq=29\n");
    assert!(text.starts_with("1234 56 -320 17 "));
    let (read_position, read_meta) = &read_from_with_meta(&path)[0];
    assert_eq!(*read_position, *position);
    assert_eq!(*read_meta, meta);
    assert_eq!(read_from(&path).len(), 1);

    // Rewriting with the legacy writer restores the shipped format exactly.
    write_all_to(&path, &[*position]);
    assert_eq!(fs::read_to_string(&path).unwrap(), "1234 56 -320 17\n");
    clear_from(&path);
}

#[test]
fn flyout_kinds_are_shell_surfaces_only() {
    // `ShellFlyoutPositionJournal` knows exactly three shell flyouts;
    // no AI/provider kind may ever enter this journal.
    for (kind, label) in [
        (FlyoutKind::Start, "START"),
        (FlyoutKind::Search, "SEARCH"),
        (FlyoutKind::ControlCenter, "CONTROL_CENTER"),
    ] {
        assert_eq!(kind.as_str(), label);
        assert!(!label.to_ascii_lowercase().contains("ai"));
    }
    assert!(FlyoutKindRecord::from_line("AI generation=1 seq=1").is_none());
}

#[test]
fn malformed_meta_tokens_are_rejected() {
    assert!(parse_position_line("1234 56 1 2 generation=1 seq=2").is_some());
    assert!(parse_position_line("0 56 1 2 generation=1 seq=2").is_none());
    assert!(parse_position_line("1234 56 1 2 generation=x seq=2").is_none());
    assert!(parse_position_line("1234 56 1 2 generation=1").is_none());
    assert!(parse_position_line("1234 56 1 2 generation=1 seq=2 other=3").is_none());
}
