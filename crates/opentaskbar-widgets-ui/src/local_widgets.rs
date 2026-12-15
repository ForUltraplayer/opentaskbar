use std::io;
use std::path::PathBuf;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::local_widget_data::{
    ClipboardEntryContent, ClipboardHistoryEntry, LocalWidgetData, QuickNote, QuickNoteDraft,
    TodoTask, load_from, update_from,
};

use opentaskbar_ui::flyout::{BarTone, ClipboardItemKind, FlyoutBlock, FlyoutButton, FlyoutSpec};

pub const NOTE_NEW_ID: u32 = 1;
pub const NOTE_TITLE_ID: u32 = 2;
pub const NOTE_BODY_ID: u32 = 3;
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
pub const TASK_ADD_ID: u32 = 1;
pub const TASK_COMPLETE_ID: u32 = 2;
pub const TASK_DELETE_ID: u32 = 3;
pub const TASK_CONFIRM_DELETE_ID: u32 = 4;
pub const TASK_CANCEL_DELETE_ID: u32 = 5;
pub const TASK_RETRY_ID: u32 = 6;
pub const TASK_ROW_BASE: u32 = 1_000;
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
    Ready(LocalWidgetData),
    Failed,
}

pub struct LocalWidgetStore {
    path: PathBuf,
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
            path,
            state: StoreState::NotLoaded,
        }
    }

    pub fn ensure_loaded(&mut self) {
        if !matches!(self.state, StoreState::NotLoaded) {
            return;
        }
        match load_from(&self.path) {
            Ok(data) => self.state = StoreState::Ready(data),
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
            StoreState::Ready(data) => Some(data),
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
        if matches!(self.state, StoreState::Failed) {
            return Err(io::Error::other("local widget data is unavailable"));
        }
        // Load-modify-save under the core cross-process write lock
        // (`update_from`): a snapshot held in memory must never overwrite a
        // record another window persisted after it was loaded. The closure
        // hands back the persisted copy so the in-memory state is published
        // only after the write succeeds.
        let edit_failed = std::cell::Cell::new(false);
        let outcome = update_from(&self.path, |data| match update(data) {
            Ok(result) => Ok((result, data.clone())),
            Err(error) => {
                edit_failed.set(true);
                Err(error)
            }
        });
        let (result, persisted) = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                if !edit_failed.get() {
                    log_store_failure("save", &error);
                }
                return Err(error);
            }
        };
        self.state = StoreState::Ready(persisted);
        Ok(result)
    }
}

#[derive(Default)]
pub struct QuickNotesView {
    pub selected_id: Option<u64>,
    pub creating: bool,
    pub title: String,
    pub body: String,
    pub dirty: bool,
    pub confirm_delete_id: Option<u64>,
    pub confirm_discard: bool,
    pub message_key: Option<&'static str>,
}

#[derive(Default)]
pub struct TodoView {
    pub selected_id: Option<u64>,
    pub confirm_delete_id: Option<u64>,
    pub message_key: Option<&'static str>,
}

#[derive(Default)]
pub struct FileDropView {
    pub confirm_clear: bool,
    pub message: Option<String>,
}

#[derive(Default)]
pub struct ClipboardHistoryView {
    pub search: String,
    pub confirm_clear: bool,
    pub message_key: Option<&'static str>,
    /// Currently expanded image entry id when the user clicks a thumbnail in the strip.
    pub enlarged_image_id: Option<u64>,
    /// Entry id briefly highlighted as copied.
    pub copied_entry_id: Option<u64>,
    /// Bounded per-flyout-session RAM-limited thumbnail cache; dropped on flyout close
    /// and cleared immediately on delete/clear/disable.
    thumb_cache: std::cell::RefCell<crate::clipboard_cache::ClipboardThumbnailCache>,
}

impl ClipboardHistoryView {
    pub fn evict_cached_image(&self, entry_id: u64) {
        self.thumb_cache.borrow_mut().remove(entry_id);
    }

    pub fn clear_cache(&self) {
        self.thumb_cache.borrow_mut().clear();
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
    let count = notes.len();
    let count_label = localized_count(count, "QuickNotesCountOne", "QuickNotesCountMany");
    let mut blocks = vec![FlyoutBlock::HeroHeader {
        glyph: 0xE70B,
        glyph_color: opentaskbar_design::active_palette(is_dark).widget_accent,
        title: loc::t("WidgetQuickNotes"),
        subtitle: Some(count_label),
        right_value: None,
    }];
    blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
        NOTE_NEW_ID,
        loc::t("QuickNotesNew"),
        true,
    )]));

    let selected = view
        .selected_id
        .and_then(|id| notes.iter().find(|note| note.id == id).copied());
    if view.creating || selected.is_some() {
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::TextInput {
            id: NOTE_TITLE_ID,
            label: loc::t("QuickNotesTitle"),
            value: view.title.clone(),
            numeric: false,
            password: false,
            min: 0.0,
            max: 0.0,
        });
        blocks.push(FlyoutBlock::TextArea {
            id: NOTE_BODY_ID,
            label: loc::t("QuickNotesBody"),
            value: view.body.clone(),
            max_chars: opentaskbar_core::local_widget_data::MAX_NOTE_BODY_CHARS,
        });
        if view.confirm_discard {
            blocks.push(FlyoutBlock::Note(loc::t("QuickNotesDiscardConfirm")));
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(NOTE_CONFIRM_DISCARD_ID, loc::t("QuickNotesDiscard"), true)
                    .with_glyph(0xE74D),
                FlyoutButton::new(NOTE_CANCEL_DISCARD_ID, loc::t("Cancel"), false)
                    .with_glyph(0xE711),
            ]));
        } else if let Some(delete_id) = view.confirm_delete_id {
            if let Some(note) = notes.iter().find(|note| note.id == delete_id) {
                blocks.push(FlyoutBlock::Note(loc::t_fmt(
                    "QuickNotesDeleteConfirm",
                    &[&note.title],
                )));
                blocks.push(FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(NOTE_CONFIRM_DELETE_ID, loc::t("ThemePackDelete"), true)
                        .with_glyph(0xE74D),
                    FlyoutButton::new(NOTE_CANCEL_DELETE_ID, loc::t("Cancel"), false)
                        .with_glyph(0xE711),
                ]));
            }
        } else if view.dirty {
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(NOTE_SAVE_ID, loc::t("AiUsageApiKeySave"), true),
                FlyoutButton::new(NOTE_DISCARD_ID, loc::t("QuickNotesDiscard"), false)
                    .with_glyph(0xE74D),
            ]));
        } else if selected.is_some() {
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(NOTE_SAVE_ID, loc::t("AiUsageApiKeySave"), true),
                FlyoutButton::new(
                    NOTE_PIN_ID,
                    loc::t(if selected.is_some_and(|note| note.pinned) {
                        "QuickNotesUnpin"
                    } else {
                        "QuickNotesPin"
                    }),
                    false,
                ),
                FlyoutButton::new(NOTE_DELETE_ID, loc::t("ThemePackDelete"), false)
                    .with_glyph(0xE74D),
            ]));
        } else {
            blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
                NOTE_SAVE_ID,
                loc::t("AiUsageApiKeySave"),
                true,
            )]));
        }
        if let Some(key) = view.message_key {
            blocks.push(FlyoutBlock::Note(loc::t(key)));
        }
    } else if notes.is_empty() {
        blocks.push(FlyoutBlock::Note(loc::t("QuickNotesEmpty")));
    }

    if !notes.is_empty() {
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::Note(loc::t("QuickNotesRecent")));
        for (index, note) in notes.iter().enumerate() {
            if Some(note.id) == view.selected_id {
                continue;
            }
            let subtitle = if note.body.is_empty() {
                None
            } else {
                Some(note_preview(&note.body))
            };
            blocks.push(FlyoutBlock::ActionRow {
                id: NOTE_ROW_BASE + index as u32,
                title: note.title.clone(),
                subtitle,
                badge: note.pinned.then(|| loc::t("QuickNotesPinned")),
                icon: None,
                destructive: false,
            });
        }
    }
    FlyoutSpec {
        atmosphere: None,
        title: String::new(),
        subtitle: None,
        width_dips: 352.0,
        blocks,
    }
}

pub fn todo_spec(store: &LocalWidgetStore, view: &TodoView, is_dark: bool) -> FlyoutSpec {
    if store.failed() {
        return failed_store_spec("WidgetTodo", TASK_RETRY_ID);
    }
    let tasks = store.data().map(ordered_tasks).unwrap_or_default();
    let total = tasks.len();
    let completed = tasks.iter().filter(|task| task.completed).count();
    let count_label = localized_count(total, "TodoTaskCountOne", "TodoTaskCountMany");
    let mut blocks = vec![FlyoutBlock::HeroHeader {
        glyph: 0xE8FB,
        glyph_color: opentaskbar_design::active_palette(is_dark).widget_accent,
        title: loc::t("WidgetTodo"),
        subtitle: Some(count_label),
        right_value: Some(if total == 0 {
            String::new()
        } else {
            format!("{completed}/{total}")
        }),
    }];
    if total > 0 {
        blocks.push(FlyoutBlock::ProgressBar {
            label: loc::t("TodoProgress"),
            value_text: format!("{completed}/{total}"),
            ratio: completed as f32 / total as f32,
            tone: BarTone::Accent,
        });
    }
    blocks.push(FlyoutBlock::TextInput {
        id: TASK_ADD_ID,
        label: loc::t("TodoAddPlaceholder"),
        value: String::new(),
        numeric: false,
        password: false,
        min: 0.0,
        max: 0.0,
    });

    if tasks.is_empty() {
        blocks.push(FlyoutBlock::Note(loc::t("TodoEmpty")));
    } else {
        blocks.push(FlyoutBlock::Separator);
        for (index, task) in tasks.iter().enumerate() {
            let selected = Some(task.id) == view.selected_id;
            blocks.push(FlyoutBlock::ActionRow {
                id: TASK_ROW_BASE + index as u32,
                title: task.title.clone(),
                subtitle: Some(loc::t(if selected {
                    "TodoSelected"
                } else if task.completed {
                    "TodoCompleted"
                } else {
                    "TodoMarkComplete"
                })),
                badge: task.completed.then(|| loc::t("TodoCompleted")),
                icon: None,
                destructive: false,
            });
        }
        if let Some(task) = view
            .selected_id
            .and_then(|id| tasks.iter().find(|task| task.id == id).copied())
        {
            if let Some(delete_id) = view.confirm_delete_id {
                if delete_id == task.id {
                    blocks.push(FlyoutBlock::Note(loc::t_fmt(
                        "TodoDeleteConfirm",
                        &[&task.title],
                    )));
                    blocks.push(FlyoutBlock::ButtonBar(vec![
                        FlyoutButton::new(TASK_CONFIRM_DELETE_ID, loc::t("ThemePackDelete"), true)
                            .with_glyph(0xE74D),
                        FlyoutButton::new(TASK_CANCEL_DELETE_ID, loc::t("Cancel"), false)
                            .with_glyph(0xE711),
                    ]));
                }
            } else {
                blocks.push(FlyoutBlock::ButtonBar(vec![
                    FlyoutButton::new(
                        TASK_COMPLETE_ID,
                        loc::t(if task.completed {
                            "TodoMarkIncomplete"
                        } else {
                            "TodoMarkComplete"
                        }),
                        true,
                    ),
                    FlyoutButton::new(TASK_DELETE_ID, loc::t("ThemePackDelete"), false),
                ]));
            }
        }
    }
    if let Some(key) = view.message_key {
        blocks.push(FlyoutBlock::Note(loc::t(key)));
    }
    FlyoutSpec {
        atmosphere: None,
        title: String::new(),
        subtitle: None,
        width_dips: 352.0,
        blocks,
    }
}

fn format_file_drop_size(path: &str) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.is_dir() {
        return None;
    }
    let bytes = meta.len();
    if bytes < 1024 {
        Some(format!("{bytes} B"))
    } else if bytes < 1024 * 1024 {
        Some(format!("{:.1} KB", bytes as f64 / 1024.0))
    } else if bytes < 1024 * 1024 * 1024 {
        Some(format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0)))
    } else {
        Some(format!(
            "{:.2} GB",
            bytes as f64 / (1024.0 * 1024.0 * 1024.0)
        ))
    }
}

pub fn file_drop_spec(store: &LocalWidgetStore, view: &FileDropView, is_dark: bool) -> FlyoutSpec {
    if store.failed() {
        return failed_store_spec("WidgetFileDrop", FILE_DROP_RETRY_ID);
    }
    let data = store.data();
    let entries = data.map(ordered_file_drop_entries).unwrap_or_default();
    let blue = if is_dark {
        (0xa6, 0xcb, 0xff)
    } else {
        opentaskbar_design::active_palette(false).widget_blue
    };
    let mut blocks = vec![
        FlyoutBlock::PanelHeader {
            glyph: 0xE8B7,
            glyph_color: blue,
            title: loc::t("WidgetFileDrop"),
            subtitle: None,
            action_id: None,
            action_glyph: None,
            action_active: false,
        },
        FlyoutBlock::DropZone {
            id: FILE_DROP_ZONE_ID,
            label: loc::t("FileDropDropOrChoose"),
        },
    ];
    if !entries.is_empty() {
        blocks.push(FlyoutBlock::Spacer(6.0));
        let remove_label = loc::t("FileDropRemove");
        for (index, entry) in entries.iter().enumerate() {
            blocks.push(FlyoutBlock::FileReferenceRow {
                entry: (**entry).clone(),
                id: FILE_DROP_ROW_BASE + index as u32,
                remove_id: FILE_DROP_REMOVE_BASE + index as u32,
                title: file_drop_display_name(&entry.path),
                size_label: format_file_drop_size(&entry.path),
                remove_label: Some(remove_label.clone()),
            });
        }
        blocks.push(FlyoutBlock::Spacer(8.0));
        if view.confirm_clear {
            blocks.push(FlyoutBlock::Note(loc::t("FileDropClearConfirm")));
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(FILE_DROP_CONFIRM_CLEAR_ID, loc::t("FileDropClear"), true)
                    .with_glyph(0xE74D),
                FlyoutButton::new(FILE_DROP_CANCEL_CLEAR_ID, loc::t("Cancel"), false)
                    .with_glyph(0xE711),
            ]));
            blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
                FILE_DROP_OPEN_FOLDER_ID,
                loc::t("OpenFolderInExplorer"),
                false,
            )]));
        } else {
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(FILE_DROP_CLEAR_ID, loc::t("FileDropClear"), false)
                    .with_glyph(0xE74D),
                FlyoutButton::new(
                    FILE_DROP_OPEN_FOLDER_ID,
                    loc::t("OpenFolderInExplorer"),
                    false,
                ),
            ]));
        }
    }
    if let Some(message) = &view.message {
        blocks.push(FlyoutBlock::Note(message.clone()));
    }
    FlyoutSpec {
        atmosphere: None,
        title: String::new(),
        subtitle: None,
        width_dips: 360.0,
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
        return loc::t("ClipboardUnknownSource");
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
    let blue = if is_dark {
        (0xa6, 0xcb, 0xff)
    } else {
        opentaskbar_design::active_palette(false).widget_blue
    };
    let entries = store
        .data()
        .map(ordered_clipboard_entries)
        .unwrap_or_default();
    let count = entries.len();
    let count_label = localized_clipboard_count(count);
    let mut blocks = Vec::new();
    if !collection_enabled {
        view.clear_cache();
        blocks.push(FlyoutBlock::Paragraph(loc::t("ClipboardConsentQuestion")));
        blocks.push(FlyoutBlock::Paragraph(loc::t("ClipboardConsentBody")));
        blocks.push(FlyoutBlock::Paragraph(loc::t(
            "ClipboardProtectedFormatsNotice",
        )));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(CLIPBOARD_CANCEL_CLEAR_ID, loc::t("ClipboardKeepOff"), false),
            FlyoutButton::new(CLIPBOARD_ENABLE_ID, loc::t("ClipboardEnableHistory"), true),
        ]));
        return FlyoutSpec {
            atmosphere: None,
            title: loc::t("WidgetClipboard"),
            subtitle: Some(count_label),
            width_dips: 308.0,
            blocks,
        };
    }
    blocks.push(FlyoutBlock::PanelHeader {
        glyph: 0xE77F,
        glyph_color: blue,
        title: loc::t("WidgetClipboard"),
        subtitle: None,
        action_id: None,
        action_glyph: None,
        action_active: false,
    });
    if view.confirm_clear {
        blocks.push(FlyoutBlock::Note(loc::t("ClipboardClearConfirm")));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(CLIPBOARD_CONFIRM_CLEAR_ID, loc::t("ClipboardClear"), true)
                .with_glyph(0xE74D),
            FlyoutButton::new(CLIPBOARD_CANCEL_CLEAR_ID, loc::t("Cancel"), false)
                .with_glyph(0xE711),
        ]));
    } else {
        blocks.push(FlyoutBlock::TextInput {
            id: CLIPBOARD_SEARCH_ID,
            label: format!("\u{E721}{}", loc::t("DropdownSearchPlaceholder")),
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
        view.thumb_cache.borrow_mut().retain_ids(&live_image_ids);

        if image_entries.is_empty() && text_entries.is_empty() {
            if has_entries && !view.search.trim().is_empty() {
                blocks.push(FlyoutBlock::Note(loc::t("SearchNoResults")));
            } else {
                blocks.push(FlyoutBlock::EmptyState {
                    glyph: 0xE77F,
                    label: loc::t("DetailClipboardNoHistory"),
                    detail: Some(loc::t("DetailClipboardCopyHint")),
                });
            }
        } else {
            if !image_entries.is_empty() {
                let mut cache = view.thumb_cache.borrow_mut();
                let mut enlarged_pixels = None;
                let strip_items = image_entries
                    .iter()
                    .enumerate()
                    .map(|(index, (entry, b64))| {
                        let source = clean_source_app_label(entry.source_app.as_deref());
                        let decoded = cache.get_or_decode(entry.id, b64);
                        let (label, thumbnail) = match decoded {
                            Some(thumb) => {
                                if view.enlarged_image_id == Some(entry.id) {
                                    enlarged_pixels = Some(std::sync::Arc::new((
                                        thumb.icon.width,
                                        thumb.icon.height,
                                        thumb.icon.bgra.clone(),
                                    )));
                                }
                                (
                                    format!("{source} · {}×{}", thumb.orig_w, thumb.orig_h),
                                    Some(thumb.icon),
                                )
                            }
                            None => (format!("{source} · {}", loc::t("ClipboardImage")), None),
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
                blocks.push(FlyoutBlock::Note(format!(
                    "{} ({})",
                    loc::t("ClipboardImage"),
                    image_entries.len()
                )));
                blocks.push(FlyoutBlock::ImageStrip(strip_items));
                if let Some(pixels) = enlarged_pixels {
                    blocks.push(FlyoutBlock::Image {
                        glyph: 0xE91B,
                        path: None,
                        pixels: Some(pixels),
                        size_dips: 160.0,
                        centered: true,
                    });
                    blocks.push(FlyoutBlock::ButtonBar(vec![
                        FlyoutButton::new(
                            CLIPBOARD_ENLARGED_COPY_ID,
                            loc::t("ClipboardCopyImage"),
                            true,
                        )
                        .with_glyph(0xE8C8),
                        FlyoutButton::new(CLIPBOARD_ENLARGED_CLOSE_ID, loc::t("Cancel"), false),
                    ]));
                }
            }
            if !text_entries.is_empty() {
                if !image_entries.is_empty() {
                    blocks.push(FlyoutBlock::Spacer(6.0));
                }
                blocks.push(FlyoutBlock::Note(format!(
                    "{} ({})",
                    loc::t("ClipboardText"),
                    text_entries.len()
                )));
            }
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
                let copied = view.copied_entry_id == Some(entry.id);
                blocks.push(FlyoutBlock::ClipboardItemRow {
                    id: CLIPBOARD_COPY_BASE + index as u32,
                    pin_id: CLIPBOARD_PIN_BASE + index as u32,
                    delete_id: CLIPBOARD_DELETE_BASE + index as u32,
                    open_id,
                    kind,
                    text: if copied {
                        loc::t("ClipboardCopied")
                    } else {
                        clipboard_entry_preview(entry)
                    },
                    meta: None,
                    pinned: entry.pinned,
                    copied_feedback: copied,
                });
            }
        }
        if has_entries {
            blocks.push(FlyoutBlock::Spacer(8.0));
            blocks.push(FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(CLIPBOARD_CLEAR_ID, loc::t("ClipboardClear"), false)
                    .with_glyph(0xE74D),
            ]));
        }
    }
    if let Some(message) = view.message_key {
        blocks.push(FlyoutBlock::Note(loc::t(message)));
    }
    FlyoutSpec {
        atmosphere: None,
        title: String::new(),
        subtitle: None,
        width_dips: 360.0,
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
        return ("!".to_owned(), loc::t("LocalWidgetDataError"), true);
    }
    if !collection_enabled {
        return ("—".to_owned(), loc::t("DetailClipboardPaused"), false);
    }
    let Some(data) = store.data() else {
        return ("—".to_owned(), loc::t("WidgetDetailStatus"), false);
    };
    let entries = ordered_clipboard_entries(data);
    let count = localized_clipboard_count(entries.len());
    let subtitle = entries.first().map_or_else(
        || loc::t("DetailClipboardNoHistory"),
        |entry| {
            format!(
                "{} · {}",
                loc::t("ClipboardLastCopied"),
                clipboard_entry_kind_label(&entry.content)
            )
        },
    );
    (count, subtitle, false)
}

fn clipboard_entry_matches(entry: &ClipboardHistoryEntry, search: &str) -> bool {
    let search = search.trim();
    if search.is_empty() {
        return true;
    }
    let search = search.to_lowercase();
    entry
        .source_app
        .as_deref()
        .is_some_and(|source| source.to_lowercase().contains(&search))
        || match &entry.content {
            ClipboardEntryContent::Text(text) => text.to_lowercase().contains(&search),
            ClipboardEntryContent::PngBase64(_) => {
                loc::t("ClipboardImage").to_lowercase().contains(&search)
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
        ClipboardEntryContent::PngBase64(_) => loc::t("ClipboardImage"),
    }
}

fn clipboard_entry_kind_label(content: &ClipboardEntryContent) -> String {
    match content {
        ClipboardEntryContent::Text(text)
            if text.starts_with("https://") || text.starts_with("http://") =>
        {
            loc::t("ClipboardLink")
        }
        ClipboardEntryContent::Text(_) => loc::t("ClipboardText"),
        ClipboardEntryContent::PngBase64(_) => loc::t("ClipboardImage"),
    }
}

fn localized_clipboard_count(count: usize) -> String {
    let key = if count == 1 {
        "ClipboardClipCountOne"
    } else {
        "ClipboardClipCountMany"
    };
    loc::t_fmt(key, &[&count.to_string()])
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
        return ("!".to_owned(), loc::t("LocalWidgetDataError"), true);
    }
    let Some(data) = store.data() else {
        return ("—".to_owned(), loc::t("WidgetDetailStatus"), false);
    };
    match widget_id {
        "quicknotes" => {
            let notes = ordered_notes(data);
            if show_note_title && let Some(pinned) = notes.iter().find(|note| note.pinned) {
                (
                    short_label(&pinned.title, 18),
                    localized_count(notes.len(), "QuickNotesCountOne", "QuickNotesCountMany"),
                    false,
                )
            } else if notes.is_empty() {
                ("—".to_owned(), loc::t("QuickNotesEmpty"), false)
            } else {
                (
                    notes.len().to_string(),
                    localized_count(notes.len(), "QuickNotesCountOne", "QuickNotesCountMany"),
                    false,
                )
            }
        }
        "todo" => {
            let tasks = data.tasks();
            if tasks.is_empty() {
                ("—".to_owned(), loc::t("TodoEmpty"), false)
            } else {
                let completed = tasks.iter().filter(|task| task.completed).count();
                (
                    format!("{completed}/{}", tasks.len()),
                    loc::t("WidgetTodo"),
                    false,
                )
            }
        }
        "filedrop" => {
            let count = data.file_drop_entries().len();
            if count == 0 {
                ("—".to_owned(), loc::t("FileDropEmpty"), false)
            } else {
                (
                    count.to_string(),
                    localized_count(count, "FileDropCountOne", "FileDropCountMany"),
                    false,
                )
            }
        }
        _ => ("—".to_owned(), String::new(), false),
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
        title: loc::t(title_key),
        subtitle: None,
        width_dips: 320.0,
        blocks: vec![
            FlyoutBlock::Note(loc::t("LocalWidgetDataError")),
            FlyoutBlock::ButtonBar(vec![
                FlyoutButton::new(retry_id, loc::t("LocalWidgetRetry"), true).with_glyph(0xE72C),
            ]),
        ],
    }
}

fn localized_count(count: usize, one_key: &str, many_key: &str) -> String {
    if count == 1 {
        loc::t(one_key)
    } else {
        loc::t_fmt(many_key, &[&count.to_string()])
    }
}

fn note_preview(body: &str) -> String {
    let mut preview: String = body.chars().take(180).collect();
    if body.chars().count() > 180 {
        preview.push('…');
    }
    preview
}

fn short_label(text: &str, max_chars: usize) -> String {
    let mut value: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        value.push('…');
    }
    value
}

fn file_drop_display_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| loc::t("FileDropFolderName"))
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
