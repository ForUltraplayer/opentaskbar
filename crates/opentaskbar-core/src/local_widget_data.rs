//! Bounded local records for widgets that own user content.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

pub const MAX_QUICK_NOTES: usize = 200;
pub const MAX_TODO_TASKS: usize = 500;
pub const MAX_FILE_DROP_ITEMS: usize = 32;
pub const MAX_CLIPBOARD_HISTORY_ITEMS: usize = 50;
pub const MAX_TITLE_CHARS: usize = 160;
pub const MAX_NOTE_BODY_CHARS: usize = 10_000;
pub const MAX_FILE_PATH_CHARS: usize = 32_767;
pub const MAX_CLIPBOARD_TEXT_CHARS: usize = 8_192;
pub const MAX_CLIPBOARD_IMAGE_BASE64_CHARS: usize = 65_536;
pub const MAX_CLIPBOARD_SOURCE_CHARS: usize = 260;
const SCHEMA_VERSION: u32 = 1;
const MAX_DATA_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct QuickNote {
    pub id: u64,
    pub title: String,
    pub body: String,
    pub pinned: bool,
    pub updated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct TodoTask {
    pub id: u64,
    pub title: String,
    pub completed: bool,
    pub created_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct QuickNoteDraft {
    pub note_id: Option<u64>,
    pub title: String,
    pub body: String,
    pub updated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct FileDropEntry {
    pub id: u64,
    pub path: String,
    pub added_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ClipboardEntryContent {
    Text(String),
    PngBase64(String),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ClipboardHistoryEntry {
    pub id: u64,
    pub content: ClipboardEntryContent,
    pub source_app: Option<String>,
    pub captured_at_unix_ms: u64,
    pub pinned: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct LocalWidgetData {
    schema_version: u32,
    next_id: u64,
    notes: Vec<QuickNote>,
    tasks: Vec<TodoTask>,
    quick_note_draft: Option<QuickNoteDraft>,
    file_drop_entries: Vec<FileDropEntry>,
    clipboard_history_entries: Vec<ClipboardHistoryEntry>,
}

impl Default for LocalWidgetData {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            next_id: 1,
            notes: Vec::new(),
            tasks: Vec::new(),
            quick_note_draft: None,
            file_drop_entries: Vec::new(),
            clipboard_history_entries: Vec::new(),
        }
    }
}

impl LocalWidgetData {
    #[must_use]
    pub fn notes(&self) -> &[QuickNote] {
        &self.notes
    }

    #[must_use]
    pub fn tasks(&self) -> &[TodoTask] {
        &self.tasks
    }

    #[must_use]
    pub fn file_drop_entries(&self) -> &[FileDropEntry] {
        &self.file_drop_entries
    }

    #[must_use]
    pub fn clipboard_history_entries(&self) -> &[ClipboardHistoryEntry] {
        &self.clipboard_history_entries
    }

    #[must_use]
    pub fn quick_note_draft(&self) -> Option<&QuickNoteDraft> {
        self.quick_note_draft.as_ref()
    }

    pub fn set_quick_note_draft(&mut self, draft: QuickNoteDraft) -> io::Result<()> {
        if draft.title.chars().count() > MAX_TITLE_CHARS
            || draft.body.chars().count() > MAX_NOTE_BODY_CHARS
        {
            return Err(invalid_input("note_draft_too_long"));
        }
        if draft
            .note_id
            .is_some_and(|id| !self.notes.iter().any(|note| note.id == id))
        {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "draft_note_not_found",
            ));
        }
        self.quick_note_draft = Some(draft);
        Ok(())
    }

    pub fn clear_quick_note_draft(&mut self) {
        self.quick_note_draft = None;
    }

    pub fn add_note(
        &mut self,
        title: String,
        body: String,
        updated_at_unix_ms: u64,
    ) -> io::Result<u64> {
        let title = valid_title(title)?;
        if body.chars().count() > MAX_NOTE_BODY_CHARS {
            return Err(invalid_input("note_body_too_long"));
        }
        if self.notes.len() >= MAX_QUICK_NOTES {
            return Err(invalid_input("quick_note_limit_reached"));
        }
        let id = self.allocate_id()?;
        self.notes.push(QuickNote {
            id,
            title,
            body,
            pinned: false,
            updated_at_unix_ms,
        });
        Ok(id)
    }

    pub fn update_note(
        &mut self,
        id: u64,
        title: String,
        body: String,
        updated_at_unix_ms: u64,
    ) -> io::Result<()> {
        let title = valid_title(title)?;
        if body.chars().count() > MAX_NOTE_BODY_CHARS {
            return Err(invalid_input("note_body_too_long"));
        }
        let Some(note) = self.notes.iter_mut().find(|note| note.id == id) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "note_not_found"));
        };
        note.title = title;
        note.body = body;
        note.updated_at_unix_ms = updated_at_unix_ms;
        Ok(())
    }

    pub fn set_note_pinned(&mut self, id: u64, pinned: bool) -> io::Result<()> {
        if !self.notes.iter().any(|note| note.id == id) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "note_not_found"));
        }
        if pinned {
            for note in &mut self.notes {
                note.pinned = note.id == id;
            }
        } else if let Some(note) = self.notes.iter_mut().find(|note| note.id == id) {
            note.pinned = false;
        }
        Ok(())
    }

    pub fn delete_note(&mut self, id: u64) -> io::Result<()> {
        remove_record(&mut self.notes, id, "note_not_found")?;
        if self
            .quick_note_draft
            .as_ref()
            .is_some_and(|draft| draft.note_id == Some(id))
        {
            self.quick_note_draft = None;
        }
        Ok(())
    }

    pub fn add_task(&mut self, title: String, created_at_unix_ms: u64) -> io::Result<u64> {
        let title = valid_title(title)?;
        if self.tasks.len() >= MAX_TODO_TASKS {
            return Err(invalid_input("todo_task_limit_reached"));
        }
        let id = self.allocate_id()?;
        self.tasks.push(TodoTask {
            id,
            title,
            completed: false,
            created_at_unix_ms,
        });
        Ok(id)
    }

    pub fn set_task_completed(&mut self, id: u64, completed: bool) -> io::Result<()> {
        let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "task_not_found"));
        };
        task.completed = completed;
        Ok(())
    }

    pub fn delete_task(&mut self, id: u64) -> io::Result<()> {
        remove_record(&mut self.tasks, id, "task_not_found")
    }

    pub fn add_file_reference(
        &mut self,
        path: String,
        added_at_unix_ms: u64,
        max_items: usize,
    ) -> io::Result<u64> {
        validate_file_path(&path).map_err(invalid_input)?;
        if self
            .file_drop_entries
            .iter()
            .any(|entry| entry.path.eq_ignore_ascii_case(&path))
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "file_reference_already_exists",
            ));
        }
        let max_items = max_items.clamp(1, MAX_FILE_DROP_ITEMS);
        if self.file_drop_entries.len() >= max_items {
            return Err(invalid_input("file_drop_limit_reached"));
        }
        let id = self.allocate_id()?;
        self.file_drop_entries.push(FileDropEntry {
            id,
            path,
            added_at_unix_ms,
        });
        Ok(id)
    }

    pub fn delete_file_reference(&mut self, id: u64) -> io::Result<()> {
        remove_record(&mut self.file_drop_entries, id, "file_reference_not_found")
    }

    pub fn clear_file_references(&mut self) {
        self.file_drop_entries.clear();
    }

    pub fn add_clipboard_entry(
        &mut self,
        content: ClipboardEntryContent,
        source_app: Option<String>,
        captured_at_unix_ms: u64,
        max_items: usize,
    ) -> io::Result<u64> {
        validate_clipboard_content(&content).map_err(invalid_input)?;
        let source_app = valid_clipboard_source(source_app).map_err(invalid_input)?;
        let max_items = max_items.clamp(1, MAX_CLIPBOARD_HISTORY_ITEMS);
        if let Some(existing) = self
            .clipboard_history_entries
            .iter_mut()
            .find(|entry| entry.content == content)
        {
            existing.source_app = source_app;
            existing.captured_at_unix_ms = captured_at_unix_ms;
            return Ok(existing.id);
        }
        while self.clipboard_history_entries.len() >= max_items {
            let Some(oldest_unpinned) = self
                .clipboard_history_entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| !entry.pinned)
                .min_by_key(|(_, entry)| entry.captured_at_unix_ms)
                .map(|(index, _)| index)
            else {
                return Err(invalid_input("clipboard_history_limit_reached"));
            };
            self.clipboard_history_entries.remove(oldest_unpinned);
        }
        let id = self.allocate_id()?;
        self.clipboard_history_entries.push(ClipboardHistoryEntry {
            id,
            content,
            source_app,
            captured_at_unix_ms,
            pinned: false,
        });
        Ok(id)
    }

    pub fn set_clipboard_entry_pinned(&mut self, id: u64, pinned: bool) -> io::Result<()> {
        let Some(entry) = self
            .clipboard_history_entries
            .iter_mut()
            .find(|entry| entry.id == id)
        else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "clipboard_entry_not_found",
            ));
        };
        entry.pinned = pinned;
        Ok(())
    }

    pub fn delete_clipboard_entry(&mut self, id: u64) -> io::Result<()> {
        remove_record(
            &mut self.clipboard_history_entries,
            id,
            "clipboard_entry_not_found",
        )
    }

    pub fn clear_clipboard_history(&mut self) {
        self.clipboard_history_entries.clear();
    }

    pub fn prune_clipboard_history(&mut self, now_unix_ms: u64, retention_days: u32) {
        let retention_ms = u64::from(retention_days.clamp(1, 30)) * 24 * 60 * 60 * 1_000;
        self.clipboard_history_entries.retain(|entry| {
            entry.pinned || now_unix_ms.saturating_sub(entry.captured_at_unix_ms) <= retention_ms
        });
    }

    fn allocate_id(&mut self) -> io::Result<u64> {
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or_else(|| invalid_input("record_id_space_exhausted"))?;
        Ok(id)
    }

    fn validate(&self) -> io::Result<()> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(invalid_data("unsupported_data_version"));
        }
        if self.notes.len() > MAX_QUICK_NOTES
            || self.tasks.len() > MAX_TODO_TASKS
            || self.file_drop_entries.len() > MAX_FILE_DROP_ITEMS
            || self.clipboard_history_entries.len() > MAX_CLIPBOARD_HISTORY_ITEMS
        {
            return Err(invalid_data("record_limits_exceeded"));
        }
        let mut ids = HashSet::with_capacity(
            self.notes.len()
                + self.tasks.len()
                + self.file_drop_entries.len()
                + self.clipboard_history_entries.len(),
        );
        let mut max_id = 0;
        let mut pinned_count = 0;
        for note in &self.notes {
            validate_record_id(note.id, &mut ids, &mut max_id)?;
            validate_title(&note.title).map_err(invalid_data)?;
            if note.body.chars().count() > MAX_NOTE_BODY_CHARS {
                return Err(invalid_data("note_body_too_long"));
            }
            pinned_count += usize::from(note.pinned);
        }
        for task in &self.tasks {
            validate_record_id(task.id, &mut ids, &mut max_id)?;
            validate_title(&task.title).map_err(invalid_data)?;
        }
        for entry in &self.file_drop_entries {
            validate_record_id(entry.id, &mut ids, &mut max_id)?;
            validate_file_path(&entry.path).map_err(invalid_data)?;
        }
        for entry in &self.clipboard_history_entries {
            validate_record_id(entry.id, &mut ids, &mut max_id)?;
            validate_clipboard_content(&entry.content).map_err(invalid_data)?;
            validate_clipboard_source(entry.source_app.as_deref()).map_err(invalid_data)?;
        }
        if let Some(draft) = &self.quick_note_draft {
            if draft.title.chars().count() > MAX_TITLE_CHARS
                || draft.body.chars().count() > MAX_NOTE_BODY_CHARS
            {
                return Err(invalid_data("note_draft_too_long"));
            }
            if draft
                .note_id
                .is_some_and(|id| !self.notes.iter().any(|note| note.id == id))
            {
                return Err(invalid_data("draft_note_missing"));
            }
        }
        if pinned_count > 1 {
            return Err(invalid_data("multiple_pinned_notes"));
        }
        if self.next_id <= max_id {
            return Err(invalid_data("invalid_next_id"));
        }
        Ok(())
    }
}

pub fn load_from(path: &Path) -> io::Result<LocalWidgetData> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(LocalWidgetData::default());
        }
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_DATA_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DATA_BYTES {
        return Err(invalid_data("data_file_too_large"));
    }
    load_tolerant(&bytes)
}

/// Parses widget data record-by-record: a record this build cannot read (unknown
/// clipboard content kind, a field of the wrong type, a value outside the record
/// limits) is skipped instead of rejecting the whole file, so one bad or newer record
/// never takes the user's notes, tasks and history down with it. An unsupported
/// `schema_version` or a non-object root is still an error: there is nothing safe to
/// salvage from a shape this build does not understand at all.
fn load_tolerant(bytes: &[u8]) -> io::Result<LocalWidgetData> {
    use serde_json::Value;

    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let Some(root) = value.as_object() else {
        return Err(invalid_data("data_root_not_object"));
    };
    if root.get("schema_version").and_then(Value::as_u64) != Some(u64::from(SCHEMA_VERSION)) {
        return Err(invalid_data("unsupported_data_version"));
    }

    let mut data = LocalWidgetData::default();
    let mut ids: HashSet<u64> = HashSet::new();
    let mut max_id = 0u64;

    let records = |name: &str| {
        root.get(name)
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
    };

    for item in records("notes") {
        if data.notes.len() >= MAX_QUICK_NOTES {
            break;
        }
        // Deserialize from the borrowed `Value` instead of cloning it: the
        // parsed record owns its strings, the tree entry does not.
        let Ok(note) = QuickNote::deserialize(item) else {
            continue;
        };
        if note.id == 0
            || !ids.insert(note.id)
            || validate_title(&note.title).is_err()
            || note.body.chars().count() > MAX_NOTE_BODY_CHARS
        {
            continue;
        }
        max_id = max_id.max(note.id);
        data.notes.push(note);
    }
    // At most one pinned note survives, matching the `validate()` invariant.
    let mut pinned_seen = false;
    for note in &mut data.notes {
        if note.pinned {
            if pinned_seen {
                note.pinned = false;
            }
            pinned_seen = true;
        }
    }

    for item in records("tasks") {
        if data.tasks.len() >= MAX_TODO_TASKS {
            break;
        }
        let Ok(task) = TodoTask::deserialize(item) else {
            continue;
        };
        if task.id == 0 || !ids.insert(task.id) || validate_title(&task.title).is_err() {
            continue;
        }
        max_id = max_id.max(task.id);
        data.tasks.push(task);
    }

    for item in records("file_drop_entries") {
        if data.file_drop_entries.len() >= MAX_FILE_DROP_ITEMS {
            break;
        }
        let Ok(entry) = FileDropEntry::deserialize(item) else {
            continue;
        };
        if entry.id == 0 || !ids.insert(entry.id) || validate_file_path(&entry.path).is_err() {
            continue;
        }
        max_id = max_id.max(entry.id);
        data.file_drop_entries.push(entry);
    }

    for item in records("clipboard_history_entries") {
        if data.clipboard_history_entries.len() >= MAX_CLIPBOARD_HISTORY_ITEMS {
            break;
        }
        let Ok(entry) = ClipboardHistoryEntry::deserialize(item) else {
            continue;
        };
        if entry.id == 0
            || !ids.insert(entry.id)
            || validate_clipboard_content(&entry.content).is_err()
            || validate_clipboard_source(entry.source_app.as_deref()).is_err()
        {
            continue;
        }
        max_id = max_id.max(entry.id);
        data.clipboard_history_entries.push(entry);
    }

    if let Some(draft) = root
        .get("quick_note_draft")
        .filter(|draft| !draft.is_null())
        .and_then(|draft| QuickNoteDraft::deserialize(draft).ok())
        && draft.title.chars().count() <= MAX_TITLE_CHARS
        && draft.body.chars().count() <= MAX_NOTE_BODY_CHARS
        && draft
            .note_id
            .is_none_or(|id| data.notes.iter().any(|note| note.id == id))
    {
        data.quick_note_draft = Some(draft);
    }

    // Repair a stale `next_id` instead of rejecting salvageable records: allocating
    // the next id must never collide with a kept record.
    let stored_next_id = root.get("next_id").and_then(Value::as_u64).unwrap_or(0);
    data.next_id = stored_next_id.max(max_id.saturating_add(1)).max(1);
    data.validate()?;
    Ok(data)
}

pub fn save_to(path: &Path, data: &LocalWidgetData) -> io::Result<()> {
    // The settings write lock file serializes cross-process saves (same pattern as
    // `lock_settings_write`): a shared lock file is used because the data file's inode
    // is replaced on every save.
    let _lock = crate::settings::lock_settings_write(path)?;
    save_to_locked(path, data)
}

/// Identity of the on-disk widget data file.
///
/// A cached in-memory snapshot may only stand in for a re-read while this stamp
/// still matches the file. Every save replaces the file, so a concurrent
/// writer's transaction always changes it (length or timestamps, and on top of
/// that the creation time on Windows / the inode on Unix, which stay distinct
/// even when a filesystem's timestamp resolution is coarse).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataFileStamp {
    /// No data file exists; the empty default is the on-disk state.
    Missing,
    /// The data file exists with this metadata.
    Present {
        len: u64,
        modified: Option<SystemTime>,
        #[cfg(windows)]
        created: Option<SystemTime>,
        #[cfg(unix)]
        inode: u64,
        #[cfg(unix)]
        changed: (i64, i64),
    },
}

impl DataFileStamp {
    fn of(metadata: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self::Present {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(windows)]
            created: metadata.created().ok(),
            #[cfg(unix)]
            inode: metadata.ino(),
            #[cfg(unix)]
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

/// Current stamp of `path`; `Missing` is a normal state, not an error.
fn data_file_stamp(path: &Path) -> io::Result<DataFileStamp> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(DataFileStamp::of(&metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(DataFileStamp::Missing),
        Err(error) => Err(error),
    }
}

/// Loads the data file together with the stamp of the exact version that was read.
///
/// `None` means the file changed between the read and the stamp, so the snapshot
/// cannot be trusted to match the file; the next transaction re-reads instead.
pub fn load_with_stamp(path: &Path) -> io::Result<(LocalWidgetData, Option<DataFileStamp>)> {
    let before = data_file_stamp(path)?;
    let data = load_from(path)?;
    let after = data_file_stamp(path)?;
    Ok((data, (before == after).then_some(after)))
}

/// Loads the latest data, applies `edit`, and saves - all under the cross-process
/// write lock. This is the lost-update-free counterpart to load-modify-save through a
/// caller-held snapshot: a concurrent writer's records are re-read before the edit is
/// applied, never overwritten by a stale copy.
///
/// `data`/`stamp` are the caller's cached snapshot and the stamp it was loaded or
/// saved with. While the stamp matches the file under the lock the snapshot is
/// edited in place instead of re-reading and re-parsing the whole file; any other
/// writer's save changes the stamp and still forces a re-read first. Durability is
/// unchanged: the edited snapshot is written to a temporary file, fsynced and
/// atomically replaced before this returns. Transactions are deliberately not
/// coalesced: callers publish their result only after this returns, so delaying the
/// fsync would break "a committed transaction survives a crash".
pub fn update_from<T>(
    path: &Path,
    data: &mut LocalWidgetData,
    stamp: &mut Option<DataFileStamp>,
    edit: impl FnOnce(&mut LocalWidgetData) -> io::Result<T>,
) -> io::Result<T> {
    let _lock = crate::settings::lock_settings_write(path)?;
    let current = data_file_stamp(path)?;
    if *stamp != Some(current) {
        let loaded = load_from(path)?;
        let after = data_file_stamp(path)?;
        *data = loaded;
        *stamp = (current == after).then_some(after);
    }
    let result = match edit(data) {
        Ok(result) => result,
        Err(error) => {
            restore_snapshot(path, data, stamp);
            return Err(error);
        }
    };
    if let Err(error) = save_to_locked(path, data) {
        restore_snapshot(path, data, stamp);
        return Err(error);
    }
    *stamp = Some(data_file_stamp(path)?);
    Ok(result)
}

/// Replaces a snapshot an edit or save may have changed with the file's content.
///
/// The file is the authority. When it cannot be read, the cache is dropped so the
/// next transaction re-reads (and fails safely) instead of persisting a
/// half-applied edit.
fn restore_snapshot(path: &Path, data: &mut LocalWidgetData, stamp: &mut Option<DataFileStamp>) {
    *stamp = None;
    if let Ok((fresh, fresh_stamp)) = load_with_stamp(path) {
        *data = fresh;
        *stamp = fresh_stamp;
    }
}

fn save_to_locked(path: &Path, data: &LocalWidgetData) -> io::Result<()> {
    data.validate()?;
    let serialized = serde_json::to_vec_pretty(data)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if serialized.len() as u64 > MAX_DATA_BYTES {
        return Err(invalid_input("data_too_large"));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = crate::settings::unique_settings_tmp(path);
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(&serialized)?;
        file.sync_all()?;
        drop(file);
        crate::settings::replace_file_with_retry(&tmp, path)
    })();
    if result.is_err() {
        drop(fs::remove_file(&tmp));
    }
    result
}

fn valid_title(title: String) -> io::Result<String> {
    let title = title.trim().to_owned();
    validate_title(&title).map_err(invalid_input)?;
    Ok(title)
}

fn validate_title(title: &str) -> Result<(), &'static str> {
    if title.trim().is_empty() {
        return Err("title_empty");
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err("title_too_long");
    }
    Ok(())
}

fn validate_file_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty()
        || path.chars().count() > MAX_FILE_PATH_CHARS
        || path.chars().any(char::is_control)
    {
        return Err("file_path_invalid");
    }
    if !Path::new(path).is_absolute() {
        return Err("file_path_not_absolute");
    }
    Ok(())
}

fn validate_clipboard_content(content: &ClipboardEntryContent) -> Result<(), &'static str> {
    match content {
        ClipboardEntryContent::Text(text)
            if !text.trim().is_empty()
                && text.chars().count() <= MAX_CLIPBOARD_TEXT_CHARS
                && !text.chars().any(|ch| ch == '\0') =>
        {
            Ok(())
        }
        ClipboardEntryContent::PngBase64(value)
            if value.len() <= MAX_CLIPBOARD_IMAGE_BASE64_CHARS
                && value.starts_with("iVBORw0KGgo")
                && value
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'+' | b'/' | b'=')) =>
        {
            Ok(())
        }
        _ => Err("clipboard_content_invalid"),
    }
}

fn valid_clipboard_source(source: Option<String>) -> Result<Option<String>, &'static str> {
    let Some(source) = source else {
        return Ok(None);
    };
    let source = source.trim();
    validate_clipboard_source(Some(source))?;
    if source.is_empty() {
        return Ok(None);
    }
    Ok(Some(source.to_owned()))
}

fn validate_clipboard_source(source: Option<&str>) -> Result<(), &'static str> {
    let Some(source) = source else {
        return Ok(());
    };
    let source = source.trim();
    if source.is_empty() {
        return Ok(());
    }
    if source.chars().count() > MAX_CLIPBOARD_SOURCE_CHARS
        || source.chars().any(char::is_control)
        || source.contains('/')
        || source.contains('\\')
    {
        return Err("clipboard_source_invalid");
    }
    Ok(())
}

fn validate_record_id(id: u64, ids: &mut HashSet<u64>, max_id: &mut u64) -> io::Result<()> {
    if id == 0 || !ids.insert(id) {
        return Err(invalid_data("duplicate_or_invalid_id"));
    }
    *max_id = (*max_id).max(id);
    Ok(())
}

fn remove_record<T>(records: &mut Vec<T>, id: u64, code: &'static str) -> io::Result<()>
where
    T: HasId,
{
    let Some(index) = records.iter().position(|record| record.id() == id) else {
        return Err(io::Error::new(io::ErrorKind::NotFound, code));
    };
    records.remove(index);
    Ok(())
}

trait HasId {
    fn id(&self) -> u64;
}

impl HasId for QuickNote {
    fn id(&self) -> u64 {
        self.id
    }
}

impl HasId for TodoTask {
    fn id(&self) -> u64 {
        self.id
    }
}

impl HasId for FileDropEntry {
    fn id(&self) -> u64 {
        self.id
    }
}

impl HasId for ClipboardHistoryEntry {
    fn id(&self) -> u64 {
        self.id
    }
}

/// Error payloads are stable snake_case codes, never user-facing text: the UI
/// maps `io::ErrorKind` to localized keys, and these codes only appear in logs.
fn invalid_input(code: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, code)
}

fn invalid_data(code: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, code)
}

#[cfg(test)]
#[path = "../tests/unit/local_widget_data_tests.rs"]
mod tests;
