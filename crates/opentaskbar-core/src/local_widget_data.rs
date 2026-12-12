//! Bounded local records for widgets that own user content.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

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
            return Err(invalid_input("note draft exceeds the supported length"));
        }
        if draft
            .note_id
            .is_some_and(|id| !self.notes.iter().any(|note| note.id == id))
        {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "draft note not found",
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
            return Err(invalid_input("note body exceeds the supported length"));
        }
        if self.notes.len() >= MAX_QUICK_NOTES {
            return Err(invalid_input("the quick note limit has been reached"));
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
            return Err(invalid_input("note body exceeds the supported length"));
        }
        let Some(note) = self.notes.iter_mut().find(|note| note.id == id) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "note not found"));
        };
        note.title = title;
        note.body = body;
        note.updated_at_unix_ms = updated_at_unix_ms;
        Ok(())
    }

    pub fn set_note_pinned(&mut self, id: u64, pinned: bool) -> io::Result<()> {
        if !self.notes.iter().any(|note| note.id == id) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "note not found"));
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
        remove_record(&mut self.notes, id, "note")?;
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
            return Err(invalid_input("the todo task limit has been reached"));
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
            return Err(io::Error::new(io::ErrorKind::NotFound, "task not found"));
        };
        task.completed = completed;
        Ok(())
    }

    pub fn delete_task(&mut self, id: u64) -> io::Result<()> {
        remove_record(&mut self.tasks, id, "task")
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
                "file reference already exists",
            ));
        }
        let max_items = max_items.clamp(1, MAX_FILE_DROP_ITEMS);
        if self.file_drop_entries.len() >= max_items {
            return Err(invalid_input("the file drop item limit has been reached"));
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
        remove_record(&mut self.file_drop_entries, id, "file reference")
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
                return Err(invalid_input(
                    "the clipboard history item limit has been reached",
                ));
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
                "clipboard history entry not found",
            ));
        };
        entry.pinned = pinned;
        Ok(())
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
            .ok_or_else(|| invalid_input("local record identifier space is exhausted"))?;
        Ok(id)
    }

    fn validate(&self) -> io::Result<()> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(invalid_data("unsupported local widget data version"));
        }
        if self.notes.len() > MAX_QUICK_NOTES
            || self.tasks.len() > MAX_TODO_TASKS
            || self.file_drop_entries.len() > MAX_FILE_DROP_ITEMS
            || self.clipboard_history_entries.len() > MAX_CLIPBOARD_HISTORY_ITEMS
        {
            return Err(invalid_data("local widget data exceeds record limits"));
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
                return Err(invalid_data("note body exceeds the supported length"));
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
                return Err(invalid_data("note draft exceeds the supported length"));
            }
            if draft
                .note_id
                .is_some_and(|id| !self.notes.iter().any(|note| note.id == id))
            {
                return Err(invalid_data("note draft references a missing note"));
            }
        }
        if pinned_count > 1 {
            return Err(invalid_data("local widget data has multiple pinned notes"));
        }
        if self.next_id <= max_id {
            return Err(invalid_data(
                "local widget data has an invalid next identifier",
            ));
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
        return Err(invalid_data(
            "local widget data file exceeds the supported size",
        ));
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
        return Err(invalid_data("local widget data root is not an object"));
    };
    if root.get("schema_version").and_then(Value::as_u64) != Some(u64::from(SCHEMA_VERSION)) {
        return Err(invalid_data("unsupported local widget data version"));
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
        let Ok(note) = serde_json::from_value::<QuickNote>(item.clone()) else {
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
        let Ok(task) = serde_json::from_value::<TodoTask>(item.clone()) else {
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
        let Ok(entry) = serde_json::from_value::<FileDropEntry>(item.clone()) else {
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
        let Ok(entry) = serde_json::from_value::<ClipboardHistoryEntry>(item.clone()) else {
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
        .and_then(|draft| serde_json::from_value::<QuickNoteDraft>(draft.clone()).ok())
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

/// Loads the latest data, applies `edit`, and saves — all under the cross-process
/// write lock. This is the lost-update-free counterpart to load-modify-save through a
/// caller-held snapshot: a concurrent writer's records are re-read before the edit is
/// applied, never overwritten by a stale copy.
pub fn update_from<T>(
    path: &Path,
    edit: impl FnOnce(&mut LocalWidgetData) -> io::Result<T>,
) -> io::Result<T> {
    let _lock = crate::settings::lock_settings_write(path)?;
    let mut data = load_from(path)?;
    let result = edit(&mut data)?;
    save_to_locked(path, &data)?;
    Ok(result)
}

fn save_to_locked(path: &Path, data: &LocalWidgetData) -> io::Result<()> {
    data.validate()?;
    let serialized = serde_json::to_vec_pretty(data)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if serialized.len() as u64 > MAX_DATA_BYTES {
        return Err(invalid_input(
            "local widget data exceeds the supported size",
        ));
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
        return Err("title cannot be empty");
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err("title exceeds the supported length");
    }
    Ok(())
}

fn validate_file_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty()
        || path.chars().count() > MAX_FILE_PATH_CHARS
        || path.chars().any(char::is_control)
    {
        return Err("file path is empty or exceeds the supported length");
    }
    if !Path::new(path).is_absolute() {
        return Err("file path must be absolute");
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
        _ => Err("clipboard content is empty, unsupported, or exceeds the supported length"),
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
        return Err("clipboard source name is invalid");
    }
    Ok(())
}

fn validate_record_id(id: u64, ids: &mut HashSet<u64>, max_id: &mut u64) -> io::Result<()> {
    if id == 0 || !ids.insert(id) {
        return Err(invalid_data(
            "local widget data has a duplicate or invalid identifier",
        ));
    }
    *max_id = (*max_id).max(id);
    Ok(())
}

fn remove_record<T>(records: &mut Vec<T>, id: u64, kind: &str) -> io::Result<()>
where
    T: HasId,
{
    let Some(index) = records.iter().position(|record| record.id() == id) else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{kind} not found"),
        ));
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

fn invalid_input(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn invalid_data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
#[path = "../tests/unit/local_widget_data_tests.rs"]
mod tests;
