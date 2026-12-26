//! Sticky Notes widget: notes with a title and a checklist of items, kept in
//! `%LOCALAPPDATA%\OpenTaskbar\sticky-notes.json`. The chip shows the most
//! recently changed note; its flyout lists, adds, edits and deletes notes, ticks
//! items off and reorders them by dragging.

use std::borrow::Cow;
use std::path::PathBuf;

use opentaskbar_core::i18n::{self as loc, StrTranslationExt as _};
use serde_json::{Value, json};

use super::local_store::{self, JsonDocument, JsonFile};
use opentaskbar_design;
use opentaskbar_ui::flyout::FlyoutButton;
use opentaskbar_ui::flyout::{FlyoutBlock, FlyoutSpec};

pub const WIDGET_ID: &str = "stickynotes";
const FILE_NAME: &str = "sticky-notes.json";
/// Version 1 kept each note as plain `lines`, the first being the title.
const FORMAT_VERSION: u64 = 2;
pub const MAX_NOTES: usize = 50;
pub const MAX_ITEMS: usize = 20;
/// Characters of the title the dock chip shows before an ellipsis.
const CHIP_TEXT_CHARS: usize = 22;
/// Segoe Fluent Icons `QuickNote`.
pub const NOTE_GLYPH: u16 = 0xE70B;

/// Flyout click ids.
const NEW_ID: u32 = 1;
const DONE_ID: u32 = 2;
const DELETE_ID: u32 = 3;
/// The text field; its text arrives through [`NotesPanel::commit`].
pub const INPUT_ID: u32 = 4;
const RENAME_ID: u32 = 5;
/// Note rows of the list are `NOTE_BASE + index`, newest first.
const NOTE_BASE: u32 = 100;
/// Item rows of the open note are `ITEM_BASE + index`; their tick boxes `CHECK_BASE + index`.
const ITEM_BASE: u32 = 200;
const CHECK_BASE: u32 = 300;
/// Delete buttons of the open note's item rows are `REMOVE_BASE + index`.
const REMOVE_BASE: u32 = 400;
/// Drag group of the open note's item rows.
const ITEMS_GROUP: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Trimmed and never empty.
    pub text: String,
    pub done: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: u64,
    /// Trimmed and never empty.
    pub title: String,
    pub items: Vec<Item>,
}

impl Note {
    fn done_count(&self) -> usize {
        self.items.iter().filter(|item| item.done).count()
    }
}

/// Why a note was not changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteError {
    Empty,
    TooManyNotes,
    TooManyItems,
    /// The note or item no longer exists.
    Missing,
}

/// What an edit did to the note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Changed,
    Unchanged,
    /// The title of a note without items was cleared, so the note is gone.
    NoteRemoved,
}

/// The saved notes, least recently changed first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteBook {
    notes: Vec<Note>,
}

impl NoteBook {
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// The most recently added or edited note.
    pub fn latest(&self) -> Option<&Note> {
        self.notes.last()
    }

    pub fn get(&self, id: u64) -> Option<&Note> {
        self.notes.iter().find(|note| note.id == id)
    }

    /// Adds a note titled `title`.
    pub fn add(&mut self, title: &str) -> Result<u64, NoteError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(NoteError::Empty);
        }
        if self.notes.len() >= MAX_NOTES {
            return Err(NoteError::TooManyNotes);
        }
        let id = self.notes.iter().map(|note| note.id).max().unwrap_or(0) + 1;
        self.notes.push(Note {
            id,
            title: title.to_owned(),
            items: Vec::new(),
        });
        Ok(id)
    }

    /// Applies `change` to note `id`; a changed note becomes the latest.
    fn edit(
        &mut self,
        id: u64,
        change: impl FnOnce(&mut Note) -> Result<Edit, NoteError>,
    ) -> Result<Edit, NoteError> {
        let position = self
            .notes
            .iter()
            .position(|note| note.id == id)
            .ok_or(NoteError::Missing)?;
        let edit = change(&mut self.notes[position])?;
        match edit {
            Edit::Changed => {
                let note = self.notes.remove(position);
                self.notes.push(note);
            }
            Edit::NoteRemoved => {
                self.notes.remove(position);
            }
            Edit::Unchanged => {}
        }
        Ok(edit)
    }

    /// Renames note `id`. Clearing the title removes a note without items and
    /// is ignored otherwise, so a checklist never loses its title.
    pub fn set_title(&mut self, id: u64, text: &str) -> Result<Edit, NoteError> {
        let text = text.trim();
        self.edit(id, |note| {
            Ok(if note.title == text {
                Edit::Unchanged
            } else if !text.is_empty() {
                text.clone_into(&mut note.title);
                Edit::Changed
            } else if note.items.is_empty() {
                Edit::NoteRemoved
            } else {
                Edit::Unchanged
            })
        })
    }

    /// Replaces the text of item `index` of note `id`, or adds an item when
    /// `index` is one past the last one. Empty text deletes the item.
    pub fn set_item(&mut self, id: u64, index: usize, text: &str) -> Result<Edit, NoteError> {
        let text = text.trim();
        self.edit(id, |note| {
            let count = note.items.len();
            if let Some(item) = note.items.get_mut(index) {
                if item.text == text {
                    return Ok(Edit::Unchanged);
                }
                if text.is_empty() {
                    note.items.remove(index);
                } else {
                    text.clone_into(&mut item.text);
                }
            } else if text.is_empty() || index != count {
                return Ok(Edit::Unchanged);
            } else if count >= MAX_ITEMS {
                return Err(NoteError::TooManyItems);
            } else {
                note.items.push(Item {
                    text: text.to_owned(),
                    done: false,
                });
            }
            Ok(Edit::Changed)
        })
    }

    /// Ticks item `index` of note `id` off, or back on.
    pub fn toggle_done(&mut self, id: u64, index: usize) -> Result<Edit, NoteError> {
        self.edit(id, |note| {
            let item = note.items.get_mut(index).ok_or(NoteError::Missing)?;
            item.done = !item.done;
            Ok(Edit::Changed)
        })
    }

    /// Moves item `from` of note `id` so it ends up at index `to`.
    pub fn move_item(&mut self, id: u64, from: usize, to: usize) -> Result<Edit, NoteError> {
        self.edit(id, |note| {
            if from >= note.items.len() || to >= note.items.len() {
                return Err(NoteError::Missing);
            }
            if from == to {
                return Ok(Edit::Unchanged);
            }
            let item = note.items.remove(from);
            note.items.insert(to, item);
            Ok(Edit::Changed)
        })
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.notes.len();
        self.notes.retain(|note| note.id != id);
        self.notes.len() != before
    }
}

/// A trimmed, non-empty string.
fn text_of(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// A note read from either format; `None` without an id or a title.
fn note_from_json(entry: &Value) -> Option<Note> {
    let id = entry.get("id")?.as_u64()?;
    let (title, items) = if let Some(title) = entry.get("title") {
        let items = entry
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| {
                Some(Item {
                    text: text_of(item.get("text")?)?,
                    done: item.get("done").and_then(Value::as_bool).unwrap_or(false),
                })
            })
            .collect();
        (text_of(title)?, items)
    } else {
        // Version 1: the first line was the title and the rest plain items.
        let mut lines = entry.get("lines")?.as_array()?.iter().filter_map(text_of);
        let title = lines.next()?;
        let items = lines.map(|text| Item { text, done: false }).collect();
        (title, items)
    };
    let mut items: Vec<Item> = items;
    items.truncate(MAX_ITEMS);
    Some(Note { id, title, items })
}

impl JsonDocument for NoteBook {
    fn to_json(&self) -> String {
        let notes: Vec<Value> = self
            .notes
            .iter()
            .map(|note| {
                let items: Vec<Value> = note
                    .items
                    .iter()
                    .map(|item| json!({ "text": item.text, "done": item.done }))
                    .collect();
                json!({ "id": note.id, "title": note.title, "items": items })
            })
            .collect();
        let root = json!({ "version": FORMAT_VERSION, "notes": notes });
        serde_json::to_string_pretty(&root).unwrap_or_default()
    }

    /// Reads both formats. Malformed notes and empty items are skipped; the order is kept.
    fn from_json(text: &str) -> Option<Self> {
        let root: Value = serde_json::from_str(text).ok()?;
        let mut notes: Vec<Note> = Vec::new();
        for note in root
            .get("notes")?
            .as_array()?
            .iter()
            .filter_map(note_from_json)
        {
            if notes.iter().all(|kept| kept.id != note.id) {
                notes.push(note);
            }
        }
        notes.truncate(MAX_NOTES);
        Some(Self { notes })
    }
}

/// The notes with their file.
#[derive(Debug)]
pub struct NoteService {
    file: JsonFile<NoteBook>,
}

impl Default for NoteService {
    fn default() -> Self {
        Self::with_path(local_store::data_path(FILE_NAME))
    }
}

impl NoteService {
    pub fn with_path(path: PathBuf) -> Self {
        Self {
            file: JsonFile::new(path),
        }
    }

    /// Creates an isolated in-memory sticky notes service with no disk backing.
    #[must_use]
    pub fn in_memory(book: NoteBook) -> Self {
        Self {
            file: JsonFile::in_memory(book),
        }
    }

    /// Reads the file once, so the chip can show the notes without touching disk.
    pub fn load(&mut self) {
        self.file.get();
    }

    /// The notes if they were read, for paths that must not do disk I/O.
    pub fn loaded(&self) -> Option<&NoteBook> {
        self.file.loaded()
    }

    pub fn book(&mut self) -> &NoteBook {
        self.file.get()
    }

    /// Adds and saves a note titled `title`; `false` when it was rejected or not saved.
    pub fn add(&mut self, title: &str) -> bool {
        self.change(|book| book.add(title)).is_ok()
    }

    /// Changes the notes and saves them; the change stays in memory when saving fails.
    fn change<T>(
        &mut self,
        edit: impl FnOnce(&mut NoteBook) -> Result<T, NoteError>,
    ) -> Result<T, ChangeError> {
        let result = edit(self.file.get()).map_err(ChangeError::Rejected)?;
        self.file.save().map_err(|_| ChangeError::SaveFailed)?;
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChangeError {
    Rejected(NoteError),
    SaveFailed,
}

impl ChangeError {
    /// What the flyout says about it. An empty title or a note deleted
    /// meanwhile simply changes nothing.
    fn notice(self) -> Option<PanelNotice> {
        match self {
            Self::Rejected(NoteError::TooManyNotes) => Some(PanelNotice::TooManyNotes),
            Self::Rejected(NoteError::TooManyItems) => Some(PanelNotice::TooManyItems),
            Self::Rejected(NoteError::Empty | NoteError::Missing) => None,
            Self::SaveFailed => Some(PanelNotice::SaveFailed),
        }
    }
}

/// The note under the flyout's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelNotice {
    TooManyNotes,
    TooManyItems,
    SaveFailed,
}

/// What the text field of an open note edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Title,
    NewItem,
    Item(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    List,
    /// A note is open; `note` is `None` until its title is typed.
    Edit { note: Option<u64>, field: Field },
}

/// Flyout state while it is open.
#[derive(Debug, Default)]
pub struct NotesPanel {
    view: View,
    notice: Option<PanelNotice>,
}

impl NotesPanel {
    pub fn handle_event(
        &mut self,
        event: opentaskbar_ui::flyout::LiveEvent,
        service: &mut NoteService,
    ) {
        use opentaskbar_ui::flyout::LiveEvent;
        match event {
            LiveEvent::Click(id) => self.click(id, service),
            LiveEvent::TextCommit { id: INPUT_ID, text } => self.commit(&text, service),
            LiveEvent::Reorder { group, from, to } => self.reorder(group, from, to, service),
            _ => {}
        }
    }

    pub fn click(&mut self, id: u32, service: &mut NoteService) {
        self.notice = None;
        match (id, self.view) {
            (NEW_ID, _) => {
                self.view = if service.book().notes().len() >= MAX_NOTES {
                    self.notice = Some(PanelNotice::TooManyNotes);
                    View::List
                } else {
                    View::Edit {
                        note: None,
                        field: Field::Title,
                    }
                };
            }
            (DONE_ID, _) => self.view = View::List,
            (DELETE_ID, View::Edit { note, .. }) => {
                if let Some(note) = note {
                    self.notice = service
                        .change(|book| Ok(book.remove(note)))
                        .err()
                        .and_then(ChangeError::notice);
                }
                self.view = View::List;
            }
            (RENAME_ID, View::Edit { note, field }) => {
                // A second click goes back to adding items.
                let field = if field == Field::Title {
                    Field::NewItem
                } else {
                    Field::Title
                };
                self.view = View::Edit { note, field };
            }
            (row, View::List) if row >= NOTE_BASE => {
                let notes = service.book().notes();
                let index = (row - NOTE_BASE) as usize;
                // Rows are newest first.
                if let Some(note) = notes.iter().rev().nth(index) {
                    self.view = View::Edit {
                        note: Some(note.id),
                        field: Field::NewItem,
                    };
                }
            }
            (
                row,
                View::Edit {
                    note: Some(note), ..
                },
            ) if row >= REMOVE_BASE => {
                let index = (row - REMOVE_BASE) as usize;
                self.apply(service, |book| book.set_item(note, index, ""));
                // Indexes past the removed item moved, so stop editing any of them.
                self.view = View::Edit {
                    note: Some(note),
                    field: Field::NewItem,
                };
            }
            (
                row,
                View::Edit {
                    note: Some(note), ..
                },
            ) if row >= CHECK_BASE => {
                let index = (row - CHECK_BASE) as usize;
                self.apply(service, |book| book.toggle_done(note, index));
            }
            (row, View::Edit { note, field }) if row >= ITEM_BASE => {
                let index = (row - ITEM_BASE) as usize;
                // A second click on the item being edited goes back to adding one.
                let field = if field == Field::Item(index) {
                    Field::NewItem
                } else {
                    Field::Item(index)
                };
                self.view = View::Edit { note, field };
            }
            _ => {}
        }
    }

    /// Moves a dragged item row of the open note.
    pub fn reorder(&mut self, group: u32, from: usize, to: usize, service: &mut NoteService) {
        let View::Edit {
            note: Some(note), ..
        } = self.view
        else {
            return;
        };
        if group != ITEMS_GROUP {
            return;
        }
        self.notice = None;
        self.apply(service, |book| book.move_item(note, from, to));
        // The edited index may now name another item.
        self.view = View::Edit {
            note: Some(note),
            field: Field::NewItem,
        };
    }

    /// Takes the text typed into the [`INPUT_ID`] field.
    pub fn commit(&mut self, typed: &str, service: &mut NoteService) {
        let View::Edit { note, field } = self.view else {
            return;
        };
        self.notice = None;
        let Some(note) = note else {
            if typed.trim().is_empty() {
                return;
            }
            match service.change(|book| book.add(typed)) {
                Ok(id) => {
                    self.view = View::Edit {
                        note: Some(id),
                        field: Field::NewItem,
                    }
                }
                Err(error) => self.notice = error.notice(),
            }
            return;
        };
        let edit = match field {
            Field::Title => self.apply(service, |book| book.set_title(note, typed)),
            Field::NewItem => {
                let count = service.book().get(note).map_or(0, |n| n.items.len());
                self.apply(service, |book| book.set_item(note, count, typed))
            }
            Field::Item(index) => self.apply(service, |book| book.set_item(note, index, typed)),
        };
        self.view = match edit {
            Some(Edit::NoteRemoved) => View::List,
            _ => View::Edit {
                note: Some(note),
                field: Field::NewItem,
            },
        };
    }

    /// Runs `edit`, showing what went wrong; `None` when it was not applied.
    fn apply(
        &mut self,
        service: &mut NoteService,
        edit: impl FnOnce(&mut NoteBook) -> Result<Edit, NoteError>,
    ) -> Option<Edit> {
        service
            .change(edit)
            .map_err(|error| self.notice = error.notice())
            .ok()
    }

    pub fn spec(&self, book: &NoteBook, is_dark: bool) -> FlyoutSpec {
        let pal = opentaskbar_design::active_palette(is_dark);
        let mut blocks = Vec::new();
        match self.view {
            View::List => {
                blocks.push(FlyoutBlock::HeaderBar {
                    glyph: NOTE_GLYPH,
                    glyph_color: pal.accent,
                    title: Cow::Borrowed(loc::t(loc::Key::WidgetStickyNotes)),
                    right_text: Some(count_text(book.notes().len())),
                    right_text_color: None,
                    action_id: None,
                    action_glyph: None,
                });
                blocks.push(crate::local_widgets::note_tabs(true));
                if book.notes().is_empty() {
                    blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                        loc::Key::StickyNotesEmpty,
                    ))));
                }
                for (index, note) in book.notes().iter().rev().enumerate() {
                    let open: Vec<&str> = note
                        .items
                        .iter()
                        .filter(|item| !item.done)
                        .map(|item| item.text.as_str())
                        .collect();
                    blocks.push(FlyoutBlock::GlyphActionRow {
                        id: NOTE_BASE + index as u32,
                        glyph: NOTE_GLYPH,
                        glyph_color: pal.warning,
                        title: note.title.clone(),
                        subtitle: (!open.is_empty()).then(|| open.join(" · ")),
                        badge: (!note.items.is_empty())
                            .then(|| format!("{}/{}", note.done_count(), note.items.len())),
                    });
                }
                blocks.push(FlyoutBlock::Separator);
                blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
                    NEW_ID,
                    loc::t(loc::Key::StickyNoteNew),
                    true,
                )]));
            }
            View::Edit { note, field } => {
                let note = note.and_then(|id| book.get(id));
                // The title heads the note; only the items below are a checklist.
                blocks.push(FlyoutBlock::HeroHeader {
                    glyph: NOTE_GLYPH,
                    glyph_color: pal.warning,
                    title: note.map_or_else(
                        || Cow::Borrowed(loc::t(loc::Key::StickyNoteNew)),
                        |n| Cow::Owned(n.title.clone()),
                    ),
                    subtitle: note.filter(|n| !n.items.is_empty()).map(|n| {
                        loc::t(
                            loc::Key::StickyNoteProgress
                                .args(&[&n.done_count().to_string(), &n.items.len().to_string()]),
                        )
                    }),
                    right_value: None,
                });
                let items = note.map_or(&[][..], |n| n.items.as_slice());
                for (index, item) in items.iter().enumerate() {
                    blocks.push(FlyoutBlock::CheckRow {
                        id: ITEM_BASE + index as u32,
                        check_id: CHECK_BASE + index as u32,
                        delete_id: REMOVE_BASE + index as u32,
                        group: ITEMS_GROUP,
                        text: item.text.clone(),
                        done: item.done,
                        active: field == Field::Item(index),
                    });
                }
                let (label, value) = match (note, field) {
                    (None, _) => (loc::t(loc::Key::StickyNoteTitle), String::new()),
                    (Some(note), Field::Title) => {
                        (loc::t(loc::Key::StickyNoteTitle), note.title.clone())
                    }
                    (Some(note), Field::Item(index)) if index < note.items.len() => (
                        loc::t(loc::Key::StickyNoteEditLine),
                        note.items[index].text.clone(),
                    ),
                    (Some(_), _) => (loc::t(loc::Key::StickyNoteAddLine), String::new()),
                };
                blocks.push(FlyoutBlock::TextInput {
                    id: INPUT_ID,
                    label: Cow::Borrowed(label),
                    value,
                    numeric: false,
                    password: false,
                    min: 0.0,
                    max: 0.0,
                });
                let mut buttons = vec![FlyoutButton::new(
                    DONE_ID,
                    loc::t(loc::Key::StickyNoteDone),
                    true,
                )];
                if note.is_some() {
                    buttons.push(FlyoutButton::new(
                        RENAME_ID,
                        loc::t(loc::Key::StickyNoteRename),
                        false,
                    ));
                    buttons.push(FlyoutButton::new(
                        DELETE_ID,
                        loc::t(loc::Key::StickyNoteDelete),
                        false,
                    ));
                }
                blocks.push(FlyoutBlock::ButtonBar(buttons));
            }
        }
        let notice = self.notice.map(|notice| match notice {
            PanelNotice::TooManyNotes => Cow::Owned(loc::t(
                loc::Key::StickyNotesFull.arg(&MAX_NOTES.to_string()),
            )),
            PanelNotice::TooManyItems => Cow::Owned(loc::t(
                loc::Key::StickyNoteLinesFull.arg(&MAX_ITEMS.to_string()),
            )),
            PanelNotice::SaveFailed => Cow::Borrowed(loc::t(loc::Key::StickyNotesSaveFailed)),
        });
        blocks.extend(notice.map(FlyoutBlock::Note));
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(""),
            subtitle: None,
            width_dips: 360.0,
            blocks,
        }
    }
}

/// "No notes", "1 note" or "{n} notes".
pub fn count_text(count: usize) -> String {
    if count == 0 {
        return loc::t(loc::Key::StickyNotesNone).to_owned();
    }
    loc::t("StickyNoteCount".count(count as i64))
}

/// The chip's first line: the latest note's title, shortened.
pub fn chip_text(book: Option<&NoteBook>) -> String {
    let Some(title) = book.and_then(NoteBook::latest).map(|note| &note.title) else {
        return loc::t(loc::Key::WidgetStickyNotes).to_owned();
    };
    if opentaskbar_core::text::grapheme_count(title) <= CHIP_TEXT_CHARS {
        return title.clone();
    }
    let short = opentaskbar_core::text::truncate_graphemes(title, CHIP_TEXT_CHARS - 1);
    format!("{}…", short.trim_end())
}

#[cfg(test)]
mod tests;
