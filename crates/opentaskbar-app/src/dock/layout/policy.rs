// Legacy lint debt in this module; new code must satisfy the workspace lints.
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

pub(crate) const KEYBOARD_FOCUS_MARGIN_DIPS: f32 = 2.0;
pub(crate) const KEYBOARD_FOCUS_STROKE_DIPS: f32 = 2.0;

/// Saved-order token of [`ContentItem::Tray`]. Distinct from the pinned
/// `"tray"` shell token, which `apply_pinned_groups` strips and re-appends.
pub(crate) const TRAY_GROUP_TOKEN: &str = "tray-group";

/// Whether the saved order leaves the background-apps group behind every
/// visible widget, in its classic trailing place. Mirrors `resolve_content_order`:
/// an unlisted group goes last, and unlisted widgets join before the group.
pub(crate) fn tray_group_trails(saved: &[String], widget_tokens: &[String]) -> bool {
    let Some(tray) = saved
        .iter()
        .position(|token| token.trim().eq_ignore_ascii_case(TRAY_GROUP_TOKEN))
    else {
        return true;
    };
    widget_tokens.iter().all(|widget| {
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
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    if let Some((a, b)) = token_payload(a, "widget:").zip(token_payload(b, "widget:")) {
        return widget_order_matches(a, b);
    }
    if let Some((a, b)) = order_aumid(a).zip(order_aumid(b)) {
        return a.eq_ignore_ascii_case(b);
    }
    // Legacy saved executable paths and running-slot keys identify the same app.
    if let Some(path) = token_payload(a, "exe:") {
        return path.eq_ignore_ascii_case(b);
    }
    token_payload(b, "exe:").is_some_and(|path| path.eq_ignore_ascii_case(a))
}

/// Saved positions take precedence. Unlisted items join their natural neighbors
/// without moving any previously ordered item, even when categories are mixed.
fn resolve_content_order(mut cells: Vec<ContentCell>, saved: &[String]) -> Vec<ContentCell> {
    let mut ordered = Vec::with_capacity(cells.len());
    for token in saved {
        if let Some(index) = cells
            .iter()
            .position(|cell| content_token_matches(token, &cell.token))
        {
            ordered.push(cells.remove(index));
        }
    }
    for cell in cells {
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
pub(crate) fn ordered_content_cells(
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

pub const PINNED_LEAD_TOKENS: [&str; 3] = ["start", "search", "taskview"];
pub const PINNED_TRAIL_TOKENS: [&str; 2] = ["tray", "bin"];

pub fn is_pinned_token(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    PINNED_LEAD_TOKENS
        .iter()
        .chain(PINNED_TRAIL_TOKENS.iter())
        .any(|t| lower == *t)
}

/// Insertion index with hysteresis to stop a drag from flickering between slots.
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

/// How far a non-dragged item slides aside to open the landing slot.
pub fn slide_for(item: usize, dragged: usize, insertion_index: usize, dragged_size: f32) -> f32 {
    if item == dragged {
        return 0.0;
    }
    let destination = if insertion_index > dragged {
        insertion_index - 1
    } else {
        insertion_index
    };
    if item > dragged && item <= destination {
        return -dragged_size;
    }
    if item < dragged && item >= destination {
        return dragged_size;
    }
    0.0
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

    let visible_set: Vec<String> = visible_order.to_vec();
    let mut result = Vec::with_capacity(saved_order.len() + visible.len());
    let mut seen: Vec<String> = Vec::new();
    let mut next_visible = 0;
    for token in saved_order {
        if seen.iter().any(|v| eq(v, token)) {
            continue;
        }
        seen.push(token.clone());
        if visible_set.iter().any(|v| eq(v, token)) {
            if next_visible < visible.len() {
                result.push(visible[next_visible].clone());
                next_visible += 1;
            }
        } else {
            result.push(token.clone());
        }
    }
    while next_visible < visible.len() {
        result.push(visible[next_visible].clone());
        next_visible += 1;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayPinKeyKind {
    Guid,
    Uid,
    Path,
    Wildcard,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayPinKey {
    pub kind: TrayPinKeyKind,
    pub value: String,
}

/// Parses the `TrayPinIdentity` string form (`guid:{...}`, `uid:42|{GUID}`,
/// `path:C:\...`, `path:*TrayIcon*`).
pub fn parse_tray_pin_key(raw: &str) -> TrayPinKey {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix("guid:") {
        return TrayPinKey {
            kind: TrayPinKeyKind::Guid,
            value: rest.trim().to_ascii_lowercase(),
        };
    }
    if let Some(rest) = raw.strip_prefix("uid:") {
        return TrayPinKey {
            kind: TrayPinKeyKind::Uid,
            value: rest.trim().to_owned(),
        };
    }
    if let Some(rest) = raw.strip_prefix("path:") {
        let value = rest.trim();
        return TrayPinKey {
            kind: if value.contains('*') {
                TrayPinKeyKind::Wildcard
            } else {
                TrayPinKeyKind::Path
            },
            value: value.to_ascii_lowercase(),
        };
    }
    TrayPinKey {
        kind: TrayPinKeyKind::Path,
        value: raw.to_ascii_lowercase(),
    }
}

/// Wildcard pin keys (`|*...*|` in reference) compare by glob segment.
pub fn tray_pin_matches(key: &TrayPinKey, guid: &str, uid: u32, path: &str) -> bool {
    match key.kind {
        TrayPinKeyKind::Guid => key.value == guid.to_ascii_lowercase(),
        TrayPinKeyKind::Uid => key.value.split('|').any(|part| part == uid.to_string()),
        TrayPinKeyKind::Path => path.to_ascii_lowercase() == key.value,
        TrayPinKeyKind::Wildcard => {
            let pattern = key.value.trim_matches('*').to_ascii_lowercase();
            !pattern.is_empty() && path.to_ascii_lowercase().contains(&pattern)
        }
    }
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

/// `CubicEase.EaseOut` / `EaseInOut` as plain functions.
/// `t` is clamped to `0..=1`; NaN counts as the start of the animation.
pub fn cubic_ease_out(t: f32) -> f32 {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    1.0 - (1.0 - t).powi(3)
}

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
pub const fn click_after_drag_cancel(suppress: bool) -> bool {
    !suppress
}

/// Order restored after a cancelled content-order drag. Cancellation never
/// commits the previewed order, so the pre-drag order is returned unchanged.
pub fn cancel_state_after_drag<T: Clone>(begin_order: &[T]) -> Vec<T> {
    begin_order.to_vec()
}

/// Index of the first Escape keystroke in `vks`, bounded to `max` steps. Used by
/// the pure routing policy to collapse a multi-key burst to one Escape edge.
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

#[cfg(test)]
/// Where focus goes after a flyout/stack closes (reference focus-return handling).
pub fn focus_return_target(flyout_open: bool, dock_item: Option<usize>) -> Option<usize> {
    if flyout_open { dock_item } else { None }
}

/// A slider capture keeps the hover panel open even when the pointer leaves briefly.
pub fn hover_panel_stays_open(
    intent_elapsed_ms: u64,
    pointer_valid: bool,
    slider_captured: bool,
    suppressed: bool,
) -> bool {
    if suppressed || intent_elapsed_ms < HOVER_INTENT_MS {
        return false;
    }
    pointer_valid || slider_captured
}

pub fn themed_full_width_active(settings: &DockSettings) -> bool {
    settings.dock_width_mode == opentaskbar_core::settings::DockWidthMode::Fill
        || settings.dock_shell_style == opentaskbar_core::settings::DockShellStyle::FullWidthBar
}
