use super::*;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn temp_store_path() -> PathBuf {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir()
        .join(format!(
            "opentaskbar-app-local-widgets-{}-{sequence}",
            std::process::id()
        ))
        .join("widget-data.json")
}

#[test]
fn quick_notes_and_todo_specs_show_empty_state_without_sample_records() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();

    let quick_notes = quick_notes_spec(&store, &QuickNotesView::default(), true);
    let todo = todo_spec(&store, &TodoView::default(), true);
    assert!(
        quick_notes
            .blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::Note(text) if text == &opentaskbar_core::i18n::t("QuickNotesEmpty")))
    );
    assert!(
        todo.blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::Note(text) if text == &opentaskbar_core::i18n::t("TodoEmpty")))
    );
    assert!(
        !quick_notes
            .blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::ActionRow { .. }))
    );
    assert!(
        !todo
            .blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::ActionRow { .. }))
    );

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn local_widget_store_publishes_only_after_persistent_write() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();
    store
        .transact(|data| {
            data.add_note("Local note".to_owned(), "Body".to_owned(), 1)?;
            data.add_task("Local task".to_owned(), 2)?;
            Ok(())
        })
        .expect("local records should persist");

    let persisted = load_from(&path).expect("store should be readable after write");
    assert_eq!(persisted.notes()[0].title, "Local note");
    assert_eq!(persisted.tasks()[0].title, "Local task");
    let notes_spec = quick_notes_spec(&store, &QuickNotesView::default(), true);
    let todo_spec = todo_spec(&store, &TodoView::default(), true);
    assert!(notes_spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::ActionRow { title, .. } if title == "Local note"
    )));
    assert!(todo_spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::ActionRow { title, .. } if title == "Local task"
    )));

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn quick_notes_chip_reads_the_saved_count_and_latest_title() {
    use crate::{WidgetChipSpec, WidgetRuntime, island_productivity::ProductivityChip};
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();
    store
        .transact(|data| {
            data.add_note("First".into(), "Body".into(), 1)?;
            data.add_note("Second".into(), "Body".into(), 2)?;
            Ok(())
        })
        .expect("save notes");
    let runtime = WidgetRuntime {
        local_widget_store: std::sync::Mutex::new(store),
        ..Default::default()
    };
    assert!(matches!(
        runtime.chip_spec("quicknotes", &opentaskbar_core::settings::DockSettings::default(), true),
        WidgetChipSpec::IslandProductivity(ProductivityChip::Notes {latest, count: 2}) if latest == "Second"
    ));
    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn local_widget_store_transact_preserves_external_writes_after_load() {
    // The store holds an in-memory snapshot; a record another writer persists
    // after that snapshot must survive this store's next transaction instead
    // of being overwritten by the stale copy.
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();
    store
        .transact(|data| {
            data.add_note("First".to_owned(), "Body".to_owned(), 1)?;
            Ok(())
        })
        .expect("first note should persist");

    // External writer (another window/process) adds a task via its own load.
    let mut external = load_from(&path).expect("external load");
    external
        .add_task("External task".to_owned(), 2)
        .expect("external task");
    opentaskbar_core::local_widget_data::save_to(&path, &external)
        .expect("external write should persist");

    store
        .transact(|data| {
            data.add_note("Second".to_owned(), "Body".to_owned(), 3)?;
            Ok(())
        })
        .expect("second note should persist");

    let persisted = load_from(&path).expect("store should be readable after write");
    assert!(
        persisted.tasks().iter().any(|t| t.title == "External task"),
        "external task must not be lost to the stale snapshot"
    );
    assert_eq!(persisted.notes().len(), 2);
    assert!(
        store
            .data()
            .expect("loaded store")
            .tasks()
            .iter()
            .any(|t| t.title == "External task"),
        "published in-memory state must include the external record"
    );

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn local_widget_store_recovers_an_unfinished_note_draft() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();
    let draft = QuickNotesView {
        creating: true,
        title: "Working draft".to_owned(),
        body: "Keep this after closing.".to_owned(),
        dirty: true,
        ..QuickNotesView::default()
    };
    persist_note_draft(&mut store, &draft).expect("draft should persist");
    let persisted = load_from(&path).expect("draft should be readable");
    let persisted_draft = persisted.quick_note_draft().expect("draft should exist");
    assert_eq!(persisted_draft.note_id, None);
    assert_eq!(persisted_draft.title, draft.title);
    assert_eq!(persisted_draft.body, draft.body);

    let mut recovered = QuickNotesView::default();
    restore_note_draft(&store, &mut recovered);
    assert!(recovered.creating);
    assert!(recovered.dirty);
    assert_eq!(recovered.title, "Working draft");
    assert_eq!(recovered.body, "Keep this after closing.");
    assert_eq!(recovered.message_key, Some("QuickNotesDraftRestored"));

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn file_drop_specs_use_only_saved_references_and_enforce_configured_limits() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();

    let empty = file_drop_spec(&store, &FileDropView::default(), true);
    assert!(empty.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::DropZone { label, .. } if label == &opentaskbar_core::i18n::t("FileDropDropHere")
    )));
    assert!(empty.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text) if text == &opentaskbar_core::i18n::t("FileDropEmpty")
    )));

    let summary = add_file_drop_references(
        &mut store,
        &[r"C:\Temp\one.txt".to_owned(), r"C:\Temp\one.txt".to_owned()],
        2,
    )
    .expect("valid absolute references should be recorded");
    assert_eq!(summary.added, 1);
    assert_eq!(summary.duplicates, 1);
    assert!(!summary.limit_reached);

    let spec = file_drop_spec(&store, &FileDropView::default(), false);
    assert!(spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::FileReferenceRow { title, .. } if title == "one.txt"
    )));

    let limited = add_file_drop_references(&mut store, &[r"C:\Temp\two.txt".to_owned()], 1)
        .expect("the limit is reported without corrupting saved references");
    assert_eq!(limited.added, 0);
    assert!(limited.limit_reached);
    assert_eq!(
        store
            .data()
            .expect("loaded store")
            .file_drop_entries()
            .len(),
        1
    );

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn clipboard_history_requires_consent_and_filters_saved_entries() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();

    let paused = clipboard_history_spec(&store, &ClipboardHistoryView::default(), false, true);
    assert!((paused.width_dips - 308.0).abs() < 0.01);
    assert!(paused.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Paragraph(text)
            if text == &opentaskbar_core::i18n::t("ClipboardConsentQuestion")
    )));
    assert!(paused.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::ButtonBar(buttons)
            if buttons.iter().any(|button| button.id == CLIPBOARD_ENABLE_ID)
    )));
    assert!(
        !paused
            .blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::AppRow { .. }))
    );

    store
        .transact(|data| {
            data.add_clipboard_entry(
                ClipboardEntryContent::Text("Rust project notes".to_owned()),
                Some("editor.exe".to_owned()),
                1,
                50,
            )?;
            data.add_clipboard_entry(
                ClipboardEntryContent::Text("Dinner recipe".to_owned()),
                Some("browser.exe".to_owned()),
                2,
                50,
            )?;
            Ok(())
        })
        .expect("clipboard items should persist locally");

    let mut view = ClipboardHistoryView {
        search: "rust".to_owned(),
        ..ClipboardHistoryView::default()
    };
    let filtered = clipboard_history_spec(&store, &view, true, true);
    assert!(filtered.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::AppRow { title, .. } if title == "Rust project notes"
    )));
    assert!(!filtered.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::AppRow { title, .. } if title == "Dinner recipe"
    )));

    view.confirm_clear = true;
    let confirm = clipboard_history_spec(&store, &view, true, true);
    assert!(confirm.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text)
            if text == &opentaskbar_core::i18n::t("ClipboardClearConfirm")
    )));
    assert!(confirm.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::ButtonBar(buttons)
            if buttons.iter().any(|button| button.id == CLIPBOARD_CANCEL_CLEAR_ID)
    )));

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn clipboard_image_preview_is_bounded_and_rejects_oversized_payloads() {
    use base64::Engine as _;
    use std::io::Cursor;

    // Oversized or invalid payloads are rejected before full decode.
    assert!(decode_clipboard_image_bounded("", true).is_none());
    assert!(decode_clipboard_image_bounded("not-valid-base64!!!", true).is_none());
    let oversized = "A".repeat(MAX_CLIPBOARD_B64_BYTES + 4);
    assert!(decode_clipboard_image_bounded(&oversized, true).is_none());

    // Valid small PNG produces both a 24x24 icon and a bounded premultiplied preview.
    let mut png_bytes = Vec::new();
    let img = image::RgbaImage::from_pixel(32, 16, image::Rgba([0x20, 0x80, 0xf0, 0xff]));
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .expect("encode test PNG");
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
    let decoded = decode_clipboard_image_bounded(&b64, true).expect("valid PNG must decode");
    assert_eq!((decoded.orig_w, decoded.orig_h), (32, 16));
    assert_eq!((decoded.icon.width, decoded.icon.height), (24, 24));
    let (pw, ph, pixels) = decoded.preview.as_deref().expect("preview must be present");
    assert!(*pw <= CLIPBOARD_PREVIEW_MAX_EDGE && *ph <= CLIPBOARD_PREVIEW_MAX_EDGE);
    assert_eq!(pixels.len(), (*pw * *ph * 4) as usize);
}
