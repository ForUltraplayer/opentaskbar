#![allow(
    clippy::case_sensitive_file_extension_comparisons,
    clippy::fn_params_excessive_bools
)]
use crate::dock::layout::*;

// ---------------------------------------------------------------------------
// Ordering (reference DockItemOrdering).
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContentItem {
    App(usize),
    Stack(usize),
    Widget(usize),
    Start,
    /// Background-apps group: pinned tray icons and the tray button. Its
    /// default place is the trailing group, just before the Recycle Bin.
    Tray,
}

/// The tray group moves only when it is the dragged item. It stays in place
/// while apps, stacks, or widgets are reordered around it.
pub(crate) fn can_reorder_content_item(source: ContentItem, candidate: ContentItem) -> bool {
    source == ContentItem::Tray || candidate != ContentItem::Tray
}

pub(crate) const KEYBOARD_FOCUS_MARGIN_DIPS: f32 = 2.0;
pub(crate) const KEYBOARD_FOCUS_STROKE_DIPS: f32 = 2.0;

/// Saved-order token of [`ContentItem::Tray`]. Distinct from the pinned
/// `"tray"` shell token, which `apply_pinned_groups` strips and re-appends.
pub(crate) const TRAY_GROUP_TOKEN: &str = "tray-group";

/// Whether the saved order leaves the background-apps group behind every
/// visible widget, in its classic trailing place. Mirrors `resolve_content_order`:
/// an unlisted group goes last, and unlisted widgets join before the group.
pub(crate) fn tray_group_trails<'a>(
    saved: &[String],
    widget_tokens: impl IntoIterator<Item = &'a String>,
) -> bool {
    let Some(tray) = saved
        .iter()
        .position(|token| token.trim().eq_ignore_ascii_case(TRAY_GROUP_TOKEN))
    else {
        return true;
    };
    widget_tokens.into_iter().all(|widget| {
        saved
            .iter()
            .position(|token| content_token_matches(token, widget))
            .is_none_or(|index| index < tray)
    })
}

#[derive(Clone, Debug)]
pub(crate) struct ContentCell {
    pub(crate) item: ContentItem,
    pub(crate) token: String,
    pub(crate) rect: crate::dock::DipRect,
    pub(crate) axis: DockAxis,
}

impl ContentCell {
    pub(crate) fn center(&self) -> f32 {
        let (start, end) = self.axis.main_span(self.rect);
        (start + end) * 0.5
    }
}

/// Geometry-only cell used on hot per-frame paths so layout never clones token strings.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlacedCell {
    pub(crate) item: ContentItem,
    pub(crate) rect: crate::dock::DipRect,
    pub(crate) axis: DockAxis,
}

impl PlacedCell {
    pub(crate) fn center(&self) -> f32 {
        let (start, end) = self.axis.main_span(self.rect);
        (start + end) * 0.5
    }
}

/// Resolves the next focusable content cell by its stable layout token.
/// Start and tray controls stay outside the content-strip keyboard sequence.
pub(crate) fn next_keyboard_focus_cell_index(
    cells: &[ContentCell],
    current_token: Option<&str>,
    reverse: bool,
) -> Option<usize> {
    let targets: Vec<usize> = cells
        .iter()
        .enumerate()
        .filter_map(|(index, cell)| {
            matches!(
                cell.item,
                ContentItem::App(_) | ContentItem::Stack(_) | ContentItem::Widget(_)
            )
            .then_some(index)
        })
        .collect();
    let current = current_token.and_then(|token| {
        targets
            .iter()
            .position(|&index| cells[index].token == token)
    });
    crate::dock::layout::keyboard_next_index(current, targets.len(), reverse)
        .and_then(|next| targets.get(next).copied())
}

fn token_payload<'a>(token: &'a str, prefix: &str) -> Option<&'a str> {
    let (head, tail) = token.split_at_checked(prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(tail)
}

fn order_aumid(token: &str) -> Option<&str> {
    token_payload(token, "aumid:").or_else(|| token_payload(token, "shell:AppsFolder\\"))
}

pub(crate) fn content_token_matches(a: &str, b: &str) -> bool {
    let a = a.trim();
    let b = b.trim();
    if opentaskbar_platform::pins::eq_ignore_unicode_case(a, b) {
        return true;
    }
    if let Some((a, b)) = token_payload(a, "widget:").zip(token_payload(b, "widget:")) {
        return widget_order_matches(a, b);
    }
    if let Some((a, b)) = order_aumid(a).zip(order_aumid(b)) {
        return a.eq_ignore_ascii_case(b);
    }
    // Legacy saved executable paths and running-slot keys identify the same app.
    match (token_payload(a, "exe:"), token_payload(b, "exe:")) {
        (Some(a), Some(b)) => exe_order_paths_match(a, b),
        (Some(path), None) => exe_order_paths_match(path, b),
        (None, Some(path)) => exe_order_paths_match(a, path),
        (None, None) => false,
    }
}

fn exe_order_paths_match(a: &str, b: &str) -> bool {
    opentaskbar_platform::pins::eq_ignore_unicode_case(a, b)
        || version_neutral_exe_path(a) == version_neutral_exe_path(b)
}

/// Lower-cased executable path with versioned install folders reduced to their
/// stable part. Self-updating and packaged apps move to a new folder on every
/// update (`app-1.0.9275`, `Name_1.2.3.0_x64__publisher`, `versions\2.2.3-hash`),
/// and the saved dock order must still recognize the same app afterwards. Only
/// folders change: the executable file name always has to match.
fn version_neutral_exe_path(path: &str) -> String {
    let path = path.trim().to_lowercase().replace('/', "\\");
    let Some((folders, file)) = path.rsplit_once('\\') else {
        return path;
    };
    let mut neutral: Vec<String> = folders.split('\\').map(version_neutral_folder).collect();
    neutral.push(file.to_owned());
    neutral.join("\\")
}

/// `app-1.0.9275` -> `app-*`; `claude_18.1.0_x64__pzs8` -> `claude_*__pzs8`;
/// `2.2.3-21a7b1f` -> `*`. A folder without a dotted version stays unchanged.
fn version_neutral_folder(folder: &str) -> String {
    let bytes = folder.as_bytes();
    let dotted_version = (1..bytes.len().saturating_sub(1)).find(|&dot| {
        bytes[dot] == b'.' && bytes[dot - 1].is_ascii_digit() && bytes[dot + 1].is_ascii_digit()
    });
    let Some(dot) = dotted_version else {
        return folder.to_owned();
    };
    let start = bytes[..dot]
        .iter()
        .rposition(|byte| !byte.is_ascii_digit())
        .map_or(0, |index| index + 1);
    let publisher = folder
        .rfind("__")
        .filter(|&index| index > dot)
        .map_or("", |index| &folder[index..]);
    format!("{}*{publisher}", &folder[..start])
}

/// The saved index an item binds to: its exact token, otherwise the most
/// recently recorded alias (e.g. the previous version of an updated app).
fn saved_order_position(saved: &[String], token: &str) -> Option<usize> {
    saved
        .iter()
        .position(|saved| saved.trim().eq_ignore_ascii_case(token.trim()))
        .or_else(|| {
            saved
                .iter()
                .rposition(|saved| content_token_matches(saved, token))
        })
}

/// Saved positions take precedence. Unlisted items join their natural neighbors
/// without moving any previously ordered item, even when categories are mixed.
fn resolve_content_order(cells: Vec<ContentCell>, saved: &[String]) -> Vec<ContentCell> {
    let (mut listed, unlisted): (Vec<_>, Vec<_>) = cells
        .into_iter()
        .map(|cell| (saved_order_position(saved, &cell.token), cell))
        .partition(|(position, _)| position.is_some());
    listed.sort_by_key(|(position, _)| *position);
    let mut ordered: Vec<ContentCell> = Vec::with_capacity(listed.len() + unlisted.len());
    ordered.extend(listed.into_iter().map(|(_, cell)| cell));
    for (_, cell) in unlisted {
        let position = match cell.item {
            ContentItem::App(_) => ordered
                .iter()
                .rposition(|cell| matches!(cell.item, ContentItem::App(_)))
                .map_or(0, |index| index + 1),
            ContentItem::Stack(_) => ordered
                .iter()
                .rposition(|cell| matches!(cell.item, ContentItem::Stack(_)))
                .or_else(|| {
                    ordered
                        .iter()
                        .rposition(|cell| matches!(cell.item, ContentItem::App(_)))
                })
                .map_or(0, |index| index + 1),
            ContentItem::Widget(_) => ordered
                .iter()
                .position(|cell| cell.item == ContentItem::Tray)
                .unwrap_or(ordered.len()),
            ContentItem::Start | ContentItem::Tray => ordered.len(),
        };
        ordered.insert(position, cell);
    }
    ordered
}

/// Preserve the available extent, spacing and reserved Start position while
/// resolving the one shared order used by rendering, input and magnification.
#[cfg(test)]
pub(crate) fn baseline_content_cells(
    mut cells: Vec<ContentCell>,
    saved: &[String],
) -> Vec<ContentCell> {
    if cells.len() < 2 || saved.is_empty() {
        return cells;
    }
    let axis = cells[0].axis;
    let mut cursor = axis.main_span(cells[0].rect).0;
    let gaps: Vec<f32> = cells
        .windows(2)
        .map(|pair| axis.main_span(pair[1].rect).0 - axis.main_span(pair[0].rect).1)
        .collect();
    let start = cells
        .iter()
        .position(|cell| cell.item == ContentItem::Start)
        .map(|index| (index, cells.remove(index)));
    cells = resolve_content_order(cells, saved);
    if let Some((index, cell)) = start {
        cells.insert(index, cell);
    }
    for (index, cell) in cells.iter_mut().enumerate() {
        let (main_start, main_end) = axis.main_span(cell.rect);
        let (cross_start, cross_end) = axis.cross_span(cell.rect);
        let main_size = main_end - main_start;
        cell.rect = axis.rect(cursor, cross_start, cursor + main_size, cross_end);
        cursor += main_size + gaps.get(index).copied().unwrap_or(0.0);
    }
    cells
}

/// Only identity and saved order determine the permutation. Keep geometry live:
/// widths, gaps and even the main axis can change between two frames.
#[derive(Default)]
pub(crate) struct ContentOrderCache {
    natural: Vec<(ContentItem, String)>,
    saved: Vec<String>,
    swaps: Vec<(usize, usize)>,
    gaps: Vec<f32>,
}

impl ContentOrderCache {
    pub(crate) fn place(&mut self, cells: &mut [ContentCell], saved: &[String]) {
        if cells.len() < 2 || saved.is_empty() {
            return;
        }
        if self.saved != saved
            || !self
                .natural
                .iter()
                .map(|(item, token)| (*item, token))
                .eq(cells.iter().map(|cell| (cell.item, &cell.token)))
        {
            self.rebuild(cells, saved);
        }
        let axis = cells[0].axis;
        let mut cursor = axis.main_span(cells[0].rect).0;
        self.gaps.clear();
        self.gaps.extend(
            cells
                .windows(2)
                .map(|pair| axis.main_span(pair[1].rect).0 - axis.main_span(pair[0].rect).1),
        );
        for &(a, b) in &self.swaps {
            cells.swap(a, b);
        }
        for (index, cell) in cells.iter_mut().enumerate() {
            let (main_start, main_end) = axis.main_span(cell.rect);
            let (cross_start, cross_end) = axis.cross_span(cell.rect);
            let main_size = main_end - main_start;
            cell.rect = axis.rect(cursor, cross_start, cursor + main_size, cross_end);
            cursor += main_size + self.gaps.get(index).copied().unwrap_or(0.0);
        }
    }

    /// Reorders `cells` in place using borrowed tokens so cache hits do zero
    /// `String` allocations.
    #[cfg(test)]
    pub(crate) fn place_placed(
        &mut self,
        cells: &mut [PlacedCell],
        tokens: &[&str],
        saved: &[String],
    ) {
        if cells.len() < 2 || saved.is_empty() {
            return;
        }
        self.place_by_token(cells, saved, |i, _| tokens[i]);
    }

    pub(crate) fn place_by_token<'a>(
        &mut self,
        cells: &mut [PlacedCell],
        saved: &[String],
        token_for: impl Fn(usize, ContentItem) -> &'a str,
    ) {
        if cells.len() < 2 || saved.is_empty() {
            return;
        }
        let tokens = cells
            .iter()
            .enumerate()
            .map(|(i, cell)| token_for(i, cell.item));
        if self.saved != saved
            || !self
                .natural
                .iter()
                .map(|(item, token)| (*item, token.as_str()))
                .eq(cells.iter().map(|cell| cell.item).zip(tokens.clone()))
        {
            let owned: Vec<ContentCell> = cells
                .iter()
                .zip(tokens)
                .map(|(cell, token)| ContentCell {
                    item: cell.item,
                    token: token.to_owned(),
                    rect: cell.rect,
                    axis: cell.axis,
                })
                .collect();
            self.rebuild(&owned, saved);
        }
        let axis = cells[0].axis;
        let mut cursor = axis.main_span(cells[0].rect).0;
        self.gaps.clear();
        self.gaps.extend(
            cells
                .windows(2)
                .map(|pair| axis.main_span(pair[1].rect).0 - axis.main_span(pair[0].rect).1),
        );
        for &(a, b) in &self.swaps {
            cells.swap(a, b);
        }
        for (index, cell) in cells.iter_mut().enumerate() {
            let (main_start, main_end) = axis.main_span(cell.rect);
            let (cross_start, cross_end) = axis.cross_span(cell.rect);
            let main_size = main_end - main_start;
            cell.rect = axis.rect(cursor, cross_start, cursor + main_size, cross_end);
            cursor += main_size + self.gaps.get(index).copied().unwrap_or(0.0);
        }
    }

    fn rebuild(&mut self, cells: &[ContentCell], saved: &[String]) {
        saved.clone_into(&mut self.saved);
        self.natural = cells
            .iter()
            .map(|cell| (cell.item, cell.token.clone()))
            .collect();
        self.swaps.clear();
        let mut items: Vec<_> = cells.iter().map(|cell| cell.item).collect();
        let mut ordered = cells.to_vec();
        let start = ordered
            .iter()
            .position(|cell| cell.item == ContentItem::Start)
            .map(|index| (index, ordered.remove(index)));
        ordered = resolve_content_order(ordered, saved);
        if let Some((index, cell)) = start {
            ordered.insert(index, cell);
        }
        // Indices distinguish multiple instances with identical persisted tokens.
        for (i, cell) in ordered.iter().enumerate() {
            if items[i] != cell.item
                && let Some(offset) = items[i + 1..].iter().position(|item| *item == cell.item)
            {
                let j = i + 1 + offset;
                items.swap(i, j);
                self.swaps.push((i, j));
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn ordered_content_cells(
    mut cells: Vec<ContentCell>,
    saved: &[String],
) -> Vec<ContentCell> {
    ContentOrderCache::default().place(&mut cells, saved);
    cells
}

/// Canonicalize visible aliases before applying the existing hidden-item-preserving
/// move policy. A no-op insertion also records newly visible items at their
/// resolved positions, e.g. before a pin changes its identity.
pub(crate) fn move_content_token(
    saved: &[String],
    visible: &[String],
    moved: &str,
    insertion: usize,
) -> Vec<String> {
    let saved: Vec<String> = saved
        .iter()
        .map(|token| {
            visible
                .iter()
                .find(|key| content_token_matches(token, key))
                .cloned()
                .unwrap_or_else(|| token.clone())
        })
        .collect();
    move_visible_item(&saved, visible, moved, insertion)
}

/// Reorders content around a trailing tray group without moving the tray
/// token out of its trailing position.
pub(crate) fn move_content_token_before_trailing_tray(
    saved: &[String],
    visible: &[String],
    moved: &str,
    insertion: usize,
) -> Vec<String> {
    let has_tray = saved
        .iter()
        .any(|token| token.eq_ignore_ascii_case(TRAY_GROUP_TOKEN));
    let mut order = move_content_token(saved, visible, moved, insertion);
    if has_tray && tray_group_trails(saved, visible.iter()) {
        order.retain(|token| !token.eq_ignore_ascii_case(TRAY_GROUP_TOKEN));
        order.push(TRAY_GROUP_TOKEN.to_owned());
    }
    order
}

pub const PINNED_LEAD_TOKENS: [&str; 4] = ["start", "search", "taskview", "notifications"];
pub const PINNED_TRAIL_TOKENS: [&str; 2] = ["tray", "bin"];

pub fn is_pinned_token(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    PINNED_LEAD_TOKENS
        .iter()
        .chain(PINNED_TRAIL_TOKENS.iter())
        .any(|t| lower == *t)
}

/// Insertion index with hysteresis to stop a drag from flickering between slots.
#[cfg(test)]
pub fn insertion_index(
    slots: &[(f32, f32)],
    pointer: f32,
    current_index: isize,
    hysteresis: f32,
) -> usize {
    if current_index < 0 || current_index as usize > slots.len() {
        let mut index = 0;
        for &(start, size) in slots {
            if pointer > start + size / 2.0 {
                index += 1;
            } else {
                break;
            }
        }
        return index;
    }
    let mut index = current_index as usize;
    while index < slots.len() && pointer > slots[index].0 + slots[index].1 / 2.0 + hysteresis {
        index += 1;
    }
    while index > 0 && pointer <= slots[index - 1].0 + slots[index - 1].1 / 2.0 - hysteresis {
        index -= 1;
    }
    index
}

/// Resolves the persisted placement. Settings written before the typed field
/// used `extra["StartPlacement"]` as a string; unknown values fall back to the
/// typed field instead of silently disabling the button.
pub fn normalized_start_placement(settings: &DockSettings) -> StartButtonPlacement {
    if let Some(raw) = settings
        .extra
        .get("StartPlacement")
        .and_then(|v| v.as_str())
    {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hidden" => return StartButtonPlacement::Hidden,
            "end" => return StartButtonPlacement::End,
            "inwidgets" => return StartButtonPlacement::InWidgets,
            "start" => return StartButtonPlacement::Start,
            _ => {}
        }
    }
    settings.start_placement
}

/// Resolves a shell-button toggle from its typed field (#184/#185): the typed
/// flag is authoritative when it turns the button OFF, while a legacy `extra`
/// key is still honoured when the typed value is left at its default `true`.
pub fn shell_button_enabled(settings: &DockSettings, typed: bool, legacy_key: &str) -> bool {
    if !typed {
        return false;
    }
    settings
        .extra
        .get(legacy_key)
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true)
}

pub fn show_search_button(settings: &DockSettings) -> bool {
    shell_button_enabled(settings, settings.show_search_button, "ShowSearchButton")
}

pub fn show_task_view_button(settings: &DockSettings) -> bool {
    shell_button_enabled(
        settings,
        settings.show_task_view_button,
        "ShowTaskViewButton",
    )
}

/// Rewrites the persisted order so pinned shell groups lead and trail the strip.
/// `End` / `InWidgets` move the Start token into the trailing (widget/tray)
/// group instead of leaving the setting ineffective at the head of the strip.
pub fn apply_pinned_groups(order: &[String], settings: &DockSettings) -> Vec<String> {
    let placement = normalized_start_placement(settings);
    let mut lead = Vec::new();
    if placement == StartButtonPlacement::Start {
        lead.push("start".to_owned());
    }
    if show_search_button(settings) {
        lead.push("search".to_owned());
    }
    if show_task_view_button(settings) {
        lead.push("taskview".to_owned());
    }
    if settings.show_notification_center_button {
        lead.push("notifications".to_owned());
    }

    let mut result = lead;
    result.extend(
        order
            .iter()
            .filter(|token| !is_pinned_token(token))
            .cloned(),
    );
    if placement == StartButtonPlacement::End {
        result.push("start".to_owned());
    }
    if settings.show_tray_button {
        result.push("tray".to_owned());
    }
    if settings.show_recycle_bin {
        result.push("bin".to_owned());
    }
    if placement == StartButtonPlacement::InWidgets {
        result.push("start".to_owned());
    }
    result
}

/// Applies a visible drag result to the saved order, keeping hidden items in place.
pub fn move_visible_item(
    saved_order: &[String],
    visible_order: &[String],
    moved_token: &str,
    insertion: usize,
) -> Vec<String> {
    let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mut visible: Vec<String> = Vec::new();
    for token in visible_order {
        if !visible.iter().any(|v| eq(v, token)) {
            visible.push(token.clone());
        }
    }
    let Some(from) = visible.iter().position(|v| eq(v, moved_token)) else {
        return saved_order.to_vec();
    };
    let mut destination = insertion.min(visible.len());
    if from < destination {
        destination -= 1;
    }
    let moved = visible.remove(from);
    visible.insert(destination, moved);

    // Saved visible items take the saved visible slots in their new order.
    // Items seen for the first time are inserted next to their visible
    // neighbor below instead of shifting every later item one slot on: that
    // shift pushed a newly opened app behind a hidden widget (e.g. Media while
    // no music plays), so the app later reappeared among the widgets.
    let (listed, unlisted): (Vec<&String>, Vec<&String>) = visible
        .iter()
        .partition(|token| saved_order.iter().any(|saved| eq(saved, token)));
    let is_unlisted = |token: &str| unlisted.iter().any(|new| eq(new, token));
    let mut result = Vec::with_capacity(saved_order.len() + unlisted.len());
    let mut next_listed = listed.into_iter();
    let mut seen: Vec<&String> = Vec::new();
    for token in saved_order {
        if seen.iter().any(|v| eq(v, token)) {
            continue;
        }
        seen.push(token);
        if visible.iter().any(|v| eq(v, token)) {
            if let Some(next) = next_listed.next() {
                result.push(next.clone());
            }
        } else {
            result.push(token.clone());
        }
    }

    let mut cursor: Option<usize> = None;
    for token in &visible {
        if !is_unlisted(token) {
            cursor = result.iter().position(|placed| eq(placed, token));
            continue;
        }
        let at = cursor.map_or_else(
            || {
                result
                    .iter()
                    .position(|placed| visible.iter().any(|v| eq(v, placed)))
                    .unwrap_or(result.len())
            },
            |index| index + 1,
        );
        result.insert(at, token.clone());
        cursor = Some(at);
    }
    result
}

// ---------------------------------------------------------------------------
// Drag & drop / stacks / tray identity.
// ---------------------------------------------------------------------------

/// Windows `CommandLineToArgvW`-compatible quoting (`BuildQuotedArguments`).
pub fn build_quoted_arguments(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() {
                "\"\"".to_owned()
            } else if !arg.contains([' ', '\t', '"']) {
                arg.clone()
            } else {
                let mut out = String::with_capacity(arg.len() + 2);
                out.push('"');
                let mut backslashes = 0usize;
                for ch in arg.chars() {
                    if ch == '\\' {
                        backslashes += 1;
                    } else if ch == '"' {
                        out.push_str(&"\\".repeat(backslashes * 2 + 1));
                        out.push('"');
                        backslashes = 0;
                    } else {
                        out.push_str(&"\\".repeat(backslashes));
                        out.push(ch);
                        backslashes = 0;
                    }
                }
                out.push_str(&"\\".repeat(backslashes * 2));
                out.push('"');
                out
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Dropping files onto the Recycle Bin icon deletes them; other drops are ignored.
pub fn drop_targets_recycle_bin(hit_bin: bool, paths: &[String]) -> bool {
    hit_bin && !paths.is_empty() && paths.iter().all(|p| !p.trim().is_empty())
}

#[cfg(test)]
/// Positions of the first `count` files in a `DockStack` 4-column / 2-row preview.
pub fn folder_stack_preview_cells(count: usize) -> Vec<(usize, usize)> {
    (0..count.min(8)).map(|i| (i % 4, i / 4)).collect()
}

#[cfg(test)]
pub fn stack_badge_text(new_items: usize) -> String {
    if new_items == 0 {
        String::new()
    } else {
        format!("+{new_items}")
    }
}

#[cfg(test)]
/// `MainWindow.Groups`: live member count shown on a group icon.
pub fn group_live_count(members: &[String], running_executables: &[String]) -> usize {
    members
        .iter()
        .filter(|member| {
            running_executables
                .iter()
                .any(|exe| exe.eq_ignore_ascii_case(member))
        })
        .count()
}

pub fn group_reorder(order: &[String], from: usize, to: usize) -> Vec<String> {
    let mut order = order.to_vec();
    if from >= order.len() || to >= order.len() {
        return order;
    }
    let item = order.remove(from);
    order.insert(to, item);
    order
}

/// Partial/incomplete downloads must not appear in folder stacks.
pub fn is_stack_visible_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !(lower.ends_with(".crdownload") || lower.ends_with(".part") || lower.starts_with('~'))
}

// ---------------------------------------------------------------------------
// Auto-hide / hover / keyboard policy helpers.
// ---------------------------------------------------------------------------

/// Shared `CubicEase.EaseOut` curve re-exported from `opentaskbar_design::tokens`.
pub use opentaskbar_design::tokens::cubic_ease_out;

#[cfg(test)]
pub fn cubic_ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// `RevealedGuardTimer` decision core (`DockAutoHideController.ShouldHide`).
pub fn revealed_guard_should_hide(
    mode: AutoHideMode,
    pointer_over_dock: bool,
    pointer_at_edge: bool,
    overlap: bool,
    shell_menu_open: bool,
    interaction_locked: bool,
    win_key_grace_active: bool,
) -> bool {
    if mode == AutoHideMode::Disabled
        || pointer_over_dock
        || pointer_at_edge
        || shell_menu_open
        || interaction_locked
        || win_key_grace_active
    {
        return false;
    }
    match mode {
        AutoHideMode::Always => true,
        AutoHideMode::Smart => overlap,
        AutoHideMode::Disabled | AutoHideMode::Unknown => false,
    }
}

pub fn keyboard_next_index(current: Option<usize>, len: usize, reverse: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match current {
        None => Some(if reverse { len - 1 } else { 0 }),
        Some(i) if reverse && i > 0 => Some(i - 1),
        Some(i) if !reverse && i + 1 < len => Some(i + 1),
        Some(_) => None,
    }
}

pub fn escape_closes_transient(flyout_open: bool, stack_open: bool, island_expanded: bool) -> bool {
    flyout_open || stack_open || island_expanded
}

/// Escape cancels a dock item gesture only while a drag of any kind is active
/// or armed; otherwise it keeps its ordinary transient-closing behaviour.
pub const fn escape_cancels_drag(any_drag_active: bool) -> bool {
    any_drag_active
}

/// One-shot latch read by the activation branches: a release reported after an
/// Escape-cancelled gesture must not launch, open, resize or persist anything.
#[cfg(test)]
pub const fn click_after_drag_cancel(suppress: bool) -> bool {
    !suppress
}

/// Index of the first Escape keystroke in `vks`, bounded to `max` steps. Used by
/// the pure routing policy to collapse a multi-key burst to one Escape edge.
#[cfg(test)]
pub fn first_escape_keydown(vks: &[u16], escape_vk: u16, max: usize) -> Option<usize> {
    vks.iter().take(max).position(|&vk| vk == escape_vk)
}

/// True when `hwnd` was created on the calling thread. A `WH_KEYBOARD_LL` hook
/// runs on the installing thread, which is the dock UI thread, so same-thread
/// HWNDs are exactly the dock windows it must not duplicate a local Escape for.
pub const fn keyboard_escape_owns_foreground(
    foreground_thread: u32,
    current_thread: u32,
    foreground_pid: u32,
    current_pid: u32,
) -> bool {
    foreground_thread != 0 && foreground_thread == current_thread && foreground_pid == current_pid
}

/// Routing decision for the dedicated Escape `WH_KEYBOARD_LL` hook: forward a
/// real (non-injected) Escape key-down. System key-down (Alt+Esc) is included;
/// keys held with the Windows/Ctrl modifier are left to the shell.
pub const fn keyboard_escape_should_route(
    vk_down: bool,
    injected: bool,
    vk: u32,
    escape_vk: u32,
    win_down: bool,
    ctrl_down: bool,
) -> bool {
    vk_down && !injected && vk == escape_vk && !win_down && !ctrl_down
}

/// What pointer reconciliation after a modal interaction must do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerReconcile {
    /// Nothing tracked: no hover and no armed leave notification.
    None,
    /// The pointer is elsewhere: run the leave path (clears hover and tracking).
    Leave,
    /// The pointer is still over the dock but `TME_LEAVE` is one-shot and may
    /// have been consumed while a modal loop owned the window procedure:
    /// re-arm it so the next real leave is delivered.
    RearmTracking,
}

/// `WM_MOUSELEAVE` can be swallowed by a modal flyout or context menu holding
/// the dock state. Without recovery, `tracking_mouse` stays set forever and
/// auto-hide treats the dock as permanently busy. This decides the recovery.
#[must_use]
pub const fn reconcile_pointer_action(
    has_hover: bool,
    tracking: bool,
    pointer_elsewhere: bool,
) -> PointerReconcile {
    if pointer_elsewhere && (has_hover || tracking) {
        PointerReconcile::Leave
    } else if tracking {
        PointerReconcile::RearmTracking
    } else {
        PointerReconcile::None
    }
}

pub use opentaskbar_ui::layout::themed_full_width_active;
