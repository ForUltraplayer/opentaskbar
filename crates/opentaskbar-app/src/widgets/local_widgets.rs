use std::io;
use std::path::PathBuf;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::local_widget_data::{
    ClipboardEntryContent, ClipboardHistoryEntry, LocalWidgetData, QuickNote, QuickNoteDraft,
    TodoTask, load_from, update_from,
};

use crate::ui::flyout::FlyoutButton;
use crate::ui::flyout::{BarTone, FlyoutBlock, FlyoutSpec};

pub(crate) const NOTE_NEW_ID: u32 = 1;
pub(crate) const NOTE_TITLE_ID: u32 = 2;
pub(crate) const NOTE_BODY_ID: u32 = 3;
pub(crate) const NOTE_SAVE_ID: u32 = 4;
pub(crate) const NOTE_PIN_ID: u32 = 5;
pub(crate) const NOTE_DELETE_ID: u32 = 6;
pub(crate) const NOTE_CONFIRM_DELETE_ID: u32 = 7;
pub(crate) const NOTE_CANCEL_DELETE_ID: u32 = 8;
pub(crate) const NOTE_RETRY_ID: u32 = 9;
pub(crate) const NOTE_DISCARD_ID: u32 = 10;
pub(crate) const NOTE_CONFIRM_DISCARD_ID: u32 = 11;
pub(crate) const NOTE_CANCEL_DISCARD_ID: u32 = 12;
pub(crate) const NOTE_ROW_BASE: u32 = 100;
pub(crate) const TASK_ADD_ID: u32 = 1;
pub(crate) const TASK_COMPLETE_ID: u32 = 2;
pub(crate) const TASK_DELETE_ID: u32 = 3;
pub(crate) const TASK_CONFIRM_DELETE_ID: u32 = 4;
pub(crate) const TASK_CANCEL_DELETE_ID: u32 = 5;
pub(crate) const TASK_RETRY_ID: u32 = 6;
pub(crate) const TASK_ROW_BASE: u32 = 1_000;
pub(crate) const FILE_DROP_ZONE_ID: u32 = 1;
pub(crate) const FILE_DROP_CLEAR_ID: u32 = 2;
pub(crate) const FILE_DROP_CONFIRM_CLEAR_ID: u32 = 3;
pub(crate) const FILE_DROP_CANCEL_CLEAR_ID: u32 = 4;
pub(crate) const FILE_DROP_OPEN_FOLDER_ID: u32 = 5;
pub(crate) const FILE_DROP_RETRY_ID: u32 = 6;
pub(crate) const FILE_DROP_ROW_BASE: u32 = 3_000;
pub(crate) const FILE_DROP_REMOVE_BASE: u32 = 4_000;
pub(crate) const CLIPBOARD_ENABLE_ID: u32 = 1;
pub(crate) const CLIPBOARD_CLEAR_ID: u32 = 2;
pub(crate) const CLIPBOARD_CONFIRM_CLEAR_ID: u32 = 3;
pub(crate) const CLIPBOARD_CANCEL_CLEAR_ID: u32 = 4;
pub(crate) const CLIPBOARD_SEARCH_ID: u32 = 5;
pub(crate) const CLIPBOARD_RETRY_ID: u32 = 6;
pub(crate) const CLIPBOARD_COPY_BASE: u32 = 1_000;
pub(crate) const CLIPBOARD_PIN_BASE: u32 = 2_000;

#[derive(Default)]
enum StoreState {
    #[default]
    NotLoaded,
    Ready(LocalWidgetData),
    Failed,
}

pub(crate) struct LocalWidgetStore {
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

    pub(crate) fn ensure_loaded(&mut self) {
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

    pub(crate) fn retry(&mut self) {
        self.state = StoreState::NotLoaded;
        self.ensure_loaded();
    }

    pub(crate) fn unload(&mut self) {
        self.state = StoreState::NotLoaded;
    }

    pub(crate) fn data(&self) -> Option<&LocalWidgetData> {
        match &self.state {
            StoreState::Ready(data) => Some(data),
            StoreState::NotLoaded | StoreState::Failed => None,
        }
    }

    pub(crate) fn failed(&self) -> bool {
        matches!(self.state, StoreState::Failed)
    }

    pub(crate) fn transact<T>(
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
pub(crate) struct QuickNotesView {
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
pub(crate) struct TodoView {
    pub selected_id: Option<u64>,
    pub confirm_delete_id: Option<u64>,
    pub message_key: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct FileDropView {
    pub confirm_clear: bool,
    pub message: Option<String>,
}

const MAX_CLIPBOARD_B64_BYTES: usize = 11 * 1024 * 1024;
const MAX_CLIPBOARD_PNG_BYTES: usize = 8 * 1024 * 1024;
const MAX_CLIPBOARD_IMAGE_DIM: u32 = 4096;
const MAX_CLIPBOARD_IMAGE_PIXELS: u64 = 16_777_216;
const CLIPBOARD_PREVIEW_CACHE_CAP: usize = 8;
const CLIPBOARD_PREVIEW_MAX_EDGE: u32 = 144;

#[derive(Clone)]
struct ClipboardDecodedImage {
    icon: crate::ui::flyout::FlyoutIcon,
    preview: Option<std::sync::Arc<(u32, u32, Vec<u8>)>>,
    orig_w: u32,
    orig_h: u32,
}

#[derive(Default)]
pub(crate) struct ClipboardHistoryView {
    pub search: String,
    pub confirm_clear: bool,
    pub message_key: Option<&'static str>,
    /// Bounded per-flyout-session decoded image cache; dropped automatically on flyout close.
    image_cache: std::cell::RefCell<std::collections::HashMap<u64, Option<ClipboardDecodedImage>>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileDropAddSummary {
    pub added: usize,
    pub duplicates: usize,
    pub limit_reached: bool,
}

pub(crate) fn quick_notes_spec(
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
        glyph_color: crate::design::active_palette(is_dark).widget_accent,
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

pub(crate) fn todo_spec(store: &LocalWidgetStore, view: &TodoView, is_dark: bool) -> FlyoutSpec {
    if store.failed() {
        return failed_store_spec("WidgetTodo", TASK_RETRY_ID);
    }
    let tasks = store.data().map(ordered_tasks).unwrap_or_default();
    let total = tasks.len();
    let completed = tasks.iter().filter(|task| task.completed).count();
    let count_label = localized_count(total, "TodoTaskCountOne", "TodoTaskCountMany");
    let mut blocks = vec![FlyoutBlock::HeroHeader {
        glyph: 0xE8FB,
        glyph_color: crate::design::active_palette(is_dark).widget_accent,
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

pub(crate) fn file_drop_spec(
    store: &LocalWidgetStore,
    view: &FileDropView,
    is_dark: bool,
) -> FlyoutSpec {
    if store.failed() {
        return failed_store_spec("WidgetFileDrop", FILE_DROP_RETRY_ID);
    }
    let data = store.data();
    let entries = data.map(ordered_file_drop_entries).unwrap_or_default();
    let count_label = localized_count(entries.len(), "FileDropCountOne", "FileDropCountMany");
    let mut blocks = vec![FlyoutBlock::HeroHeader {
        glyph: 0xE8B7,
        glyph_color: crate::design::active_palette(is_dark).widget_accent,
        title: loc::t("WidgetFileDrop"),
        subtitle: Some(count_label),
        right_value: None,
    }];
    blocks.push(FlyoutBlock::DropZone {
        id: FILE_DROP_ZONE_ID,
        label: loc::t("FileDropDropHere"),
    });
    if entries.is_empty() {
        blocks.push(FlyoutBlock::Note(loc::t("FileDropEmpty")));
    } else {
        for (index, entry) in entries.iter().enumerate() {
            blocks.push(FlyoutBlock::FileReferenceRow {
                id: FILE_DROP_ROW_BASE + index as u32,
                remove_id: FILE_DROP_REMOVE_BASE + index as u32,
                title: file_drop_display_name(&entry.path),
            });
        }
        blocks.push(FlyoutBlock::Separator);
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
        width_dips: 440.0,
        blocks,
    }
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

fn decode_clipboard_image_bounded(
    b64: &str,
    include_preview: bool,
) -> Option<ClipboardDecodedImage> {
    use base64::Engine as _;
    use std::io::Cursor;

    if b64.is_empty() || b64.len() > MAX_CLIPBOARD_B64_BYTES {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    if bytes.len() > MAX_CLIPBOARD_PNG_BYTES {
        return None;
    }
    // Validate PNG header dimensions before allocating any full pixel buffer.
    let (orig_w, orig_h) =
        image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Png)
            .into_dimensions()
            .ok()?;
    if orig_w == 0
        || orig_h == 0
        || orig_w > MAX_CLIPBOARD_IMAGE_DIM
        || orig_h > MAX_CLIPBOARD_IMAGE_DIM
        || u64::from(orig_w) * u64::from(orig_h) > MAX_CLIPBOARD_IMAGE_PIXELS
    {
        return None;
    }
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?;
    let thumb = img
        .resize_to_fill(24, 24, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let mut icon_bgra = Vec::with_capacity(thumb.as_raw().len());
    for px in thumb.as_raw().as_chunks::<4>().0 {
        icon_bgra.push(px[2]);
        icon_bgra.push(px[1]);
        icon_bgra.push(px[0]);
        icon_bgra.push(px[3]);
    }
    let preview = include_preview.then(|| {
        let scaled = img
            .thumbnail(CLIPBOARD_PREVIEW_MAX_EDGE, CLIPBOARD_PREVIEW_MAX_EDGE)
            .to_rgba8();
        let mut premul_bgra = Vec::with_capacity(scaled.as_raw().len());
        for px in scaled.as_raw().as_chunks::<4>().0 {
            let a = u16::from(px[3]);
            let r = ((u16::from(px[0]) * a + 127) / 255) as u8;
            let g = ((u16::from(px[1]) * a + 127) / 255) as u8;
            let b = ((u16::from(px[2]) * a + 127) / 255) as u8;
            premul_bgra.push(b);
            premul_bgra.push(g);
            premul_bgra.push(r);
            premul_bgra.push(px[3]);
        }
        std::sync::Arc::new((scaled.width(), scaled.height(), premul_bgra))
    });
    Some(ClipboardDecodedImage {
        icon: crate::ui::flyout::FlyoutIcon {
            width: thumb.width(),
            height: thumb.height(),
            bgra: icon_bgra,
        },
        preview,
        orig_w,
        orig_h,
    })
}

fn cached_clipboard_image(
    view: &ClipboardHistoryView,
    entry_id: u64,
    b64: &str,
    include_preview: bool,
) -> Option<ClipboardDecodedImage> {
    if let Some(hit) = view.image_cache.borrow().get(&entry_id)
        && (!include_preview || hit.as_ref().is_none_or(|d| d.preview.is_some()))
    {
        return hit.clone();
    }
    let decoded = decode_clipboard_image_bounded(b64, include_preview);
    let mut cache = view.image_cache.borrow_mut();
    if cache.len() >= CLIPBOARD_PREVIEW_CACHE_CAP && !cache.contains_key(&entry_id) {
        cache.clear();
    }
    cache.insert(entry_id, decoded.clone());
    decoded
}

pub(crate) fn clipboard_history_spec(
    store: &LocalWidgetStore,
    view: &ClipboardHistoryView,
    collection_enabled: bool,
    _is_dark: bool,
) -> FlyoutSpec {
    if store.failed() {
        return failed_store_spec("WidgetClipboard", CLIPBOARD_RETRY_ID);
    }
    let entries = store
        .data()
        .map(ordered_clipboard_entries)
        .unwrap_or_default();
    let count = entries.len();
    let count_label = localized_clipboard_count(count);
    let mut blocks = Vec::new();
    if !collection_enabled {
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
            width_dips: 360.0,
            blocks,
        };
    }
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
            label: loc::t("DropdownSearchPlaceholder"),
            value: view.search.clone(),
            numeric: false,
            password: false,
            min: 0.0,
            max: 0.0,
        });
        let has_entries = !entries.is_empty();
        let filtered = entries
            .into_iter()
            .filter(|entry| clipboard_entry_matches(entry, &view.search))
            .take(12)
            .collect::<Vec<_>>();
        if filtered.is_empty() {
            if has_entries && !view.search.trim().is_empty() {
                blocks.push(FlyoutBlock::Note(loc::t("SearchNoResults")));
            } else {
                blocks.push(FlyoutBlock::Note(loc::t("DetailClipboardNoHistory")));
                blocks.push(FlyoutBlock::Paragraph(loc::t("DetailClipboardCopyHint")));
            }
        } else {
            let mut featured_preview: Option<std::sync::Arc<(u32, u32, Vec<u8>)>> = None;
            let mut row_blocks = Vec::with_capacity(filtered.len());
            for (index, entry) in filtered.iter().enumerate() {
                let (title, icon) = match &entry.content {
                    ClipboardEntryContent::PngBase64(b64) => {
                        let source = clean_source_app_label(entry.source_app.as_deref());
                        let want_preview = featured_preview.is_none();
                        if let Some(decoded) =
                            cached_clipboard_image(view, entry.id, b64, want_preview)
                        {
                            if featured_preview.is_none() {
                                featured_preview = decoded.preview;
                            }
                            (
                                format!("{source} · {}×{}", decoded.orig_w, decoded.orig_h),
                                Some(decoded.icon),
                            )
                        } else {
                            (format!("{source} · {}", loc::t("ClipboardImage")), None)
                        }
                    }
                    ClipboardEntryContent::Text(_) => (clipboard_entry_preview(entry), None),
                };
                row_blocks.push(FlyoutBlock::AppRow {
                    id: CLIPBOARD_COPY_BASE + index as u32,
                    identity: None,
                    title,
                    icon,
                    pin_id: CLIPBOARD_PIN_BASE + index as u32,
                    pinned: entry.pinned,
                    stop_id: None,
                    close_id: None,
                });
            }
            if let Some(preview_pixels) = featured_preview {
                blocks.push(FlyoutBlock::Image {
                    glyph: 0xE91B,
                    path: None,
                    pixels: Some(preview_pixels),
                    size_dips: 112.0,
                    centered: true,
                });
            }
            blocks.extend(row_blocks);
        }
        if has_entries {
            blocks.push(FlyoutBlock::Separator);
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
        title: loc::t("WidgetClipboard"),
        subtitle: Some(count_label),
        width_dips: 360.0,
        blocks,
    }
}

pub(crate) fn open_clipboard_history_spec(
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

pub(crate) fn ordered_clipboard_entries(data: &LocalWidgetData) -> Vec<&ClipboardHistoryEntry> {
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

pub(crate) fn clipboard_entry_at(
    store: &LocalWidgetStore,
    index: usize,
    search: &str,
) -> io::Result<(u64, ClipboardEntryContent, bool)> {
    let data = store
        .data()
        .ok_or_else(|| io::Error::other("local widget data is unavailable"))?;
    ordered_clipboard_entries(data)
        .into_iter()
        .filter(|entry| clipboard_entry_matches(entry, search))
        .nth(index)
        .map(|entry| (entry.id, entry.content.clone(), entry.pinned))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "clipboard_entry_not_found"))
}

pub(crate) fn clipboard_history_chip_text(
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

pub(crate) fn add_file_drop_references(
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

pub(crate) fn ordered_notes(data: &LocalWidgetData) -> Vec<&QuickNote> {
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

pub(crate) fn ordered_tasks(data: &LocalWidgetData) -> Vec<&TodoTask> {
    let mut tasks: Vec<_> = data.tasks().iter().collect();
    tasks.sort_by(|left, right| {
        left.completed
            .cmp(&right.completed)
            .then_with(|| left.created_at_unix_ms.cmp(&right.created_at_unix_ms))
            .then_with(|| left.id.cmp(&right.id))
    });
    tasks
}

pub(crate) fn ordered_file_drop_entries(
    data: &LocalWidgetData,
) -> Vec<&opentaskbar_core::local_widget_data::FileDropEntry> {
    data.file_drop_entries().iter().rev().collect()
}

pub(crate) fn file_drop_path_at(store: &LocalWidgetStore, index: usize) -> io::Result<String> {
    let data = store
        .data()
        .ok_or_else(|| io::Error::other("local widget data is unavailable"))?;
    ordered_file_drop_entries(data)
        .get(index)
        .map(|entry| entry.path.clone())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "file_reference_not_found"))
}

pub(crate) fn file_drop_path_error_key(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::NotFound => "FileDropMissing",
        io::ErrorKind::PermissionDenied => "FileDropAccessError",
        io::ErrorKind::Other => "LocalWidgetDataError",
        _ => "FileDropAccessError",
    }
}

pub(crate) fn file_drop_data_error_key(error: &io::Error) -> &'static str {
    if error.kind() == io::ErrorKind::InvalidInput {
        "FileDropAccessError"
    } else {
        error_key(error)
    }
}

pub(crate) fn local_widget_chip_text(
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

pub(crate) fn default_note_id(store: &LocalWidgetStore) -> Option<u64> {
    ordered_notes(store.data()?).first().map(|note| note.id)
}

pub(crate) fn default_task_id(store: &LocalWidgetStore) -> Option<u64> {
    ordered_tasks(store.data()?).first().map(|task| task.id)
}

pub(crate) fn select_note(store: &LocalWidgetStore, view: &mut QuickNotesView, id: u64) {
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

pub(crate) fn restore_note_draft(store: &LocalWidgetStore, view: &mut QuickNotesView) {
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

pub(crate) fn persist_note_draft(
    store: &mut LocalWidgetStore,
    view: &QuickNotesView,
) -> io::Result<()> {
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

pub(crate) fn current_unix_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(u128::from(u64::MAX)) as u64
        })
}

pub(crate) fn error_key(error: &io::Error) -> &'static str {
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
