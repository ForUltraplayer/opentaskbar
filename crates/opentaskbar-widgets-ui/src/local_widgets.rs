use std::borrow::Cow;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use opentaskbar_core::i18n::{self as loc, StrTranslationExt as _};
use opentaskbar_core::local_widget_data::{
    ClipboardEntryContent, ClipboardHistoryEntry, DataFileStamp, LocalWidgetData, QuickNote,
    QuickNoteDraft, TodoTask, load_with_stamp, update_from,
};

use opentaskbar_ui::flyout::{BarTone, ClipboardItemKind, FlyoutBlock, FlyoutButton, FlyoutSpec};

pub const NOTE_NEW_ID: u32 = 1;
pub const NOTE_TITLE_ID: u32 = 2;
pub const NOTE_BODY_ID: u32 = 3;
pub const TEXT_NOTES_TAB: u32 = 501;
pub const CHECKLIST_TAB: u32 = 502;

pub fn note_tabs(checklist: bool) -> FlyoutBlock {
    FlyoutBlock::SegmentedTabs {
        items: vec![
            (
                TEXT_NOTES_TAB,
                loc::t(loc::Key::ClipboardText).to_owned(),
                !checklist,
            ),
            (
                CHECKLIST_TAB,
                loc::t(loc::Key::WidgetViewList).to_owned(),
                checklist,
            ),
        ],
        disabled: false,
    }
}
pub const NOTE_SAVE_ID: u32 = 4;
pub const NOTE_PIN_ID: u32 = 5;
pub const NOTE_DELETE_ID: u32 = 6;
pub const NOTE_CONFIRM_DELETE_ID: u32 = 7;
pub const NOTE_CANCEL_DELETE_ID: u32 = 8;
pub const NOTE_RETRY_ID: u32 = 9;
pub const NOTE_DISCARD_ID: u32 = 10;
pub const NOTE_CONFIRM_DISCARD_ID: u32 = 11;
pub const NOTE_CANCEL_DISCARD_ID: u32 = 12;
pub const NOTE_ROW_BASE: u32 = 100;
pub const NOTE_PIN_ROW_BASE: u32 = 300;
pub const TASK_ADD_ID: u32 = 1;
pub const TASK_COMPLETE_ID: u32 = 2;
pub const TASK_DELETE_ID: u32 = 3;
pub const TASK_CONFIRM_DELETE_ID: u32 = 4;
pub const TASK_CANCEL_DELETE_ID: u32 = 5;
pub const TASK_RETRY_ID: u32 = 6;
pub const TASK_ADD_BTN_ID: u32 = 7;
pub const TASK_TOGGLE_COMPLETED_ID: u32 = 8;
pub const TASK_ROW_BASE: u32 = 1_000;
pub const TASK_DELETE_ROW_BASE: u32 = 2_000;
pub const FILE_DROP_ZONE_ID: u32 = 1;
pub const FILE_DROP_CLEAR_ID: u32 = 2;
pub const FILE_DROP_CONFIRM_CLEAR_ID: u32 = 3;
pub const FILE_DROP_CANCEL_CLEAR_ID: u32 = 4;
pub const FILE_DROP_OPEN_FOLDER_ID: u32 = 5;
pub const FILE_DROP_RETRY_ID: u32 = 6;
pub const FILE_DROP_ROW_BASE: u32 = 3_000;
pub const FILE_DROP_REMOVE_BASE: u32 = 4_000;
pub const CLIPBOARD_ENABLE_ID: u32 = 1;
pub const CLIPBOARD_CLEAR_ID: u32 = 2;
pub const CLIPBOARD_CONFIRM_CLEAR_ID: u32 = 3;
pub const CLIPBOARD_CANCEL_CLEAR_ID: u32 = 4;
pub const CLIPBOARD_SEARCH_ID: u32 = 5;
pub const CLIPBOARD_RETRY_ID: u32 = 6;
pub const CLIPBOARD_ENLARGED_COPY_ID: u32 = 7;
pub const CLIPBOARD_ENLARGED_CLOSE_ID: u32 = 8;
pub const CLIPBOARD_TAB_TEXT_ID: u32 = 9;
pub const CLIPBOARD_TAB_MEDIA_ID: u32 = 10;
pub const CLIPBOARD_COPY_BASE: u32 = 1_000;
pub const CLIPBOARD_PIN_BASE: u32 = 2_000;
pub const CLIPBOARD_DELETE_BASE: u32 = 3_000;
pub const CLIPBOARD_IMAGE_COPY_BASE: u32 = 4_000;
pub const CLIPBOARD_IMAGE_DELETE_BASE: u32 = 5_000;
pub const CLIPBOARD_OPEN_BASE: u32 = 6_000;
pub const CLIPBOARD_ACTION_STRIDE: u32 = 1_000;

#[derive(Default)]
enum StoreState {
    #[default]
    NotLoaded,
    // Boxed so the enum stays small next to the unit variants (clippy::large_enum_variant);
    // the store holds exactly one of these for the process lifetime.
    Ready {
        data: Box<LocalWidgetData>,
        stamp: Option<DataFileStamp>,
    },
    Failed,
}

pub struct LocalWidgetStore {
    /// `None` denotes an isolated in-memory store (fail-closed: no disk reads/writes).
    path: Option<PathBuf>,
    state: StoreState,
}

impl Default for LocalWidgetStore {
    fn default() -> Self {
        Self::at(opentaskbar_core::paths::local_widget_data_path())
    }
}

impl LocalWidgetStore {
    fn at(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            state: StoreState::NotLoaded,
        }
    }

    /// Creates an isolated in-memory store with no backing file path.
    /// Reads never hit disk and mutations apply strictly in memory for the
    /// lifetime of the preview session.
    #[must_use]
    pub fn in_memory(data: LocalWidgetData) -> Self {
        Self {
            path: None,
            state: StoreState::Ready {
                data: Box::new(data),
                stamp: None,
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn from_path_for_test(path: PathBuf) -> Self {
        Self::at(path)
    }

    pub fn ensure_loaded(&mut self) {
        if let Some(outcome) = self.prepare_load() {
            self.publish_load(outcome);
        }
    }

    /// Whether [`Self::ensure_loaded`] would read the file, so a caller
    /// holding the mutex can decide and then drop it before the read.
    pub fn needs_load(&self) -> bool {
        self.path.is_some() && matches!(self.state, StoreState::NotLoaded)
    }

    /// The file this store loads from (`None` for isolated in-memory stores);
    /// pair with [`Self::needs_load`] and [`Self::publish_load`] to read outside the mutex.
    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    /// Reads the store from disk when it has not been loaded yet.
    ///
    /// The dock keeps this store behind one mutex; returning the parsed
    /// outcome lets the caller publish it under that mutex
    /// ([`Self::publish_load`]) instead of holding it across the file read.
    pub fn prepare_load(&self) -> Option<io::Result<(LocalWidgetData, Option<DataFileStamp>)>> {
        let path = self.path.as_deref()?;
        if !matches!(self.state, StoreState::NotLoaded) {
            return None;
        }
        Some(load_with_stamp(path))
    }

    /// Publishes a [`Self::prepare_load`] outcome if no writer loaded the
    /// store while the read ran: a newer state always wins.
    pub fn publish_load(&mut self, outcome: io::Result<(LocalWidgetData, Option<DataFileStamp>)>) {
        if !matches!(self.state, StoreState::NotLoaded) {
            return;
        }
        match outcome {
            Ok((data, stamp)) => {
                self.state = StoreState::Ready {
                    data: Box::new(data),
                    stamp,
                };
            }
            Err(error) => {
                log_store_failure("load", &error);
                self.state = StoreState::Failed;
            }
        }
    }

    pub fn retry(&mut self) {
        self.state = StoreState::NotLoaded;
        self.ensure_loaded();
    }

    pub fn unload(&mut self) {
        self.state = StoreState::NotLoaded;
    }

    pub fn data(&self) -> Option<&LocalWidgetData> {
        match &self.state {
            StoreState::Ready { data, .. } => Some(data.as_ref()),
            StoreState::NotLoaded | StoreState::Failed => None,
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self.state, StoreState::Failed)
    }

    pub fn transact<T>(
        &mut self,
        update: impl FnOnce(&mut LocalWidgetData) -> io::Result<T>,
    ) -> io::Result<T> {
        let Self { path, state } = self;
        let Some(path) = path.as_deref() else {
            // Isolated preview: allow safe ephemeral edits strictly in memory
            // without touching disk or cross-process locks.
            return match state {
                StoreState::Ready { data, .. } => update(data.as_mut()),
                StoreState::NotLoaded => {
                    let mut data = LocalWidgetData::default();
                    let result = update(&mut data);
                    if result.is_ok() {
                        *state = StoreState::Ready {
                            data: Box::new(data),
                            stamp: None,
                        };
                    }
                    result
                }
                StoreState::Failed => Err(io::Error::other("local widget data is unavailable")),
            };
        };
        // Load-modify-save under the core cross-process write lock
        // (`update_from`): a snapshot held in memory must never overwrite a
        // record another window persisted after it was loaded. The edit is
        // applied to the cached snapshot, which is only published as-is after
        // the write succeeded; a failed edit or save restores it from disk.
        let edit_failed = std::cell::Cell::new(false);
        let outcome = match state {
            StoreState::Failed => return Err(io::Error::other("local widget data is unavailable")),
            StoreState::Ready { data, stamp } => update_from(path, data.as_mut(), stamp, |data| {
                update(data).inspect_err(|_| edit_failed.set(true))
            }),
            StoreState::NotLoaded => {
                let mut data = LocalWidgetData::default();
                let mut stamp = None;
                let outcome = update_from(path, &mut data, &mut stamp, |data| {
                    update(data).inspect_err(|_| edit_failed.set(true))
                });
                if outcome.is_ok() {
                    *state = StoreState::Ready {
                        data: Box::new(data),
                        stamp,
                    };
                }
                outcome
            }
        };
        if let Err(error) = &outcome
            && !edit_failed.get()
        {
            log_store_failure("save", error);
        }
        outcome
    }
}

#[derive(Default)]
pub struct QuickNotesView {
    pub selected_id: Option<u64>,
    pub creating: bool,
    pub title: String,
    pub body: String,
    pub editor_text: String,
    pub dirty: bool,
    pub confirm_delete_id: Option<u64>,
    pub confirm_discard: bool,
    pub message_key: Option<&'static str>,
}

/// Joins persisted `(title, body)` into one unified note editor string losslessly.
#[must_use]
pub fn join_note_text(title: &str, body: &str) -> String {
    if body.is_empty() {
        title.to_owned()
    } else if title.is_empty() {
        body.to_owned()
    } else {
        format!("{title}\n{body}")
    }
}

/// Splits unified note text into persisted `(title, body)` (first line = title, remainder = body).
#[must_use]
pub fn split_note_text(text: &str) -> (String, String) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return (String::new(), String::new());
    }
    let (first, rest) = trimmed.split_once('\n').unwrap_or((trimmed, ""));
    let title: String = first
        .trim()
        .chars()
        .take(opentaskbar_core::local_widget_data::MAX_TITLE_CHARS)
        .collect();
    (title, rest.to_owned())
}

impl QuickNotesView {
    pub fn set_editor_text(&mut self, text: String, saved_text: Option<&str>) {
        self.editor_text = text;
        let (title, body) = split_note_text(&self.editor_text);
        self.title = title;
        self.body = body;
        self.dirty = saved_text.map_or(!self.editor_text.trim().is_empty(), |saved| {
            self.editor_text != saved
        });
        self.message_key = None;
    }
}

/// Debounces persistence of the Quick Note draft while the user types.
///
/// The live flyout ticks once a second; persisting on every tick rewrites the
/// whole widget data file (read-modify-write plus fsync) even when the text has
/// not changed since the previous tick. A tick now saves only when the text has
/// been idle for [`Self::IDLE`], and at least every [`Self::MAX_DELAY`] during
/// continuous typing. Closing the flyout or committing the editor forces a save,
/// so the worst-case loss stays bounded by one tick (a crash while typing).
#[derive(Debug, Default)]
pub struct NoteDraftSave {
    dirty_since: Option<Instant>,
    last_change: Option<Instant>,
}

impl NoteDraftSave {
    pub const IDLE: Duration = Duration::from_millis(500);
    /// Upper bound between saves while typing never pauses. Kept small: a
    /// crash can lose at most this much text (the old per-tick save lost 1 s),
    /// while a normal close flushes the draft and loses nothing.
    pub const MAX_DELAY: Duration = Duration::from_secs(2);

    /// Records an editor change that has not been persisted yet.
    pub fn mark_dirty(&mut self, now: Instant) {
        self.dirty_since.get_or_insert(now);
        self.last_change = Some(now);
    }

    /// Whether a tick at `now` should persist the pending draft.
    #[must_use]
    pub fn due(&self, now: Instant) -> bool {
        let Some(since) = self.dirty_since else {
            return false;
        };
        now.duration_since(since) >= Self::MAX_DELAY
            || self
                .last_change
                .is_some_and(|change| now.duration_since(change) >= Self::IDLE)
    }

    /// Marks the pending draft as persisted (or confirmed already saved).
    pub fn saved(&mut self) {
        self.dirty_since = None;
        self.last_change = None;
    }
}

#[derive(Default)]
pub struct TodoView {
    pub selected_id: Option<u64>,
    pub confirm_delete_id: Option<u64>,
    pub draft_text: String,
    pub show_completed: bool,
    pub message_key: Option<&'static str>,
}

#[derive(Default)]
pub struct FileDropView {
    pub confirm_clear: bool,
    pub message: Option<String>,
}

type DecodedThumbInbox = std::sync::Arc<
    std::sync::Mutex<Vec<(u64, Option<crate::clipboard_cache::ClipboardThumbnail>)>>,
>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipboardTab {
    #[default]
    Text,
    Media,
}

#[derive(Default)]
pub struct ClipboardHistoryView {
    pub search: String,
    pub active_tab: ClipboardTab,
    pub confirm_clear: bool,
    pub message_key: Option<&'static str>,
    /// Currently expanded image entry id when the user clicks a thumbnail in the strip.
    pub enlarged_image_id: Option<u64>,
    /// Temporary row feedback with the entry ID and copy result.
    pub copy_feedback: Option<(u64, bool)>,
    /// Bounded per-flyout-session RAM-limited thumbnail cache; dropped on flyout close
    /// and cleared immediately on delete/clear/disable.
    thumb_cache: std::cell::RefCell<crate::clipboard_cache::ClipboardThumbnailCache>,
    /// When set, cache misses are decoded on the shared worker pool instead of
    /// blocking the UI thread during flyout spec construction.
    async_notify: Option<opentaskbar_ui::flyout::LiveUpdateHandle>,
    pending_decodes: std::cell::RefCell<std::collections::HashSet<u64>>,
    failed_decodes: std::cell::RefCell<std::collections::HashSet<u64>>,
    decoded_inbox: DecodedThumbInbox,
}

impl ClipboardHistoryView {
    pub fn enable_async_thumbnails(&mut self, handle: opentaskbar_ui::flyout::LiveUpdateHandle) {
        self.async_notify = Some(handle);
    }

    pub fn evict_cached_image(&self, entry_id: u64) {
        self.thumb_cache.borrow_mut().remove(entry_id);
        self.pending_decodes.borrow_mut().remove(&entry_id);
        self.failed_decodes.borrow_mut().remove(&entry_id);
    }

    pub fn clear_cache(&self) {
        self.thumb_cache.borrow_mut().clear();
        self.pending_decodes.borrow_mut().clear();
        self.failed_decodes.borrow_mut().clear();
        if let Ok(mut inbox) = self.decoded_inbox.lock() {
            inbox.clear();
        }
    }

    fn drain_decoded_thumbnails(&self) {
        let Ok(mut inbox) = self.decoded_inbox.lock() else {
            return;
        };
        if inbox.is_empty() {
            return;
        }
        let batch = std::mem::take(&mut *inbox);
        drop(inbox);
        let mut cache = self.thumb_cache.borrow_mut();
        let mut pending = self.pending_decodes.borrow_mut();
        let mut failed = self.failed_decodes.borrow_mut();
        for (entry_id, decoded) in batch {
            pending.remove(&entry_id);
            match decoded {
                Some(thumb) => {
                    failed.remove(&entry_id);
                    cache.insert(entry_id, thumb);
                }
                None => {
                    failed.insert(entry_id);
                }
            }
        }
    }

    #[must_use]
    pub fn cached_image_bytes(&self) -> usize {
        self.thumb_cache.borrow().total_bytes()
    }

    #[must_use]
    pub fn cached_image_count(&self) -> usize {
        self.thumb_cache.borrow().len()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileDropAddSummary {
    pub added: usize,
    pub duplicates: usize,
    pub limit_reached: bool,
}

pub fn quick_notes_spec(
    store: &LocalWidgetStore,
    view: &QuickNotesView,
    is_dark: bool,
) -> FlyoutSpec {
    if store.failed() {
        return failed_store_spec("WidgetQuickNotes", NOTE_RETRY_ID);
    }
    let data = store.data();
    let notes = data.map(ordered_notes).unwrap_or_default();
    let accent = crate::flyout_detail::gallery_tones(is_dark).accent;
    let selected_idx = view
        .selected_id
        .and_then(|id| notes.iter().position(|note| note.id == id));
    let selected = selected_idx.map(|i| notes[i]);
    let saved_text = selected.map(|note| join_note_text(&note.title, &note.body));
    let editor_val = if !view.editor_text.is_empty() || view.creating || view.dirty {
        view.editor_text.clone()
    } else {
        saved_text.clone().unwrap_or_default()
    };
    let save_disabled =
        editor_val.trim().is_empty() || saved_text.as_deref() == Some(editor_val.as_str());
    let index_label = match selected_idx {
        Some(idx) => loc::t(
            loc::Key::QuickNotesIndex.args(&[&(idx + 1).to_string(), &notes.len().to_string()]),
        ),
        None => loc::t(loc::Key::QuickNotesNew).to_owned(),
    };

    let mut blocks = vec![
        FlyoutBlock::HeaderBar {
            glyph: 0xE70F,
            glyph_color: accent,
            title: Cow::Borrowed(loc::t(loc::Key::WidgetQuickNotes)),
            right_text: None,
            right_text_color: None,
            action_id: Some(NOTE_NEW_ID),
            action_glyph: Some(0xE710),
        },
        note_tabs(false),
        FlyoutBlock::NotePaperEditor {
            id: NOTE_BODY_ID,
            value: editor_val,
            placeholder: loc::t(loc::Key::QuickNotesBody).to_owned(),
            max_chars: opentaskbar_core::local_widget_data::MAX_NOTE_BODY_CHARS,
            index_label,
            save_id: NOTE_SAVE_ID,
            save_label: loc::t(loc::Key::AiUsageApiKeySave).to_owned(),
            save_disabled,
            accent,
        },
    ];

    if view.confirm_discard {
        blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
            loc::Key::QuickNotesDiscardConfirm,
        ))));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(
                NOTE_CONFIRM_DISCARD_ID,
                loc::t(loc::Key::QuickNotesDiscard),
                true,
            )
            .with_accent(accent),
            FlyoutButton::new(NOTE_CANCEL_DISCARD_ID, loc::t(loc::Key::Cancel), false),
        ]));
    } else if let Some(delete_id) = view.confirm_delete_id
        && let Some(note) = notes.iter().find(|note| note.id == delete_id)
    {
        blocks.push(FlyoutBlock::Note(Cow::Owned(loc::t(
            loc::Key::QuickNotesDeleteConfirm.arg(&note.title),
        ))));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(
                NOTE_CONFIRM_DELETE_ID,
                loc::t(loc::Key::ThemePackDelete),
                true,
            )
            .with_accent(accent),
            FlyoutButton::new(NOTE_CANCEL_DELETE_ID, loc::t(loc::Key::Cancel), false),
        ]));
    }
    if let Some(key) = view.message_key {
        blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(key))));
    }

    if notes.is_empty() {
        blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
            loc::Key::QuickNotesEmpty,
        ))));
    } else {
        for (index, note) in notes.iter().enumerate() {
            blocks.push(FlyoutBlock::NoteListRow {
                id: NOTE_ROW_BASE + index as u32,
                pin_id: NOTE_PIN_ROW_BASE + index as u32,
                title: note.title.clone(),
                pinned: note.pinned,
                active: Some(note.id) == view.selected_id,
            });
        }
    }

    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 360.0,
        blocks,
    }
}

impl TodoView {
    pub fn submit(&mut self, store: &mut LocalWidgetStore) {
        match store.transact(|data| data.add_task(self.draft_text.clone(), current_unix_millis())) {
            Ok(task_id) => {
                self.selected_id = Some(task_id);
                self.draft_text.clear();
                self.message_key = None;
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                self.message_key = Some("DeveloperInvalidInput");
            }
            Err(_) => self.message_key = Some("LocalWidgetDataSaveError"),
        }
    }
}

pub fn todo_spec(store: &LocalWidgetStore, view: &TodoView, is_dark: bool) -> FlyoutSpec {
    if store.failed() {
        return failed_store_spec("WidgetTodo", TASK_RETRY_ID);
    }
    let tasks = store.data().map(ordered_tasks).unwrap_or_default();
    let total = tasks.len();
    let completed = tasks.iter().filter(|task| task.completed).count();
    let ratio = if total == 0 {
        0.0
    } else {
        completed as f32 / total as f32
    };
    let accent = crate::flyout_detail::gallery_tones(is_dark).accent;

    let mut blocks = vec![
        FlyoutBlock::HeaderBar {
            glyph: 0xE9D5,
            glyph_color: accent,
            title: Cow::Borrowed(loc::t(loc::Key::WidgetTodo)),
            right_text: Some(format!("{completed} / {total}")),
            right_text_color: Some(accent),
            action_id: None,
            action_glyph: None,
        },
        FlyoutBlock::ProgressBar {
            label: String::new(),
            value_text: String::new(),
            ratio,
            tone: BarTone::Level,
        },
        FlyoutBlock::Spacer(8.0),
        FlyoutBlock::InlineAddRow {
            input_id: TASK_ADD_ID,
            placeholder: loc::t(loc::Key::TodoAddPlaceholder).to_owned(),
            value: view.draft_text.clone(),
            button_id: TASK_ADD_BTN_ID,
            button_label: String::new(),
            button_glyph: Some(0xE710),
            accent: Some(accent),
        },
    ];

    if tasks.is_empty() {
        blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
            loc::Key::TodoEmpty,
        ))));
    } else {
        for (index, task) in tasks.iter().enumerate() {
            if !task.completed {
                blocks.push(FlyoutBlock::TaskRow {
                    check_id: TASK_ROW_BASE + index as u32,
                    delete_id: TASK_DELETE_ROW_BASE + index as u32,
                    text: task.title.clone(),
                    completed: false,
                });
            }
        }
        if completed > 0 {
            blocks.push(FlyoutBlock::Spacer(14.0));
            blocks.push(FlyoutBlock::DisclosureHeader {
                id: TASK_TOGGLE_COMPLETED_ID,
                label: loc::t(loc::Key::TodoCompletedCount.arg(&completed.to_string())),
                expanded: view.show_completed,
            });
            if view.show_completed {
                for (index, task) in tasks.iter().enumerate() {
                    if task.completed {
                        blocks.push(FlyoutBlock::TaskRow {
                            check_id: TASK_ROW_BASE + index as u32,
                            delete_id: TASK_DELETE_ROW_BASE + index as u32,
                            text: task.title.clone(),
                            completed: true,
                        });
                    }
                }
            }
        }
    }
    if let Some(key) = view.message_key {
        blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(key))));
    }
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 360.0,
        blocks,
    }
}

pub fn file_drop_spec(store: &LocalWidgetStore, view: &FileDropView, is_dark: bool) -> FlyoutSpec {
    file_drop_spec_with_sizes(store, view, &[], is_dark)
}

/// Preview-safe File Drop flyout builder that attaches pre-formatted synthetic size
/// labels keyed by file name (`("dashboard-ui.png", "PNG · 2.4 MB")`) without probing
/// host files on disk, so sorting order can never swap metadata between rows.
#[must_use]
pub fn file_drop_spec_with_sizes(
    store: &LocalWidgetStore,
    view: &FileDropView,
    size_labels: &[(&str, &str)],
    is_dark: bool,
) -> FlyoutSpec {
    if store.failed() {
        return failed_store_spec("WidgetFileDrop", FILE_DROP_RETRY_ID);
    }
    let data = store.data();
    let entries = data.map(ordered_file_drop_entries).unwrap_or_default();
    let blue = opentaskbar_design::active_palette(is_dark).widget_blue;
    let mut blocks = vec![
        FlyoutBlock::PanelHeader {
            glyph: 0xE8B7,
            glyph_color: blue,
            title: Cow::Borrowed(loc::t(loc::Key::WidgetFileDrop)),
            subtitle: None,
            action_id: None,
            action_glyph: None,
            action_active: false,
        },
        FlyoutBlock::DropZone {
            id: FILE_DROP_ZONE_ID,
            label: loc::t(loc::Key::FileDropDropOrChoose).to_owned(),
        },
    ];
    if !entries.is_empty() {
        blocks.push(FlyoutBlock::Spacer(16.0));
        let remove_label = loc::t(loc::Key::FileDropRemove);
        for (index, entry) in entries.iter().enumerate() {
            let title = file_drop_display_name(&entry.path);
            let size_label = size_labels
                .iter()
                .find(|(name, _)| *name == title)
                .map(|(_, label)| (*label).to_owned());
            blocks.push(FlyoutBlock::FileReferenceRow {
                entry: (**entry).clone(),
                id: FILE_DROP_ROW_BASE + index as u32,
                remove_id: FILE_DROP_REMOVE_BASE + index as u32,
                title,
                size_label,
                remove_label: Some(remove_label.to_owned()),
            });
        }
    }
    if let Some(message) = &view.message {
        blocks.push(FlyoutBlock::Note(Cow::Owned(message.clone())));
    }
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks,
    }
}

fn parse_hex_color(raw: &str) -> Option<(u8, u8, u8)> {
    let hex = raw.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 | 4 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
            Some((r * 17, g * 17, b * 17))
        }
        6 | 8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b))
        }
        _ => None,
    }
}

fn parse_rgb_color(raw: &str) -> Option<(u8, u8, u8)> {
    let lower = raw.to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner
        .split([',', '/', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let r: u8 = parts[0].parse().ok()?;
    let g: u8 = parts[1].parse().ok()?;
    let b: u8 = parts[2].parse().ok()?;
    Some((r, g, b))
}

fn parse_hsl_color(raw: &str) -> Option<(u8, u8, u8)> {
    let lower = raw.to_ascii_lowercase();
    let inner = lower
        .strip_prefix("hsl(")
        .or_else(|| lower.strip_prefix("hsla("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner
        .split([',', '/', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let h: f32 = parts[0].trim_end_matches("deg").parse().ok()?;
    let s: f32 = parts[1].strip_suffix('%')?.parse().ok()?;
    let l: f32 = parts[2].strip_suffix('%')?.parse().ok()?;
    if !h.is_finite() || !(0.0..=100.0).contains(&s) || !(0.0..=100.0).contains(&l) {
        return None;
    }
    let h = h.rem_euclid(360.0);
    let s = s / 100.0;
    let l = l / 100.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c * 0.5;
    let (r1, g1, b1) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Some((
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ))
}

fn extract_link_domain(raw: &str) -> Option<String> {
    if raw.contains(char::is_whitespace) {
        return None;
    }
    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))?;
    let host_port = rest.split(['/', '?', '#']).next()?;
    let host = host_port.split('@').next_back()?.split(':').next()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    (!host.is_empty() && host.contains('.')).then(|| host.to_owned())
}

fn file_path_glyph(path: &str) -> u16 {
    if path.ends_with('\\') || path.ends_with('/') {
        return 0xE8B7;
    }
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico") => 0xE91B,
        Some(
            "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "json" | "toml" | "yaml" | "yml" | "html"
            | "css" | "c" | "cpp" | "h" | "cs" | "go" | "java" | "sh" | "ps1" | "sql",
        ) => 0xE943,
        Some("mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac") => 0xE8D6,
        Some("mp4" | "mkv" | "mov" | "avi" | "webm") => 0xE714,
        Some("zip" | "7z" | "rar" | "tar" | "gz") => 0xF012,
        None => 0xE8B7,
        _ => 0xE8A5,
    }
}

fn parse_file_path(raw: &str) -> Option<(String, String, u16)> {
    if raw.contains('\n') || raw.contains('\r') || raw.len() > 260 {
        return None;
    }
    let trimmed = raw.trim().trim_matches('"');
    let bytes = trimmed.as_bytes();
    let is_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    let is_unc = trimmed.starts_with(r"\\") && trimmed.len() > 4 && trimmed[2..].contains('\\');
    if !is_drive && !is_unc {
        return None;
    }
    let p = std::path::Path::new(trimmed);
    let filename = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| trimmed.to_owned());
    let directory = p
        .parent()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some((filename, directory, file_path_glyph(trimmed)))
}

fn looks_like_code(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    const CLI_PREFIXES: &[&str] = &[
        "cargo ",
        "git ",
        "npm ",
        "pnpm ",
        "yarn ",
        "npx ",
        "docker ",
        "kubectl ",
        "rustc ",
        "rustup ",
        "python ",
        "pytest ",
        "pip ",
        "curl ",
        "pwsh ",
        "powershell ",
        "dotnet ",
        "cmake ",
        "make ",
        "ssh ",
    ];
    if CLI_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    const CODE_PREFIXES: &[&str] = &[
        "fn ",
        "pub fn ",
        "pub(crate) fn ",
        "struct ",
        "pub struct ",
        "enum ",
        "impl ",
        "let ",
        "const ",
        "import ",
        "export ",
        "function ",
        "async function ",
        "class ",
        "def ",
        "select ",
        "from ",
        "use ",
    ];
    if CODE_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    if (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
        || (trimmed.starts_with('<') && trimmed.ends_with('>') && trimmed.contains("</"))
    {
        return true;
    }
    if trimmed.contains("=>")
        || trimmed.contains("::")
        || trimmed.contains("();")
        || trimmed.contains(" != ")
        || trimmed.contains(" == ")
    {
        return true;
    }
    trimmed.lines().count() >= 2
        && trimmed
            .lines()
            .any(|line| line.starts_with("  ") || line.starts_with('\t'))
        && trimmed.contains(['{', '}', ';', '='])
}

/// Classifies a clipboard text entry for content-type rendering (color swatch,
/// link domain, file path, monospace code snippet, or plain text).
#[must_use]
pub fn classify_clipboard_text(text: &str) -> ClipboardItemKind {
    let trimmed = text.trim();
    if let Some((r, g, b)) = parse_hex_color(trimmed)
        .or_else(|| parse_rgb_color(trimmed))
        .or_else(|| parse_hsl_color(trimmed))
    {
        return ClipboardItemKind::Color { r, g, b };
    }
    if let Some(domain) = extract_link_domain(trimmed) {
        return ClipboardItemKind::Link { domain };
    }
    if let Some((filename, directory, glyph)) = parse_file_path(trimmed) {
        return ClipboardItemKind::FilePath {
            filename,
            directory,
            glyph,
        };
    }
    if looks_like_code(trimmed) {
        return ClipboardItemKind::Code;
    }
    ClipboardItemKind::Text
}

fn clean_source_app_label(source_app: Option<&str>) -> String {
    let Some(raw) = source_app.map(str::trim).filter(|s| !s.is_empty()) else {
        return loc::t(loc::Key::ClipboardUnknownSource).to_owned();
    };
    let name = raw.rsplit(['\\', '/']).next().unwrap_or(raw);
    name.strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".EXE"))
        .unwrap_or(name)
        .to_owned()
}

pub fn clipboard_history_spec(
    store: &LocalWidgetStore,
    view: &ClipboardHistoryView,
    collection_enabled: bool,
    is_dark: bool,
) -> FlyoutSpec {
    if store.failed() {
        view.clear_cache();
        return failed_store_spec("WidgetClipboard", CLIPBOARD_RETRY_ID);
    }
    let blue = opentaskbar_design::active_palette(is_dark).widget_blue;
    let entries = store
        .data()
        .map(ordered_clipboard_entries)
        .unwrap_or_default();
    let count = entries.len();
    let count_label = localized_clipboard_count(count);
    let mut blocks = Vec::new();
    if !collection_enabled {
        view.clear_cache();
        blocks.push(FlyoutBlock::Paragraph(Cow::Borrowed(loc::t(
            loc::Key::ClipboardConsentQuestion,
        ))));
        blocks.push(FlyoutBlock::Paragraph(Cow::Borrowed(loc::t(
            loc::Key::ClipboardConsentBody,
        ))));
        blocks.push(FlyoutBlock::Paragraph(Cow::Borrowed(loc::t(
            "ClipboardProtectedFormatsNotice",
        ))));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(
                CLIPBOARD_CANCEL_CLEAR_ID,
                loc::t(loc::Key::ClipboardKeepOff),
                false,
            ),
            FlyoutButton::new(
                CLIPBOARD_ENABLE_ID,
                loc::t(loc::Key::ClipboardEnableHistory),
                true,
            ),
        ]));
        return FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed(loc::t(loc::Key::WidgetClipboard)),
            subtitle: Some(count_label),
            width_dips: 308.0,
            blocks,
        };
    }
    blocks.push(FlyoutBlock::PanelHeader {
        glyph: 0xE77F,
        glyph_color: blue,
        title: Cow::Borrowed(loc::t(loc::Key::WidgetClipboard)),
        subtitle: None,
        action_id: (!entries.is_empty()).then_some(CLIPBOARD_CLEAR_ID),
        action_glyph: (!entries.is_empty()).then_some(0xE74D),
        action_active: view.confirm_clear,
    });
    if view.confirm_clear {
        blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
            loc::Key::ClipboardClearConfirm,
        ))));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(
                CLIPBOARD_CONFIRM_CLEAR_ID,
                loc::t(loc::Key::ClipboardClear),
                true,
            )
            .with_glyph(0xE74D),
            FlyoutButton::new(CLIPBOARD_CANCEL_CLEAR_ID, loc::t(loc::Key::Cancel), false)
                .with_glyph(0xE711),
        ]));
    } else {
        blocks.push(FlyoutBlock::SegmentedTabs {
            items: vec![
                (
                    CLIPBOARD_TAB_TEXT_ID,
                    loc::t(loc::Key::ClipboardText).to_owned(),
                    view.active_tab == ClipboardTab::Text,
                ),
                (
                    CLIPBOARD_TAB_MEDIA_ID,
                    loc::t(loc::Key::ClipboardImage).to_owned(),
                    view.active_tab == ClipboardTab::Media,
                ),
            ],
            disabled: false,
        });
        blocks.push(FlyoutBlock::TextInput {
            id: CLIPBOARD_SEARCH_ID,
            label: Cow::Owned(format!(
                "\u{E721}{}",
                loc::t(loc::Key::DropdownSearchPlaceholder)
            )),
            value: view.search.clone(),
            numeric: false,
            password: false,
            min: 0.0,
            max: 0.0,
        });
        let has_entries = !entries.is_empty();
        let mut live_image_ids = std::collections::HashSet::new();
        let mut image_entries = Vec::new();
        let mut text_entries = Vec::new();
        for entry in entries {
            if matches!(entry.content, ClipboardEntryContent::PngBase64(_)) {
                live_image_ids.insert(entry.id);
            }
            if !clipboard_entry_matches(entry, &view.search) {
                continue;
            }
            match &entry.content {
                ClipboardEntryContent::PngBase64(b64) => image_entries.push((entry, b64.as_str())),
                ClipboardEntryContent::Text(_) => text_entries.push(entry),
            }
        }
        view.drain_decoded_thumbnails();
        view.thumb_cache.borrow_mut().retain_ids(&live_image_ids);
        view.pending_decodes
            .borrow_mut()
            .retain(|id| live_image_ids.contains(id));
        view.failed_decodes
            .borrow_mut()
            .retain(|id| live_image_ids.contains(id));

        let show_media = view.active_tab == ClipboardTab::Media;
        let show_text = view.active_tab == ClipboardTab::Text;
        let active_empty =
            (show_text && text_entries.is_empty()) || (show_media && image_entries.is_empty());
        if active_empty {
            if has_entries && !view.search.trim().is_empty() {
                blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                    loc::Key::ClipboardNoMatches,
                ))));
            } else {
                blocks.push(FlyoutBlock::EmptyState {
                    glyph: 0xE77F,
                    label: Cow::Borrowed(loc::t(loc::Key::DetailClipboardNoHistory)),
                    detail: Some(loc::t(loc::Key::DetailClipboardCopyHint).to_owned()),
                });
            }
        } else {
            if show_media && !image_entries.is_empty() {
                let mut cache = view.thumb_cache.borrow_mut();
                let mut enlarged_pixels = None;
                let strip_items = image_entries
                    .iter()
                    .enumerate()
                    .map(|(index, (entry, b64))| {
                        let source = clean_source_app_label(entry.source_app.as_deref());
                        let decoded = if let Some(notify) = &view.async_notify {
                            if let Some(cached) = cache.get_cached(entry.id) {
                                Some(cached)
                            } else {
                                if !view.failed_decodes.borrow().contains(&entry.id)
                                    && view.pending_decodes.borrow_mut().insert(entry.id)
                                {
                                    let entry_id = entry.id;
                                    let owned_b64 = (*b64).to_owned();
                                    let inbox = std::sync::Arc::clone(&view.decoded_inbox);
                                    let notify = notify.clone();
                                    let submitted =
                                        opentaskbar_widgets::telemetry::worker_pool::submit(
                                            Box::new(move || {
                                                let thumb =
                                                    crate::clipboard_cache::decode_clipboard_thumbnail_bounded(
                                                        &owned_b64,
                                                    );
                                                if let Ok(mut guard) = inbox.lock() {
                                                    guard.push((entry_id, thumb));
                                                }
                                                notify.notify();
                                            }),
                                        );
                                    if let Err(err) = submitted {
                                        view.pending_decodes.borrow_mut().remove(&entry.id);
                                        opentaskbar_core::log::warn(format!(
                                            "Clipboard thumbnail decode could not be scheduled: {err}"
                                        ));
                                    }
                                }
                                None
                            }
                        } else {
                            cache.get_or_decode(entry.id, b64)
                        };
                        let (label, thumbnail) = match decoded {
                            Some(thumb) => {
                                if view.enlarged_image_id == Some(entry.id) {
                                    enlarged_pixels = Some(std::sync::Arc::clone(&thumb.icon));
                                }
                                (
                                    format!("{source} · {}×{}", thumb.orig_w, thumb.orig_h),
                                    Some(thumb.icon),
                                )
                            }
                            None => (
                                format!("{source} · {}", loc::t(loc::Key::ClipboardImage)),
                                None,
                            ),
                        };
                        opentaskbar_ui::flyout::ImageStripItem {
                            id: CLIPBOARD_IMAGE_COPY_BASE + index as u32,
                            delete_id: CLIPBOARD_IMAGE_DELETE_BASE + index as u32,
                            label,
                            thumbnail,
                        }
                    })
                    .collect();
                drop(cache);
                blocks.push(FlyoutBlock::Note(Cow::Owned(format!(
                    "{} ({})",
                    loc::t(loc::Key::ClipboardImage),
                    image_entries.len()
                ))));
                blocks.push(FlyoutBlock::Spacer(6.0));
                blocks.push(FlyoutBlock::ImageStrip(strip_items));
                if let Some(pixels) = enlarged_pixels {
                    blocks.push(FlyoutBlock::Spacer(9.0));
                    blocks.push(FlyoutBlock::ClipboardPreview(pixels));
                    blocks.push(FlyoutBlock::Spacer(6.0));
                    blocks.push(FlyoutBlock::ButtonBar(vec![
                        FlyoutButton::new(
                            CLIPBOARD_ENLARGED_COPY_ID,
                            loc::t(loc::Key::ClipboardCopyImage),
                            true,
                        )
                        .with_glyph(0xE8C8),
                        FlyoutButton::new(
                            CLIPBOARD_ENLARGED_CLOSE_ID,
                            loc::t(loc::Key::Close),
                            false,
                        )
                        .with_glyph(0xE711),
                    ]));
                }
            }
            if show_text {
                for (index, entry) in text_entries.iter().enumerate() {
                    let raw_text = match &entry.content {
                        ClipboardEntryContent::Text(t) => t.as_str(),
                        ClipboardEntryContent::PngBase64(_) => "",
                    };
                    let kind = classify_clipboard_text(raw_text);
                    let open_id = matches!(
                        kind,
                        ClipboardItemKind::Link { .. } | ClipboardItemKind::FilePath { .. }
                    )
                    .then_some(CLIPBOARD_OPEN_BASE + index as u32);
                    let feedback = view.copy_feedback.filter(|(id, _)| *id == entry.id);
                    blocks.push(FlyoutBlock::ClipboardItemRow {
                        id: CLIPBOARD_COPY_BASE + index as u32,
                        pin_id: CLIPBOARD_PIN_BASE + index as u32,
                        delete_id: CLIPBOARD_DELETE_BASE + index as u32,
                        open_id,
                        kind,
                        text: match feedback {
                            Some((_, true)) => loc::t(loc::Key::ClipboardCopied).to_owned(),
                            Some((_, false)) => loc::t(loc::Key::ClipboardCopyFailed).to_owned(),
                            None => clipboard_entry_preview(entry),
                        },
                        meta: None,
                        pinned: entry.pinned,
                        copied_feedback: feedback.is_some(),
                    });
                }
            }
        }
    }
    if let Some(message) = view.message_key {
        blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(message))));
    }
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks,
    }
}

pub fn open_clipboard_history_spec(
    store: &mut LocalWidgetStore,
    view: &ClipboardHistoryView,
    collection_enabled: bool,
    retention_days: u32,
    is_dark: bool,
) -> FlyoutSpec {
    store.ensure_loaded();
    let now = current_unix_millis();
    let retention_ms = u64::from(retention_days.clamp(1, 30)) * 24 * 60 * 60 * 1_000;
    let has_expired_entries = store.data().is_some_and(|data| {
        data.clipboard_history_entries().iter().any(|entry| {
            !entry.pinned && now.saturating_sub(entry.captured_at_unix_ms) > retention_ms
        })
    });
    if has_expired_entries
        && store
            .transact(|data| {
                data.prune_clipboard_history(now, retention_days);
                Ok(())
            })
            .is_err()
    {
        return failed_store_spec("WidgetClipboard", CLIPBOARD_RETRY_ID);
    }
    clipboard_history_spec(store, view, collection_enabled, is_dark)
}

pub fn ordered_clipboard_entries(data: &LocalWidgetData) -> Vec<&ClipboardHistoryEntry> {
    let mut entries: Vec<_> = data.clipboard_history_entries().iter().collect();
    entries.sort_by(|left, right| {
        right
            .pinned
            .cmp(&left.pinned)
            .then_with(|| right.captured_at_unix_ms.cmp(&left.captured_at_unix_ms))
            .then_with(|| right.id.cmp(&left.id))
    });
    entries
}

pub fn clipboard_text_entry_at(
    store: &LocalWidgetStore,
    index: usize,
    search: &str,
) -> io::Result<(u64, ClipboardEntryContent, bool)> {
    let data = store
        .data()
        .ok_or_else(|| io::Error::other("local widget data is unavailable"))?;
    ordered_clipboard_entries(data)
        .into_iter()
        .filter(|entry| {
            matches!(entry.content, ClipboardEntryContent::Text(_))
                && clipboard_entry_matches(entry, search)
        })
        .nth(index)
        .map(|entry| (entry.id, entry.content.clone(), entry.pinned))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "clipboard_entry_not_found"))
}

pub fn clipboard_image_entry_at(
    store: &LocalWidgetStore,
    index: usize,
    search: &str,
) -> io::Result<(u64, ClipboardEntryContent, bool)> {
    let data = store
        .data()
        .ok_or_else(|| io::Error::other("local widget data is unavailable"))?;
    ordered_clipboard_entries(data)
        .into_iter()
        .filter(|entry| {
            matches!(entry.content, ClipboardEntryContent::PngBase64(_))
                && clipboard_entry_matches(entry, search)
        })
        .nth(index)
        .map(|entry| (entry.id, entry.content.clone(), entry.pinned))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "clipboard_entry_not_found"))
}

pub fn clipboard_entry_by_id(
    store: &LocalWidgetStore,
    entry_id: u64,
) -> io::Result<ClipboardEntryContent> {
    let data = store
        .data()
        .ok_or_else(|| io::Error::other("local widget data is unavailable"))?;
    data.clipboard_history_entries()
        .iter()
        .find(|entry| entry.id == entry_id)
        .map(|entry| entry.content.clone())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "clipboard_entry_not_found"))
}

pub fn clipboard_history_chip_text(
    store: &LocalWidgetStore,
    collection_enabled: bool,
) -> (String, String, bool) {
    if store.failed() {
        return (
            "!".to_owned(),
            loc::t(loc::Key::LocalWidgetDataError).to_owned(),
            true,
        );
    }
    if !collection_enabled {
        return (
            "–".to_owned(),
            loc::t(loc::Key::DetailClipboardPaused).to_owned(),
            false,
        );
    }
    let Some(data) = store.data() else {
        return (
            "–".to_owned(),
            loc::t(loc::Key::WidgetDetailStatus).to_owned(),
            false,
        );
    };
    let entries = ordered_clipboard_entries(data);
    let count = localized_clipboard_count(entries.len());
    let subtitle = entries.first().map_or_else(
        || loc::t(loc::Key::DetailClipboardNoHistory).to_owned(),
        |entry| {
            format!(
                "{} · {}",
                loc::t(loc::Key::ClipboardLastCopied),
                clipboard_entry_kind_label(&entry.content)
            )
        },
    );
    (count, subtitle, false)
}

fn clipboard_entry_matches(entry: &ClipboardHistoryEntry, search: &str) -> bool {
    use opentaskbar_core::text::fold_search_text;
    let search = search.trim();
    if search.is_empty() {
        return true;
    }
    let search = fold_search_text(search);
    entry
        .source_app
        .as_deref()
        .is_some_and(|source| fold_search_text(source).contains(&search))
        || match &entry.content {
            ClipboardEntryContent::Text(text) => fold_search_text(text).contains(&search),
            ClipboardEntryContent::PngBase64(_) => {
                fold_search_text(loc::t(loc::Key::ClipboardImage)).contains(&search)
            }
        }
}

fn clipboard_entry_preview(entry: &ClipboardHistoryEntry) -> String {
    match &entry.content {
        ClipboardEntryContent::Text(text) => {
            let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut preview: String = cleaned.chars().take(120).collect();
            if cleaned.chars().count() > 120 {
                preview.push('…');
            }
            preview
        }
        ClipboardEntryContent::PngBase64(_) => loc::t(loc::Key::ClipboardImage).to_owned(),
    }
}

pub(crate) fn clipboard_entry_kind_label(content: &ClipboardEntryContent) -> String {
    match content {
        ClipboardEntryContent::Text(text)
            if text.starts_with("https://") || text.starts_with("http://") =>
        {
            loc::t(loc::Key::ClipboardLink).to_owned()
        }
        ClipboardEntryContent::Text(_) => loc::t(loc::Key::ClipboardText).to_owned(),
        ClipboardEntryContent::PngBase64(_) => loc::t(loc::Key::ClipboardImage).to_owned(),
    }
}

/// Localized kind of the newest clip, without anything of its content.
pub(crate) fn latest_clipboard_kind(data: &LocalWidgetData) -> Option<String> {
    data.clipboard_history_entries()
        .iter()
        .max_by_key(|entry| (entry.captured_at_unix_ms, entry.id))
        .map(|entry| clipboard_entry_kind_label(&entry.content))
}

pub(crate) fn localized_clipboard_count(count: usize) -> String {
    loc::t("ClipboardClipCount".count(count as i64))
}

pub fn add_file_drop_references(
    store: &mut LocalWidgetStore,
    paths: &[String],
    max_items: usize,
) -> io::Result<FileDropAddSummary> {
    let now = current_unix_millis();
    store.transact(|data| {
        let max_items =
            max_items.clamp(1, opentaskbar_core::local_widget_data::MAX_FILE_DROP_ITEMS);
        let mut summary = FileDropAddSummary::default();
        for (index, path) in paths.iter().enumerate() {
            if index >= opentaskbar_core::local_widget_data::MAX_FILE_DROP_ITEMS {
                summary.limit_reached = true;
                break;
            }
            if data
                .file_drop_entries()
                .iter()
                .any(|entry| entry.path.eq_ignore_ascii_case(path))
            {
                summary.duplicates += 1;
                continue;
            }
            if data.file_drop_entries().len() >= max_items {
                summary.limit_reached = true;
                break;
            }
            data.add_file_reference(path.clone(), now, max_items)?;
            summary.added += 1;
        }
        Ok(summary)
    })
}

pub fn ordered_notes(data: &LocalWidgetData) -> Vec<&QuickNote> {
    let mut notes: Vec<_> = data.notes().iter().collect();
    notes.sort_by(|left, right| {
        right
            .pinned
            .cmp(&left.pinned)
            .then_with(|| right.updated_at_unix_ms.cmp(&left.updated_at_unix_ms))
            .then_with(|| right.id.cmp(&left.id))
    });
    notes
}

pub fn ordered_tasks(data: &LocalWidgetData) -> Vec<&TodoTask> {
    let mut tasks: Vec<_> = data.tasks().iter().collect();
    tasks.sort_by(|left, right| {
        left.completed
            .cmp(&right.completed)
            .then_with(|| left.created_at_unix_ms.cmp(&right.created_at_unix_ms))
            .then_with(|| left.id.cmp(&right.id))
    });
    tasks
}

pub fn ordered_file_drop_entries(
    data: &LocalWidgetData,
) -> Vec<&opentaskbar_core::local_widget_data::FileDropEntry> {
    data.file_drop_entries().iter().rev().collect()
}

pub fn file_drop_path_at(store: &LocalWidgetStore, index: usize) -> io::Result<String> {
    let data = store
        .data()
        .ok_or_else(|| io::Error::other("local widget data is unavailable"))?;
    ordered_file_drop_entries(data)
        .get(index)
        .map(|entry| entry.path.clone())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "file_reference_not_found"))
}

pub fn file_drop_path_error_key(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::NotFound => "FileDropMissing",
        io::ErrorKind::PermissionDenied => "FileDropAccessError",
        io::ErrorKind::Other => "LocalWidgetDataError",
        _ => "FileDropAccessError",
    }
}

pub fn file_drop_data_error_key(error: &io::Error) -> &'static str {
    if error.kind() == io::ErrorKind::InvalidInput {
        "FileDropAccessError"
    } else {
        error_key(error)
    }
}

pub fn local_widget_chip_text(
    store: &LocalWidgetStore,
    widget_id: &str,
    show_note_title: bool,
) -> (String, String, bool) {
    if store.failed() {
        return (
            "!".to_owned(),
            loc::t(loc::Key::LocalWidgetDataError).to_owned(),
            true,
        );
    }
    let Some(data) = store.data() else {
        return (
            "–".to_owned(),
            loc::t(loc::Key::WidgetDetailStatus).to_owned(),
            false,
        );
    };
    match widget_id {
        "quicknotes" => {
            let notes = ordered_notes(data);
            if show_note_title && let Some(pinned) = notes.iter().find(|note| note.pinned) {
                (
                    short_label(&pinned.title, 18),
                    loc::t("QuickNotesCount".count(notes.len() as i64)),
                    false,
                )
            } else if notes.is_empty() {
                (
                    "–".to_owned(),
                    loc::t(loc::Key::QuickNotesEmpty).to_owned(),
                    false,
                )
            } else {
                (
                    notes.len().to_string(),
                    loc::t("QuickNotesCount".count(notes.len() as i64)),
                    false,
                )
            }
        }
        "todo" => {
            let tasks = data.tasks();
            if tasks.is_empty() {
                (
                    "–".to_owned(),
                    loc::t(loc::Key::TodoEmpty).to_owned(),
                    false,
                )
            } else {
                let completed = tasks.iter().filter(|task| task.completed).count();
                (
                    format!("{completed}/{}", tasks.len()),
                    loc::t(loc::Key::WidgetTodo).to_owned(),
                    false,
                )
            }
        }
        "filedrop" => {
            let count = data.file_drop_entries().len();
            if count == 0 {
                (
                    "–".to_owned(),
                    loc::t(loc::Key::FileDropEmpty).to_owned(),
                    false,
                )
            } else {
                (
                    count.to_string(),
                    loc::t("FileDropCount".count(count as i64)),
                    false,
                )
            }
        }
        _ => ("–".to_owned(), String::new(), false),
    }
}

pub fn default_note_id(store: &LocalWidgetStore) -> Option<u64> {
    ordered_notes(store.data()?).first().map(|note| note.id)
}

pub fn default_task_id(store: &LocalWidgetStore) -> Option<u64> {
    ordered_tasks(store.data()?).first().map(|task| task.id)
}

pub fn select_note(store: &LocalWidgetStore, view: &mut QuickNotesView, id: u64) {
    if let Some(note) = store
        .data()
        .and_then(|data| data.notes().iter().find(|note| note.id == id))
    {
        view.selected_id = Some(id);
        view.creating = false;
        view.title.clone_from(&note.title);
        view.body.clone_from(&note.body);
        view.editor_text = join_note_text(&note.title, &note.body);
        view.confirm_delete_id = None;
        view.confirm_discard = false;
        view.dirty = false;
        view.message_key = None;
    }
}

pub fn restore_note_draft(store: &LocalWidgetStore, view: &mut QuickNotesView) {
    let Some(draft) = store.data().and_then(LocalWidgetData::quick_note_draft) else {
        if let Some(id) = default_note_id(store) {
            select_note(store, view, id);
        }
        return;
    };
    view.selected_id = draft.note_id;
    view.creating = draft.note_id.is_none();
    view.title.clone_from(&draft.title);
    view.body.clone_from(&draft.body);
    view.editor_text = join_note_text(&draft.title, &draft.body);
    view.dirty = true;
    view.message_key = Some("QuickNotesDraftRestored");
}

pub fn persist_note_draft(store: &mut LocalWidgetStore, view: &QuickNotesView) -> io::Result<()> {
    let already_saved = store
        .data()
        .and_then(LocalWidgetData::quick_note_draft)
        .is_some_and(|draft| {
            draft.note_id == view.selected_id
                && draft.title == view.title
                && draft.body == view.body
        });
    if already_saved {
        return Ok(());
    }
    store.transact(|data| {
        data.set_quick_note_draft(QuickNoteDraft {
            note_id: view.selected_id,
            title: view.title.clone(),
            body: view.body.clone(),
            updated_at_unix_ms: current_unix_millis(),
        })
    })
}

pub fn current_unix_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(u128::from(u64::MAX)) as u64
        })
}

pub fn error_key(error: &io::Error) -> &'static str {
    if error.kind() == io::ErrorKind::InvalidInput {
        "LocalWidgetInputInvalid"
    } else {
        "LocalWidgetDataSaveError"
    }
}

fn failed_store_spec(title_key: &str, retry_id: u32) -> FlyoutSpec {
    FlyoutSpec {
        atmosphere: None,
        title: loc::t(title_key.cow()),
        subtitle: None,
        width_dips: 320.0,
        blocks: vec![
            FlyoutBlock::Note(Cow::Borrowed(loc::t(loc::Key::LocalWidgetDataError))),
            FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(retry_id, loc::t(loc::Key::LocalWidgetRetry), true)
                    .with_glyph(0xE72C),
            ]),
        ],
    }
}

fn short_label(text: &str, max_chars: usize) -> String {
    if opentaskbar_core::text::grapheme_count(text) <= max_chars {
        return text.to_owned();
    }
    let mut value = opentaskbar_core::text::truncate_graphemes(text, max_chars).to_owned();
    value.push('…');
    value
}

fn file_drop_display_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| loc::t(loc::Key::FileDropFolderName).to_owned())
}

fn log_store_failure(operation: &str, error: &io::Error) {
    opentaskbar_core::log::error(format!(
        "local widget data {operation} failed ({})",
        error.kind()
    ));
}

#[cfg(test)]
#[path = "local_widgets_tests.rs"]
mod tests;
