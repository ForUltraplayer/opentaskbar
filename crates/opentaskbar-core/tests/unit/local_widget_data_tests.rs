use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn temp_file(name: &str) -> std::path::PathBuf {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir()
        .join(format!(
            "opentaskbar-local-data-{}-{sequence}",
            std::process::id()
        ))
        .join(name)
}

#[test]
fn missing_file_starts_with_real_empty_state() {
    let path = temp_file("widget-data.json");
    let data = load_from(&path).expect("missing data file should produce an empty store");

    assert_eq!(data.notes(), []);
    assert_eq!(data.tasks(), []);
    assert_eq!(data.file_drop_entries(), []);
}

#[test]
fn existing_widget_data_without_file_drop_loads_with_an_empty_shelf() {
    let path = temp_file("widget-data.json");
    fs::create_dir_all(path.parent().expect("temp file parent")).expect("temp directory");
    fs::write(
        &path,
        br#"{"schema_version":1,"next_id":1,"notes":[],"tasks":[],"quick_note_draft":null}"#,
    )
    .expect("legacy widget data fixture");

    let data = load_from(&path).expect("existing widget data should remain readable");
    assert_eq!(data.file_drop_entries(), []);
    assert_eq!(data.clipboard_history_entries(), []);

    let _ = fs::remove_dir_all(path.parent().expect("temp file parent"));
}

#[test]
fn clipboard_history_deduplicates_pins_and_prunes_by_retention() {
    let mut data = LocalWidgetData::default();
    let first = data
        .add_clipboard_entry(
            ClipboardEntryContent::Text("https://example.test".to_owned()),
            Some("browser.exe".to_owned()),
            1_000,
            2,
        )
        .expect("supported text should be captured");
    let same = data
        .add_clipboard_entry(
            ClipboardEntryContent::Text("https://example.test".to_owned()),
            Some("browser.exe".to_owned()),
            2_000,
            2,
        )
        .expect("duplicate content should update the existing row");
    assert_eq!(first, same);
    data.set_clipboard_entry_pinned(first, true)
        .expect("entry should be pinnable");
    data.add_clipboard_entry(
        ClipboardEntryContent::Text("second".to_owned()),
        None,
        3_000,
        2,
    )
    .expect("second entry should be captured");
    data.add_clipboard_entry(
        ClipboardEntryContent::Text("third".to_owned()),
        None,
        4_000,
        2,
    )
    .expect("oldest unpinned entry should be evicted at the limit");

    data.prune_clipboard_history(40 * 24 * 60 * 60 * 1_000, 7);
    assert_eq!(data.clipboard_history_entries().len(), 1);
    assert_eq!(data.clipboard_history_entries()[0].id, first);
    assert!(data.clipboard_history_entries()[0].pinned);
}

#[test]
fn clipboard_history_rejects_unbounded_content_and_clear_removes_pins_too() {
    let mut data = LocalWidgetData::default();
    let oversized = "x".repeat(MAX_CLIPBOARD_TEXT_CHARS + 1);
    assert_eq!(
        data.add_clipboard_entry(
            ClipboardEntryContent::Text(oversized),
            None,
            1,
            MAX_CLIPBOARD_HISTORY_ITEMS,
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::InvalidInput
    );
    let id = data
        .add_clipboard_entry(
            ClipboardEntryContent::Text("kept only until clear".to_owned()),
            None,
            1,
            MAX_CLIPBOARD_HISTORY_ITEMS,
        )
        .expect("valid text should be captured");
    data.set_clipboard_entry_pinned(id, true)
        .expect("entry should be pinnable");
    data.clear_clipboard_history();
    assert_eq!(data.clipboard_history_entries(), []);
}

#[test]
fn clipboard_entry_delete_removes_single_item_and_persists() {
    let path = temp_file("widget-data.json");
    let mut data = LocalWidgetData::default();
    let mut ids = [0u64; 3];
    for (index, text) in ["one", "two", "three"].into_iter().enumerate() {
        if let Ok(id) = data.add_clipboard_entry(
            ClipboardEntryContent::Text(text.to_owned()),
            None,
            index as u64 + 1,
            MAX_CLIPBOARD_HISTORY_ITEMS,
        ) {
            ids[index] = id;
        }
    }
    assert!(
        ids.iter().all(|id| *id != 0),
        "all three clipboard entries should be captured"
    );

    assert!(data.delete_clipboard_entry(ids[1]).is_ok());
    let remaining: Vec<u64> = data
        .clipboard_history_entries()
        .iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(remaining.len(), 2);
    assert!(remaining.contains(&ids[0]));
    assert!(remaining.contains(&ids[2]));
    assert!(!remaining.contains(&ids[1]));

    assert_eq!(
        data.delete_clipboard_entry(u64::MAX)
            .map_err(|error| error.kind()),
        Err(io::ErrorKind::NotFound)
    );

    assert!(save_to(&path, &data).is_ok());
    let reloaded_ids: Vec<u64> = load_from(&path)
        .map(|loaded| {
            loaded
                .clipboard_history_entries()
                .iter()
                .map(|entry| entry.id)
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        reloaded_ids.len(),
        2,
        "saved store should keep the two remaining entries"
    );
    assert!(reloaded_ids.contains(&ids[0]));
    assert!(reloaded_ids.contains(&ids[2]));

    if let Some(parent) = path.parent() {
        let _ = fs::remove_dir_all(parent);
    }
}

#[test]
fn clipboard_history_shrinks_to_a_lowered_limit_without_evicting_pins() {
    let mut data = LocalWidgetData::default();
    data.add_clipboard_entry(
        ClipboardEntryContent::Text("oldest".to_owned()),
        None,
        1,
        50,
    )
    .expect("first item should be captured");
    let pinned = data
        .add_clipboard_entry(
            ClipboardEntryContent::Text("pinned".to_owned()),
            None,
            2,
            50,
        )
        .expect("second item should be captured");
    data.set_clipboard_entry_pinned(pinned, true)
        .expect("item should be pinnable");
    data.add_clipboard_entry(ClipboardEntryContent::Text("newer".to_owned()), None, 3, 50)
        .expect("third item should be captured");

    data.add_clipboard_entry(
        ClipboardEntryContent::Text("new item".to_owned()),
        None,
        4,
        2,
    )
    .expect("lowering the configured limit should prune old items");

    assert_eq!(data.clipboard_history_entries().len(), 2);
    assert!(
        data.clipboard_history_entries()
            .iter()
            .any(|entry| entry.id == pinned && entry.pinned)
    );
    assert!(
        data.clipboard_history_entries()
            .iter()
            .any(|entry| entry.content == ClipboardEntryContent::Text("new item".to_owned()))
    );
}

#[test]
fn file_references_round_trip_without_copying_the_target() {
    let path = temp_file("widget-data.json");
    let mut data = LocalWidgetData::default();
    let id = data
        .add_file_reference(r"C:\Temp\report.pdf".to_owned(), 42, 12)
        .expect("an absolute file reference should be accepted");
    save_to(&path, &data).expect("file references should save atomically");

    let loaded = load_from(&path).expect("saved file references should load");
    assert_eq!(loaded.file_drop_entries().len(), 1);
    assert_eq!(loaded.file_drop_entries()[0].id, id);
    assert_eq!(loaded.file_drop_entries()[0].path, r"C:\Temp\report.pdf");
    assert_eq!(loaded.file_drop_entries()[0].added_at_unix_ms, 42);

    let _ = fs::remove_dir_all(path.parent().expect("temp file parent"));
}

#[test]
fn file_references_enforce_absolute_paths_duplicates_and_item_limits() {
    let mut data = LocalWidgetData::default();
    assert_eq!(
        data.add_file_reference("relative.txt".to_owned(), 1, 12)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );

    let first = r"C:\Temp\sample.txt".to_owned();
    data.add_file_reference(first.clone(), 1, 1)
        .expect("first reference should be accepted");
    assert_eq!(
        data.add_file_reference(first.to_ascii_uppercase(), 2, 1)
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        data.add_file_reference(r"C:\Temp\other.txt".to_owned(), 3, 1)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );

    let id = data.file_drop_entries()[0].id;
    data.delete_file_reference(id)
        .expect("reference should be removable");
    assert_eq!(data.file_drop_entries(), []);
    data.add_file_reference(r"C:\Temp\other.txt".to_owned(), 4, 1)
        .expect("a removed reference should free one slot");
    data.clear_file_references();
    assert_eq!(data.file_drop_entries(), []);
}

#[test]
fn note_and_task_mutations_round_trip_atomically() {
    let path = temp_file("widget-data.json");
    let mut data = LocalWidgetData::default();
    let note_id = data
        .add_note("  Release checklist  ".to_owned(), "draft".to_owned(), 12)
        .expect("valid note should be accepted");
    data.update_note(
        note_id,
        "Release checklist".to_owned(),
        "ready".to_owned(),
        13,
    )
    .expect("existing note should update");
    data.set_note_pinned(note_id, true)
        .expect("existing note should pin");
    data.set_quick_note_draft(QuickNoteDraft {
        note_id: Some(note_id),
        title: "Release checklist".to_owned(),
        body: "unsaved revision".to_owned(),
        updated_at_unix_ms: 14,
    })
    .expect("valid draft should be retained for recovery");
    let task_id = data
        .add_task("Review the release".to_owned(), 14)
        .expect("valid task should be accepted");
    data.set_task_completed(task_id, true)
        .expect("existing task should complete");
    save_to(&path, &data).expect("store should be atomically written");

    let loaded = load_from(&path).expect("saved data should load");
    assert_eq!(loaded, data);
    assert!(loaded.notes()[0].pinned);
    assert_eq!(loaded.quick_note_draft().unwrap().body, "unsaved revision");
    assert!(loaded.tasks()[0].completed);

    let _ = fs::remove_dir_all(path.parent().expect("temp file parent"));
}

#[test]
fn deleting_and_repinning_keep_one_pinned_note() {
    let mut data = LocalWidgetData::default();
    let first = data
        .add_note("One".to_owned(), String::new(), 1)
        .expect("first note");
    let second = data
        .add_note("Two".to_owned(), String::new(), 2)
        .expect("second note");

    data.set_note_pinned(first, true).expect("pin first");
    data.set_note_pinned(second, true).expect("repin second");
    assert_eq!(data.notes().iter().filter(|note| note.pinned).count(), 1);
    assert_eq!(data.notes()[1].id, second);
    assert!(data.notes()[1].pinned);

    data.delete_note(second).expect("delete pinned note");
    assert!(data.notes().iter().all(|note| !note.pinned));
}

#[test]
fn invalid_json_is_reported_without_replacing_it_with_empty_data() {
    let path = temp_file("widget-data.json");
    fs::create_dir_all(path.parent().expect("temp file parent")).expect("temp directory");
    fs::write(&path, b"not json").expect("invalid data fixture");

    assert_eq!(
        load_from(&path).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(fs::read(&path).expect("original file remains"), b"not json");

    let _ = fs::remove_dir_all(path.parent().expect("temp file parent"));
}

#[test]
fn record_and_text_limits_are_enforced_before_persistence() {
    let mut data = LocalWidgetData::default();
    assert_eq!(
        data.add_task("  ".to_owned(), 1).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        data.add_note(
            "Long body".to_owned(),
            "x".repeat(MAX_NOTE_BODY_CHARS + 1),
            1
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::InvalidInput
    );

    for index in 0..MAX_TODO_TASKS {
        data.add_task(format!("Task {index}"), index as u64)
            .expect("tasks under the cap should be accepted");
    }
    assert_eq!(
        data.add_task("One too many".to_owned(), 0)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn unsupported_or_inconsistent_data_is_rejected() {
    let path = temp_file("widget-data.json");
    fs::create_dir_all(path.parent().expect("temp file parent")).expect("temp directory");
    fs::write(&path, br#"{"schema_version":99}"#).expect("version fixture");
    assert_eq!(
        load_from(&path).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );

    // A duplicate record id is skipped record-wise instead of rejecting the file:
    // the first record wins and everything else still loads.
    fs::write(
        &path,
        br#"{"schema_version":1,"next_id":2,"notes":[{"id":1,"title":"A","body":"","pinned":false,"updated_at_unix_ms":0},{"id":1,"title":"B","body":"","pinned":false,"updated_at_unix_ms":0}],"tasks":[]}"#,
    )
    .expect("duplicate fixture");
    let loaded = load_from(&path).expect("duplicate record should be skipped, not fatal");
    assert_eq!(loaded.notes().len(), 1);
    assert_eq!(loaded.notes()[0].title, "A");

    let _ = fs::remove_dir_all(path.parent().expect("temp file parent"));
}

#[test]
fn broken_or_newer_records_are_skipped_without_losing_the_rest() {
    let path = temp_file("widget-data.json");
    fs::create_dir_all(path.parent().expect("temp file parent")).expect("temp directory");
    // One good record per collection, surrounded by records this build cannot use:
    // an empty-title note, a wrong-typed task id, a relative file path, and a
    // clipboard content kind only a newer build understands.
    fs::write(
        &path,
        br#"{
            "schema_version": 1,
            "next_id": 3,
            "notes": [
                {"id":1,"title":"Keep me","body":"ok","pinned":true,"updated_at_unix_ms":0},
                {"id":2,"title":"  ","body":"bad","pinned":true,"updated_at_unix_ms":0}
            ],
            "tasks": [
                {"id":"nope","title":"bad id","completed":false,"created_at_unix_ms":0},
                {"id":3,"title":"Real task","completed":false,"created_at_unix_ms":0}
            ],
            "quick_note_draft": {"note_id":2,"title":"dangling","body":"","updated_at_unix_ms":0},
            "file_drop_entries": [
                {"id":4,"path":"relative.txt","added_at_unix_ms":0},
                {"id":5,"path":"C:\\Temp\\a.txt","added_at_unix_ms":0}
            ],
            "clipboard_history_entries": [
                {"id":6,"content":{"kind":"jpeg_base64","value":"AAAA"},"source_app":null,"captured_at_unix_ms":0,"pinned":false},
                {"id":7,"content":{"kind":"text","value":"hello"},"source_app":null,"captured_at_unix_ms":0,"pinned":false}
            ]
        }"#,
    )
    .expect("tolerant-load fixture");

    let loaded = load_from(&path).expect("salvageable records should load");
    assert_eq!(loaded.notes().len(), 1);
    assert_eq!(loaded.notes()[0].title, "Keep me");
    assert_eq!(loaded.tasks().len(), 1);
    assert_eq!(loaded.tasks()[0].title, "Real task");
    assert_eq!(loaded.file_drop_entries().len(), 1);
    assert_eq!(loaded.clipboard_history_entries().len(), 1);
    assert_eq!(
        loaded.clipboard_history_entries()[0].content,
        ClipboardEntryContent::Text("hello".to_owned())
    );
    // The draft referenced the skipped note, so it is dropped along with it, and the
    // surviving single pinned note keeps its pin.
    assert!(loaded.quick_note_draft().is_none());
    assert!(loaded.notes()[0].pinned);

    let _ = fs::remove_dir_all(path.parent().expect("temp file parent"));
}

#[test]
fn update_from_reloads_latest_data_instead_of_overwriting_a_concurrent_writer() {
    let path = temp_file("widget-data.json");
    let mut writer_a = LocalWidgetData::default();
    writer_a
        .add_note("From A".to_owned(), String::new(), 1)
        .expect("writer A note");
    save_to(&path, &writer_a).expect("writer A saves");

    // Writer B held an older (empty) snapshot; committing through `update_from`
    // re-reads A's record under the lock instead of replacing the file with B's
    // stale copy, so A's note survives B's edit.
    let mut b_data = LocalWidgetData::default();
    let mut b_stamp = None;
    let b_id = update_from(&path, &mut b_data, &mut b_stamp, |data| {
        data.add_task("From B".to_owned(), 2)
    })
    .expect("writer B task");
    let loaded = load_from(&path).expect("merged data loads");
    assert_eq!(loaded.notes().len(), 1);
    assert_eq!(loaded.notes()[0].title, "From A");
    assert_eq!(loaded.tasks().len(), 1);
    assert_eq!(loaded.tasks()[0].id, b_id);
    // The save went through the settings-style lock file next to the data file.
    assert!(path.with_file_name(".widget-data.json.lock").exists());

    let _ = fs::remove_dir_all(path.parent().expect("temp file parent"));
}

#[test]
fn update_from_reuses_the_cached_snapshot_only_while_the_file_matches() {
    let path = temp_file("widget-data.json");
    let mut data = LocalWidgetData::default();
    let mut stamp = None;
    update_from(&path, &mut data, &mut stamp, |data| {
        data.add_task("First".to_owned(), 1)
    })
    .expect("first transaction");
    let cached_stamp = stamp.expect("a successful save stamps the file");
    assert_eq!(stamp, Some(cached_stamp));
    update_from(&path, &mut data, &mut stamp, |data| {
        data.add_task("Second".to_owned(), 2)
    })
    .expect("second transaction reuses the cached snapshot");
    assert_eq!(load_from(&path).expect("saved data").tasks().len(), 2);

    // An external writer replaces the file: the cached stamp no longer matches,
    // so its records are re-read before the edit instead of being overwritten.
    let mut external = LocalWidgetData::default();
    external
        .add_note("External".to_owned(), String::new(), 3)
        .expect("external note");
    save_to(&path, &external).expect("external save");
    update_from(&path, &mut data, &mut stamp, |data| {
        data.add_task("Third".to_owned(), 4)
    })
    .expect("third transaction reloads the external file");

    let loaded = load_from(&path).expect("merged data loads");
    assert_eq!(loaded.notes().len(), 1, "external record must survive");
    assert_eq!(
        loaded.tasks().len(),
        1,
        "stale cached tasks must not return"
    );
    assert_eq!(loaded.tasks()[0].title, "Third");

    let _ = fs::remove_dir_all(path.parent().expect("temp file parent"));
}

#[test]
fn failed_edit_leaves_the_cached_snapshot_unchanged() {
    let path = temp_file("widget-data.json");
    let mut data = LocalWidgetData::default();
    let mut stamp = None;
    update_from(&path, &mut data, &mut stamp, |data| {
        data.add_note("Kept".to_owned(), String::new(), 1)
    })
    .expect("seed note");

    let failed = update_from::<()>(&path, &mut data, &mut stamp, |data| {
        data.add_task("Partially applied".to_owned(), 2)?;
        Err(io::Error::new(io::ErrorKind::InvalidInput, "rejected"))
    });
    assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert_eq!(data.tasks(), [], "the failed edit must not be published");
    assert_eq!(data.notes().len(), 1);

    let loaded = load_from(&path).expect("file unchanged");
    assert_eq!(loaded.tasks(), [], "the failed edit must not persist");
    assert_eq!(loaded.notes().len(), 1);

    let _ = fs::remove_dir_all(path.parent().expect("temp file parent"));
}

#[test]
fn data_file_stamp_changes_after_a_save() {
    let path = temp_file("widget-data.json");
    let (_, missing) = load_with_stamp(&path).expect("missing file loads");
    assert_eq!(missing, Some(DataFileStamp::Missing));

    save_to(&path, &LocalWidgetData::default()).expect("create the data file");
    let (_, present) = load_with_stamp(&path).expect("created file loads");
    let present = present.expect("a stable file has a stamp");
    assert_ne!(present, DataFileStamp::Missing);

    let mut external = LocalWidgetData::default();
    external.add_task("Changed".to_owned(), 1).expect("task");
    save_to(&path, &external).expect("replace the data file");
    let (_, replaced) = load_with_stamp(&path).expect("replaced file loads");
    assert_ne!(
        replaced,
        Some(present),
        "a save must invalidate the old stamp"
    );

    let _ = fs::remove_dir_all(path.parent().expect("temp file parent"));
}
