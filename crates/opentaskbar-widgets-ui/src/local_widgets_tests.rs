use super::*;
use opentaskbar_core::local_widget_data::load_from;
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
fn prepared_load_publishes_once_and_never_replaces_newer_state() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    // The disk read is prepared without mutating the store.
    let pending = store.prepare_load().expect("an unloaded store has a read");
    assert!(store.data().is_none());
    store.publish_load(pending);
    assert!(store.data().is_some());
    // Once loaded there is nothing left to read.
    assert!(store.prepare_load().is_none());

    // A read prepared before a write must not roll the store back to the
    // on-disk snapshot when it is published afterwards.
    let mut store = LocalWidgetStore::at(path.clone());
    let stale = store.prepare_load().expect("unloaded store");
    store
        .transact(|data| {
            data.add_note("Fresh".to_owned(), "Body".to_owned(), 1)?;
            Ok(())
        })
        .expect("note should persist");
    store.publish_load(stale);
    let notes = store.data().expect("store stays loaded").notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].title, "Fresh");

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn runtime_store_loader_publishes_a_seeded_store_outside_the_lock() {
    use crate::WidgetRuntime;
    let path = temp_store_path();
    let mut writer = LocalWidgetStore::at(path.clone());
    writer.ensure_loaded();
    writer
        .transact(|data| {
            data.add_note("Seeded".to_owned(), "Body".to_owned(), 1)?;
            Ok(())
        })
        .expect("seed note");
    let runtime = WidgetRuntime {
        local_widget_store: std::sync::Mutex::new(LocalWidgetStore::at(path.clone())),
        ..Default::default()
    };
    runtime.load_local_widget_store();
    assert_eq!(
        runtime
            .local_widget_store
            .lock()
            .unwrap()
            .data()
            .expect("store loaded")
            .notes()
            .len(),
        1
    );
    // Once loaded, another call neither re-reads nor replaces the state.
    runtime.load_local_widget_store();
    assert_eq!(
        runtime
            .local_widget_store
            .lock()
            .unwrap()
            .data()
            .unwrap()
            .notes()
            .len(),
        1
    );
    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn task_validation_clears_on_success_without_reusing_note_errors() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::from_path_for_test(path.clone());
    store.ensure_loaded();
    let mut view = TodoView {
        draft_text: "a".repeat(opentaskbar_core::local_widget_data::MAX_TITLE_CHARS + 1),
        ..Default::default()
    };
    view.submit(&mut store);
    assert_eq!(view.message_key, Some("DeveloperInvalidInput"));
    assert_eq!(store.data().unwrap().tasks(), []);
    view.draft_text = "task".into();
    view.submit(&mut store);
    assert!(view.message_key.is_none());
    assert_eq!(view.draft_text, "");
    assert_eq!(store.data().unwrap().tasks().len(), 1);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn quick_notes_and_todo_specs_show_empty_state_without_sample_records() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();

    let quick_notes = quick_notes_spec(&store, &QuickNotesView::default(), true);
    assert!(
        matches!(&quick_notes.blocks[1], FlyoutBlock::SegmentedTabs {items, disabled:false}
        if items[0].0 == TEXT_NOTES_TAB && items[0].2 && items[1].0 == CHECKLIST_TAB && !items[1].2)
    );
    let todo = todo_spec(&store, &TodoView::default(), true);
    assert!(
        quick_notes
            .blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::Note(text) if text == opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::QuickNotesEmpty)))
    );
    assert!(
        todo.blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::Note(text) if text == opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::TodoEmpty)))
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
        FlyoutBlock::NoteListRow { title, .. } if title == "Local note"
    )));
    assert!(todo_spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::TaskRow { text, .. } if text == "Local task"
    )));

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn note_draft_save_debounces_on_idle_and_bounds_continuous_typing() {
    use std::time::{Duration, Instant};

    let t0 = Instant::now();
    let mut save = NoteDraftSave::default();
    assert!(!save.due(t0), "nothing pending");

    save.mark_dirty(t0);
    assert!(
        !save.due(t0 + NoteDraftSave::IDLE / 2),
        "a change right before the tick keeps the draft pending"
    );
    assert!(
        save.due(t0 + NoteDraftSave::IDLE),
        "an idle pause persists the draft"
    );

    // Continuous typing keeps pushing the idle check out, but the maximum
    // delay still forces a periodic save so a long edit is never unbounded.
    save.mark_dirty(t0 + Duration::from_millis(900));
    assert!(!save.due(t0 + Duration::from_millis(1_100)));
    assert!(save.due(t0 + NoteDraftSave::MAX_DELAY));

    save.saved();
    assert!(!save.due(t0 + NoteDraftSave::MAX_DELAY * 2));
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
        FlyoutBlock::DropZone { label, .. } if label == opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::FileDropDropOrChoose)
    )));
    assert!(
        !empty
            .blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::FileReferenceRow { .. }))
    );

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
fn island_file_drop_actions_follow_reference_ids_after_reordering() {
    use crate::WidgetRuntime;
    use opentaskbar_core::settings::DockSettings;

    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    let first = store
        .transact(|data| data.add_file_reference(r"C:\Temp\first.txt".into(), 1, 5))
        .expect("save first reference");
    let mut runtime = WidgetRuntime {
        local_widget_store: std::sync::Mutex::new(store),
        ..Default::default()
    };
    let settings = DockSettings::default();
    let spec = runtime.island_detail_spec("filedrop", &settings);
    assert!(
        spec.actions
            .iter()
            .any(|action| action.id == format!("remove_id:{first}"))
    );
    assert!(
        spec.actions
            .iter()
            .any(|action| action.id == format!("copy_id:{first}"))
    );
    let second = runtime
        .local_widget_store
        .lock()
        .expect("store lock")
        .transact(|data| data.add_file_reference(r"C:\Temp\second.txt".into(), 2, 5))
        .expect("save second reference");
    assert!(runtime.handle_island_detail_action(
        "filedrop",
        &format!("remove_id:{first}"),
        &settings
    ));
    assert!(!runtime.handle_island_detail_action(
        "filedrop",
        &format!("remove_id:{first}"),
        &settings
    ));
    let store = runtime.local_widget_store.lock().expect("store lock");
    let entries = store.data().expect("loaded store").file_drop_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, second);
    drop(store);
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
            if text == opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::ClipboardConsentQuestion)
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
            .any(|block| matches!(block, FlyoutBlock::ClipboardItemRow { .. }))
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
        FlyoutBlock::ClipboardItemRow { text, .. } if text == "Rust project notes"
    )));
    assert!(!filtered.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::ClipboardItemRow { text, .. } if text == "Dinner recipe"
    )));

    view.confirm_clear = true;
    let confirm = clipboard_history_spec(&store, &view, true, true);
    assert!(confirm.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text)
            if text == opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::ClipboardClearConfirm)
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
fn clipboard_history_separates_image_strip_and_uncapped_text_list_with_delete_and_release() {
    use base64::Engine as _;
    use std::io::Cursor;

    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();

    let mut png_bytes = Vec::new();
    let img = image::RgbaImage::from_pixel(160, 80, image::Rgba([0x20, 0x80, 0xf0, 0xff]));
    let encoded_ok = image::DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .is_ok();
    assert!(encoded_ok);
    let b64_a = base64::engine::general_purpose::STANDARD.encode(&png_bytes);

    let mut png_bytes_b = Vec::new();
    let img_b = image::RgbaImage::from_pixel(120, 120, image::Rgba([0xf0, 0x30, 0x40, 0xff]));
    let encoded_b_ok = image::DynamicImage::ImageRgba8(img_b)
        .write_to(&mut Cursor::new(&mut png_bytes_b), image::ImageFormat::Png)
        .is_ok();
    assert!(encoded_b_ok);
    let b64_b = base64::engine::general_purpose::STANDARD.encode(&png_bytes_b);

    let persisted = store.transact(|data| {
        for idx in 0..15u64 {
            data.add_clipboard_entry(
                ClipboardEntryContent::Text(format!("Captured text item {idx}")),
                Some("editor.exe".to_owned()),
                100 + idx,
                50,
            )?;
        }
        data.add_clipboard_entry(
            ClipboardEntryContent::PngBase64(b64_a.clone()),
            Some("snip.exe".to_owned()),
            200,
            50,
        )?;
        data.add_clipboard_entry(
            ClipboardEntryContent::PngBase64(b64_b.clone()),
            Some("paint.exe".to_owned()),
            201,
            50,
        )?;
        Ok(())
    });
    assert!(persisted.is_ok());

    let mut view = ClipboardHistoryView::default();
    let text_spec = clipboard_history_spec(&store, &view, true, true);
    assert!(
        text_spec
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::SegmentedTabs { items, .. } if items.len() == 2))
    );
    assert!(
        text_spec
            .blocks
            .iter()
            .all(|b| !matches!(b, FlyoutBlock::ImageStrip(_)))
    );

    let text_rows: Vec<_> = text_spec
        .blocks
        .iter()
        .filter(|block| matches!(block, FlyoutBlock::ClipboardItemRow { .. }))
        .collect();
    assert_eq!(text_rows.len(), 15);
    assert!(text_rows.iter().enumerate().all(|(idx, block)| matches!(
        block,
        FlyoutBlock::ClipboardItemRow { id, delete_id, .. }
            if *id == CLIPBOARD_COPY_BASE + idx as u32
                && *delete_id == CLIPBOARD_DELETE_BASE + idx as u32
    )));

    view.active_tab = ClipboardTab::Media;
    let media_spec = clipboard_history_spec(&store, &view, true, true);
    assert!(
        media_spec
            .blocks
            .iter()
            .all(|b| !matches!(b, FlyoutBlock::ClipboardItemRow { .. }))
    );
    let strip_items = media_spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::ImageStrip(items) => Some(items),
        _ => None,
    });
    assert!(strip_items.is_some());
    if let Some(items) = strip_items {
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, CLIPBOARD_IMAGE_COPY_BASE);
        assert_eq!(items[0].delete_id, CLIPBOARD_IMAGE_DELETE_BASE);
        assert!(items[0].thumbnail.is_some());
        if let Some(thumb) = &items[0].thumbnail {
            assert!(thumb.width <= crate::clipboard_cache::CLIPBOARD_THUMB_MAX_EDGE);
            assert!(thumb.height <= crate::clipboard_cache::CLIPBOARD_THUMB_MAX_EDGE);
            assert_eq!(thumb.bgra.len(), (thumb.width * thumb.height * 4) as usize);
        }
    }
    assert_eq!(view.cached_image_count(), 2);
    assert!(view.cached_image_bytes() > 0);

    // Deleting an image entry immediately evicts its thumbnail and refreshes the strip.
    let deleted_img = clipboard_image_entry_at(&store, 0, "");
    assert!(deleted_img.is_ok());
    if let Ok((img_id, _, _)) = deleted_img {
        let rm = store.transact(|data| data.delete_clipboard_entry(img_id));
        assert!(rm.is_ok());
        view.evict_cached_image(img_id);
    }
    assert_eq!(view.cached_image_count(), 1);
    let after_img_del = clipboard_history_spec(&store, &view, true, true);
    let remaining_images = after_img_del.blocks.iter().find_map(|block| match block {
        FlyoutBlock::ImageStrip(items) => Some(items.len()),
        _ => None,
    });
    assert_eq!(remaining_images, Some(1));

    // Deleting a text entry immediately refreshes the text list.
    view.active_tab = ClipboardTab::Text;
    let deleted_text = clipboard_text_entry_at(&store, 0, "");
    assert!(deleted_text.is_ok());
    if let Ok((text_id, _, _)) = deleted_text {
        let rm = store.transact(|data| data.delete_clipboard_entry(text_id));
        assert!(rm.is_ok());
    }
    let after_text_del = clipboard_history_spec(&store, &view, true, true);
    let remaining_text = after_text_del
        .blocks
        .iter()
        .filter(|block| matches!(block, FlyoutBlock::ClipboardItemRow { .. }))
        .count();
    assert_eq!(remaining_text, 14);

    // Disabling clipboard history immediately releases cached thumbnails.
    let _disabled = clipboard_history_spec(&store, &view, false, true);
    assert_eq!(view.cached_image_count(), 0);
    assert_eq!(view.cached_image_bytes(), 0);

    if let Some(parent) = path.parent() {
        let _ = fs::remove_dir_all(parent);
    }
}

#[test]
fn clipboard_text_classifier_detects_colors_links_paths_code_and_text() {
    assert_eq!(
        classify_clipboard_text("#A6CBFF"),
        ClipboardItemKind::Color {
            r: 0xA6,
            g: 0xCB,
            b: 0xFF
        }
    );
    assert_eq!(
        classify_clipboard_text("#f80"),
        ClipboardItemKind::Color {
            r: 0xFF,
            g: 0x88,
            b: 0x00
        }
    );
    assert_eq!(
        classify_clipboard_text("rgb(116, 226, 196)"),
        ClipboardItemKind::Color {
            r: 116,
            g: 226,
            b: 196
        }
    );
    assert_eq!(
        classify_clipboard_text("https://example.org/docs/guide"),
        ClipboardItemKind::Link {
            domain: "example.org".to_owned()
        }
    );
    assert!(matches!(
        classify_clipboard_text(r"C:\Users\demo\Documents\report.pdf"),
        ClipboardItemKind::FilePath { ref filename, .. } if filename == "report.pdf"
    ));
    assert_eq!(
        classify_clipboard_text("cargo fmt --all -- --check"),
        ClipboardItemKind::Code
    );
    assert_eq!(
        classify_clipboard_text("fn add(a: i32, b: i32) -> i32 { a + b }"),
        ClipboardItemKind::Code
    );
    assert_eq!(
        classify_clipboard_text("Review keyboard shortcuts before release"),
        ClipboardItemKind::Text
    );
}

#[test]
fn removing_file_drop_entry_never_deletes_real_file_on_disk() {
    let path = temp_store_path();
    let dir = path.parent().expect("temp dir").to_path_buf();
    fs::create_dir_all(&dir).expect("create temp dir");
    let real_file = dir.join("important-document.txt");
    fs::write(&real_file, b"keep intact").expect("write real file");
    let real_file_str = real_file.to_string_lossy().into_owned();

    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();
    let added = add_file_drop_references(&mut store, &[real_file_str], 10).expect("add ref");
    assert_eq!(added.added, 1);

    let spec = file_drop_spec(&store, &FileDropView::default(), true);
    assert!(matches!(
        spec.blocks.last(),
        Some(FlyoutBlock::FileReferenceRow {
            size_label: None,
            remove_id: FILE_DROP_REMOVE_BASE,
            ..
        })
    ));
    let entry_id = store
        .data()
        .expect("data")
        .file_drop_entries()
        .first()
        .expect("entry")
        .id;
    store
        .transact(|data| data.delete_file_reference(entry_id))
        .expect("remove ref");

    assert_eq!(store.data().expect("data").file_drop_entries().len(), 0);
    assert!(
        real_file.exists(),
        "real file on disk must never be deleted"
    );
    assert_eq!(
        fs::read(&real_file).expect("read back"),
        b"keep intact".to_vec()
    );

    let _ = fs::remove_dir_all(&dir);
}
