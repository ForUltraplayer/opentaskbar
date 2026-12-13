use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

/// A fresh file path in its own temporary folder.
fn temp_file(name: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "otb-sticky-notes-{name}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir.join(FILE_NAME)
}

/// Item texts of note `id`, a done item marked with a leading `+`.
fn items(book: &NoteBook, id: u64) -> Vec<String> {
    book.get(id)
        .map(|note| {
            note.items
                .iter()
                .map(|item| format!("{}{}", if item.done { "+" } else { "" }, item.text))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn add_trims_and_refuses_empty_or_too_many_notes() {
    let mut book = NoteBook::default();
    assert_eq!(book.add("   "), Err(NoteError::Empty));
    let first = book.add("  milk  ").unwrap();
    assert_eq!(book.get(first).unwrap().title, "milk");
    assert_eq!(items(&book, first).len(), 0);
    for n in 1..MAX_NOTES {
        book.add(&format!("note {n}")).unwrap();
    }
    assert_eq!(book.add("one more"), Err(NoteError::TooManyNotes));
    assert_eq!(book.notes().len(), MAX_NOTES);
}

#[test]
fn set_item_appends_edits_and_deletes_items() {
    let mut book = NoteBook::default();
    let id = book.add("shopping").unwrap();
    assert_eq!(book.set_item(id, 0, "milk"), Ok(Edit::Changed));
    assert_eq!(book.set_item(id, 1, " bread "), Ok(Edit::Changed));
    assert_eq!(items(&book, id), ["milk", "bread"]);
    // Editing an item in place keeps its tick.
    book.toggle_done(id, 0).unwrap();
    assert_eq!(book.set_item(id, 0, "oat milk"), Ok(Edit::Changed));
    assert_eq!(book.set_item(id, 0, "oat milk"), Ok(Edit::Unchanged));
    assert_eq!(items(&book, id), ["+oat milk", "bread"]);
    // An empty append or a gap changes nothing.
    assert_eq!(book.set_item(id, 2, "  "), Ok(Edit::Unchanged));
    assert_eq!(book.set_item(id, 9, "gap"), Ok(Edit::Unchanged));
    // Clearing an item deletes it but keeps the note.
    assert_eq!(book.set_item(id, 0, ""), Ok(Edit::Changed));
    assert_eq!(items(&book, id), ["bread"]);
    assert_eq!(book.set_item(id, 0, ""), Ok(Edit::Changed));
    assert_eq!(book.get(id).unwrap().title, "shopping");
    assert_eq!(book.set_item(99, 0, "x"), Err(NoteError::Missing));
}

#[test]
fn the_title_is_not_an_item_and_clearing_it_only_removes_an_empty_note() {
    let mut book = NoteBook::default();
    let id = book.add("Yapılacak işler:").unwrap();
    book.set_item(id, 0, "kargo").unwrap();
    assert_eq!(items(&book, id), ["kargo"]);
    assert_eq!(book.set_title(id, "İşler"), Ok(Edit::Changed));
    assert_eq!(book.get(id).unwrap().title, "İşler");
    // A checklist keeps its title.
    assert_eq!(book.set_title(id, " "), Ok(Edit::Unchanged));
    assert_eq!(book.get(id).unwrap().title, "İşler");
    book.set_item(id, 0, "").unwrap();
    assert_eq!(book.set_title(id, ""), Ok(Edit::NoteRemoved));
    assert!(book.get(id).is_none());
}

#[test]
fn items_are_capped() {
    let mut book = NoteBook::default();
    let id = book.add("list").unwrap();
    for n in 0..MAX_ITEMS {
        assert_eq!(
            book.set_item(id, n, &format!("item {n}")),
            Ok(Edit::Changed)
        );
    }
    assert_eq!(
        book.set_item(id, MAX_ITEMS, "too many"),
        Err(NoteError::TooManyItems)
    );
}

#[test]
fn items_tick_off_and_move() {
    let mut book = NoteBook::default();
    let id = book.add("list").unwrap();
    for (n, text) in ["a", "b", "c", "d"].into_iter().enumerate() {
        book.set_item(id, n, text).unwrap();
    }
    assert_eq!(book.toggle_done(id, 1), Ok(Edit::Changed));
    assert_eq!(items(&book, id), ["a", "+b", "c", "d"]);
    assert_eq!(book.toggle_done(id, 1), Ok(Edit::Changed));
    book.toggle_done(id, 1).unwrap();
    assert_eq!(book.toggle_done(id, 4), Err(NoteError::Missing));
    // Down, up and in place.
    assert_eq!(book.move_item(id, 0, 2), Ok(Edit::Changed));
    assert_eq!(items(&book, id), ["+b", "c", "a", "d"]);
    assert_eq!(book.move_item(id, 3, 0), Ok(Edit::Changed));
    assert_eq!(items(&book, id), ["d", "+b", "c", "a"]);
    assert_eq!(book.move_item(id, 2, 2), Ok(Edit::Unchanged));
    assert_eq!(book.move_item(id, 0, 4), Err(NoteError::Missing));
    assert_eq!(items(&book, id), ["d", "+b", "c", "a"]);
}

#[test]
fn an_edited_note_becomes_the_latest() {
    let mut book = NoteBook::default();
    let old = book.add("old").unwrap();
    let new = book.add("new").unwrap();
    assert_eq!(book.latest().map(|note| note.id), Some(new));
    book.set_item(old, 0, "touched").unwrap();
    assert_eq!(book.latest().map(|note| note.id), Some(old));
    book.set_item(new, 0, "x").unwrap();
    book.toggle_done(old, 0).unwrap();
    assert_eq!(book.latest().map(|note| note.id), Some(old));
    assert!(book.remove(old));
    assert!(!book.remove(old));
    assert_eq!(book.latest().map(|note| note.id), Some(new));
}

#[test]
fn json_round_trip_keeps_titles_items_ticks_and_order() {
    let mut book = NoteBook::default();
    let a = book.add("babamın doğum günü").unwrap();
    book.set_item(a, 0, "\"hediye\" al").unwrap();
    book.set_item(a, 1, "pasta").unwrap();
    book.toggle_done(a, 1).unwrap();
    book.add("second").unwrap();
    let parsed = NoteBook::from_json(&book.to_json()).expect("round trip");
    assert_eq!(parsed, book);
}

#[test]
fn version_one_lines_become_a_title_and_items() {
    let book = NoteBook::from_json(
        r#"{"version":1,"notes":[{"id":3,"lines":["Yapılacak işler:","kargo"," fatura "]}]}"#,
    )
    .expect("version 1");
    let note = book.get(3).unwrap();
    assert_eq!(note.title, "Yapılacak işler:");
    assert_eq!(items(&book, 3), ["kargo", "fatura"]);
}

#[test]
fn from_json_rejects_other_files_and_skips_bad_notes() {
    assert_eq!(NoteBook::from_json("nope"), None);
    assert_eq!(NoteBook::from_json(r#"{"notes": {}}"#), None);
    let book = NoteBook::from_json(
        r#"{"notes":[
            {"id":1,"title":"  a  ","items":[{"text":" x ","done":true},{"text":""},5,{"done":true},{"text":"y"}]},
            {"id":2,"title":"  "},
            {"id":4,"lines":["  "]},
            {"title":"no id"},
            {"id":1,"title":"duplicate id"}
        ]}"#,
    )
    .expect("valid root");
    assert_eq!(book.notes().len(), 1);
    assert_eq!(book.get(1).unwrap().title, "a");
    assert_eq!(items(&book, 1), ["+x", "y"]);
}

#[test]
fn notes_persist_across_restarts() {
    let path = temp_file("persist");
    let mut service = NoteService::with_path(path.clone());
    assert!(service.loaded().is_none(), "nothing read before load");
    service.load();
    let mut panel = NotesPanel::default();
    panel.click(NEW_ID, &mut service);
    panel.commit("shopping", &mut service);
    panel.commit("milk", &mut service);
    panel.click(CHECK_BASE, &mut service);
    panel.click(DONE_ID, &mut service);

    let mut restarted = NoteService::with_path(path.clone());
    restarted.load();
    let book = restarted.loaded().expect("loaded");
    assert_eq!(book.notes().len(), 1);
    assert_eq!(book.notes()[0].title, "shopping");
    assert_eq!(items(book, book.notes()[0].id), ["+milk"]);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn corrupt_file_is_set_aside_and_notes_start_empty() {
    let path = temp_file("corrupt");
    std::fs::write(&path, "[ not notes").unwrap();
    let mut service = NoteService::with_path(path.clone());
    assert_eq!(service.book(), &NoteBook::default());
    let dir = path.parent().unwrap();
    let kept = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("sticky-notes.json.invalid-"))
        .count();
    assert_eq!(kept, 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn panel_adds_edits_renames_reorders_and_deletes() {
    let path = temp_file("panel");
    let mut service = NoteService::with_path(path.clone());
    let mut panel = NotesPanel::default();

    // A new note with an empty title is not created.
    panel.click(NEW_ID, &mut service);
    panel.commit("  ", &mut service);
    assert_eq!(service.book().notes().len(), 0);
    panel.commit("first", &mut service);
    panel.commit("one", &mut service);
    panel.commit("two", &mut service);
    panel.click(DONE_ID, &mut service);
    panel.click(NEW_ID, &mut service);
    panel.commit("other note", &mut service);
    panel.click(DONE_ID, &mut service);
    assert_eq!(service.book().notes().len(), 2);

    // The list is newest first: row 1 is the first note. Edit its second item.
    panel.click(NOTE_BASE + 1, &mut service);
    panel.click(ITEM_BASE + 1, &mut service);
    panel.commit("edited", &mut service);
    let id = service.book().latest().unwrap().id;
    assert_eq!(items(service.book(), id), ["one", "edited"]);

    // Drag the second item to the top; other groups are ignored.
    panel.reorder(ITEMS_GROUP, 1, 0, &mut service);
    panel.reorder(ITEMS_GROUP + 1, 0, 1, &mut service);
    assert_eq!(items(service.book(), id), ["edited", "one"]);

    // Its delete button removes one item and leaves the rest in order.
    panel.commit("extra", &mut service);
    panel.click(ITEM_BASE + 2, &mut service);
    panel.click(REMOVE_BASE + 2, &mut service);
    assert_eq!(items(service.book(), id), ["edited", "one"]);
    assert_eq!(
        panel.view,
        View::Edit {
            note: Some(id),
            field: Field::NewItem
        }
    );

    // Rename it.
    panel.click(RENAME_ID, &mut service);
    panel.commit("renamed", &mut service);
    assert_eq!(service.book().get(id).unwrap().title, "renamed");
    assert_eq!(items(service.book(), id), ["edited", "one"]);

    // Delete the open note.
    panel.click(DELETE_ID, &mut service);
    assert!(service.book().get(id).is_none());
    assert_eq!(panel.view, View::List);
    assert_eq!(service.book().notes().len(), 1);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn panel_spec_heads_the_note_with_its_title_and_lists_items_as_checks() {
    let path = temp_file("spec");
    let mut service = NoteService::with_path(path.clone());
    let mut panel = NotesPanel::default();
    panel.click(NEW_ID, &mut service);
    panel.commit("Yapılacak işler:", &mut service);
    panel.commit("a", &mut service);
    panel.commit("b", &mut service);
    panel.click(CHECK_BASE + 1, &mut service);
    let spec = panel.spec(service.book(), true);
    assert!(matches!(
        &spec.blocks[0],
        FlyoutBlock::HeroHeader { title, .. } if title == "Yapılacak işler:"
    ));
    let rows: Vec<(&str, bool)> = spec
        .blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::CheckRow { text, done, .. } => Some((text.as_str(), *done)),
            _ => None,
        })
        .collect();
    assert_eq!(rows, [("a", false), ("b", true)]);
    assert!(
        spec.blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::TextInput { id: INPUT_ID, .. }))
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn chip_text_shortens_the_latest_title() {
    let mut book = NoteBook::default();
    book.add("short").unwrap();
    assert_eq!(chip_text(Some(&book)), "short");
    book.add("a very long first line that does not fit")
        .unwrap();
    let text = chip_text(Some(&book));
    assert!(text.ends_with('…'));
    assert!(text.chars().count() <= CHIP_TEXT_CHARS);
}
