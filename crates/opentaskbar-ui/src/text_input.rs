//! Text entry helpers for in-app UI surfaces.
//!
//! `TextInput` delegates layout and painting to the wrapped element
//! (usually a stateful `Div`), then registers the owning
//! entity as the active IME/text handler for the frame. Character input, IME composition
//! and paste are handled by the platform; the entity supplies the buffer via
//! `EntityInputHandler`.
//!
//! The shared editing primitives below ([`prev_grapheme_boundary`],
//! [`next_grapheme_boundary`], [`selection_slices`], [`byte_range_for_utf16`]) and the
//! keystroke core behind `apply_keystroke_at` are the one implementation every in-app
//! field uses (Settings key handlers and the native C2 `TextInput` flyout block), so
//! UTF-16 selections, clipping and grapheme deletion cannot drift between surfaces.

use std::ops::Range;

#[cfg(feature = "gpui")]
use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    Window, div, prelude::*, px, rgba,
};

#[cfg(feature = "gpui")]
pub struct TextInput<T, D>
where
    T: EntityInputHandler,
    D: Element,
{
    inner: D,
    focus: FocusHandle,
    view: Entity<T>,
}

#[cfg(feature = "gpui")]
impl<T, D> TextInput<T, D>
where
    T: EntityInputHandler,
    D: Element,
{
    pub fn new(inner: D, focus: FocusHandle, view: Entity<T>) -> Self {
        Self { inner, focus, view }
    }
}

#[cfg(feature = "gpui")]
impl<T, D> Element for TextInput<T, D>
where
    T: EntityInputHandler,
    D: Element,
{
    type RequestLayoutState = D::RequestLayoutState;
    type PrepaintState = D::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner
            .prepaint(id, inspector_id, bounds, request_layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(
            id,
            inspector_id,
            bounds,
            request_layout,
            prepaint,
            window,
            cx,
        );
        window.handle_input(
            &self.focus,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
    }
}

/// Full caret-blink cycle honouring Windows accessibility preferences.
///
/// `None` means the user disabled caret blinking or client-area animations; callers
/// then draw a steady caret. The result is read per focused render, not cached or
/// polled, so no timer runs while the field is unfocused.
#[must_use]
pub fn caret_blink_period() -> Option<std::time::Duration> {
    if !crate::win32::client_area_animations_enabled() {
        return None;
    }
    crate::win32::caret_blink_period()
}

/// Whether the caret is in its visible half of the blink cycle.
#[must_use]
pub fn caret_phase(elapsed: std::time::Duration, period: std::time::Duration) -> bool {
    let period_ms = period.as_millis();
    if period_ms == 0 {
        return true;
    }
    elapsed.as_millis() % period_ms < period_ms / 2
}

/// Shared 1 px caret for settings text fields.
///
/// The caret is only constructed while its field is focused, so the animation stops
/// with focus. Reduced-motion/disabled caret blinking renders a steady caret instead.
#[cfg(feature = "gpui")]
pub fn blinking_caret(id: impl Into<ElementId>, color: u32, focused: bool) -> AnyElement {
    blinking_caret_sized(id, color, focused, 13.0)
}

/// Shared 1 px caret scaled to the active field font height (UF-018).
#[cfg(feature = "gpui")]
pub fn blinking_caret_sized(
    id: impl Into<ElementId>,
    color: u32,
    focused: bool,
    font_size: f32,
) -> AnyElement {
    if !focused {
        return div().w(px(0.0)).h(px(0.0)).into_any_element();
    }
    let height = (font_size * 1.2).max(13.0);
    let caret = div()
        .flex_shrink_0()
        .w(px(1.0))
        .h(px(height))
        .bg(rgba(color));
    match caret_blink_period() {
        Some(period) => caret
            .with_animation(id, Animation::new(period).repeat(), |caret, phase| {
                caret.opacity(if phase < 0.5 { 1.0 } else { 0.0 })
            })
            .into_any_element(),
        None => caret.into_any_element(),
    }
}

/// Single-line text with its UTF-16 selection highlighted and a blinking caret
/// at the active edge (the end of a selection, the caret otherwise).
///
/// Shared by the hand-built in-app fields so selection painting, clipping and
/// caret placement stay identical across Settings surfaces.
#[cfg(feature = "gpui")]
#[allow(clippy::too_many_arguments)]
pub fn selected_text_line(
    caret_id: impl Into<ElementId>,
    text: &str,
    selection: Range<usize>,
    focused: bool,
    font_size: f32,
    text_color: u32,
    selection_color: u32,
) -> AnyElement {
    let dir = crate::direction::direction();
    selected_text_line_directed(
        caret_id,
        text,
        selection,
        focused,
        font_size,
        text_color,
        selection_color,
        dir,
    )
}

/// Direction-explicit variant of [`selected_text_line`].
///
/// Uses `flex_row_reverse` when `dir` is RTL so the visual order of
/// before/selection/after spans matches right-to-left reading order, and scales
/// the caret height to the field font size.
#[cfg(feature = "gpui")]
#[allow(clippy::too_many_arguments)]
pub fn selected_text_line_directed(
    caret_id: impl Into<ElementId>,
    text: &str,
    selection: Range<usize>,
    focused: bool,
    font_size: f32,
    text_color: u32,
    selection_color: u32,
    dir: crate::direction::Direction,
) -> AnyElement {
    let caret_id = caret_id.into();
    let (before, selected, after) = selection_slices(text, selection);
    let span = |content: &str| {
        div()
            .whitespace_nowrap()
            .text_size(px(font_size))
            .text_color(rgba(text_color))
            .child(content.to_owned())
    };
    let mut row = div()
        .flex()
        .when(dir.is_rtl(), gpui::Styled::flex_row_reverse)
        .items_center()
        .overflow_hidden()
        .child(span(before));
    if selected.is_empty() {
        if focused {
            row = row.child(blinking_caret_sized(caret_id, text_color, true, font_size));
        }
    } else {
        row = row
            .child(span(selected).bg(rgba(selection_color)))
            .when(focused, |row| {
                row.child(blinking_caret_sized(caret_id, text_color, true, font_size))
            });
    }
    row.child(span(after)).into_any_element()
}

/// Shared capacity for both in-app text entry engines (GPUI Settings and the C2 flyout).
pub const MAX_TEXT_CHARS: usize = 64;

/// Byte offset of a UTF-16 code-unit offset, rounded down to a character boundary.
///
/// Windows text services report UTF-16 offsets; slicing a `str` with one that
/// lands inside a surrogate pair would panic, so callers always get a valid
/// boundary at or before the requested offset.
#[must_use]
pub fn byte_index_for_utf16(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        if units + ch.len_utf16() > offset {
            return index;
        }
        units += ch.len_utf16();
    }
    text.len()
}

/// Byte range of a UTF-16 range: the start rounds down, the end rounds up, so
/// a range can never split a character (and is never inverted).
#[must_use]
pub fn byte_range_for_utf16(text: &str, range: Range<usize>) -> Range<usize> {
    let start = byte_index_for_utf16(text, range.start);
    if range.end <= range.start {
        return start..start;
    }
    // Round the end up: an offset inside a surrogate pair covers the whole character.
    let mut units = 0;
    let mut end = text.len();
    for (index, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units >= range.end {
            end = index + ch.len_utf8();
            break;
        }
    }
    start..end.max(start)
}

/// UTF-16 code-unit offset of a byte offset (clamped to a character boundary).
#[must_use]
pub fn utf16_index_for_byte(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    text[..byte].encode_utf16().count()
}

/// Re-exported single source of truth for UAX #29 GB9c-aware grapheme clusters.
pub use opentaskbar_core::text::{
    grapheme_boundaries, grapheme_count, is_bidi_control, mask_secret_graphemes,
    next_grapheme_boundary, normalize_decimal_digit, prev_grapheme_boundary, sanitize_input_text,
    truncate_graphemes,
};

/// Clamps a UTF-16 selection to `text`, keeping `start <= end`.
#[must_use]
pub fn clamp_selection(text: &str, selection: Range<usize>) -> Range<usize> {
    let len = text.encode_utf16().count();
    let start = selection.start.min(len);
    let end = selection.end.clamp(start, len);
    start..end
}

/// The text before, inside and after a UTF-16 selection.
///
/// Painting a selection (and placing the caret) from the same split keeps the
/// highlight and the edit target in agreement on every surface.
#[must_use]
pub fn selection_slices(text: &str, selection: Range<usize>) -> (&str, &str, &str) {
    let range = byte_range_for_utf16(text, clamp_selection(text, selection));
    let (start, end) = (range.start, range.end);
    (&text[..start], &text[start..end], &text[end..])
}

/// Single source of truth for numeric character acceptance. A sign is only legal
/// at the start and a decimal separator only once, so `"--5"` / `"1.2.3"` can
/// never become an unparsable committed value.
#[must_use]
pub fn is_numeric_char(ch: char, buffer: &str) -> bool {
    if normalize_decimal_digit(ch).is_some() {
        return true;
    }
    match ch {
        '-' => buffer.is_empty(),
        '.' => !buffer.is_empty() && !buffer.ends_with('-') && !buffer.contains('.'),
        _ => false,
    }
}

/// Appends one printable character, enforcing the shared grapheme limit.
/// Returns `true` when the buffer changed.
pub fn push_char(buffer: &mut String, ch: char, numeric: bool, max_chars: usize) -> bool {
    if ch.is_control() || is_bidi_control(ch) || grapheme_count(buffer) >= max_chars {
        return false;
    }
    let ch = if numeric {
        let Some(digit) = normalize_decimal_digit(ch).or(Some(ch)) else {
            return false;
        };
        if !is_numeric_char(digit, buffer) {
            return false;
        }
        digit
    } else {
        ch
    };
    buffer.push(ch);
    true
}

/// Clamps a numeric buffer to `min..=max`, normalizing integral values (`5.0` → `5`).
///
/// A reversed or non-finite bound is normalized instead of panicking: custom
/// widget manifests may contain `min > max`, and `f64::clamp` panics in that case.
pub fn normalize_numeric(buffer: &mut String, min: f64, max: f64) {
    let Ok(value) = buffer.parse::<f64>() else {
        return;
    };
    let value = if min.is_finite() && max.is_finite() {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        value.clamp(lo, hi)
    } else {
        value
    };
    *buffer = if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    };
}

/// Clamps and moves a UTF-16 selection by one grapheme or to the line edges.
///
/// `extend` keeps the opposite edge anchored (Shift+arrow); without it the
/// selection collapses to the moved caret. The returned range never exceeds
/// `text` and never splits a surrogate pair.
#[must_use]
pub fn moved_selection(
    text: &str,
    selection: Range<usize>,
    key: &str,
    extend: bool,
) -> Range<usize> {
    moved_selection_directed(text, selection, key, extend, crate::direction::direction())
}

/// Direction-aware visual-order caret movement (TR-AR-002 / RTL-006).
///
/// In RTL contexts `"left"` moves forward in logical text and `"right"` moves
/// backward so physical arrow keys match visual movement.
#[must_use]
pub fn moved_selection_directed(
    text: &str,
    selection: Range<usize>,
    key: &str,
    extend: bool,
    dir: crate::direction::Direction,
) -> Range<usize> {
    let key = if dir.is_rtl() {
        match key {
            "left" => "right",
            "right" => "left",
            other => other,
        }
    } else {
        key
    };
    let selection = clamp_selection(text, selection);
    let (sel_start, sel_end) = (selection.start, selection.end);
    let start = byte_index_for_utf16(text, sel_start);
    let end = byte_index_for_utf16(text, sel_end).max(start);
    let len = text.encode_utf16().count();
    if extend {
        match key {
            "left" => utf16_index_for_byte(text, prev_grapheme_boundary(text, start))..sel_end,
            "right" => sel_start..utf16_index_for_byte(text, next_grapheme_boundary(text, end)),
            "home" => 0..sel_end,
            "end" => sel_start..len,
            _ => selection,
        }
    } else {
        let caret = match key {
            "left" if start != end => sel_start,
            "left" => utf16_index_for_byte(text, prev_grapheme_boundary(text, start)),
            "right" if start != end => sel_end,
            "right" => utf16_index_for_byte(text, next_grapheme_boundary(text, end)),
            "home" => 0,
            "end" => len,
            _ => return selection,
        };
        caret..caret
    }
}

/// Replaces a UTF-16 selection with `text`, stripping control and bidi spoofing
/// characters and enforcing the shared grapheme limit. Returns whether the
/// buffer changed; the selection collapses after the inserted text.
pub fn replace_selection(buffer: &mut String, selection: &mut Range<usize>, text: &str) -> bool {
    let clean = sanitize_input_text(text);
    let start = byte_index_for_utf16(buffer, selection.start);
    let end = byte_index_for_utf16(buffer, selection.end).max(start);
    let kept = grapheme_count(&buffer[..start]) + grapheme_count(&buffer[end..]);
    if kept + grapheme_count(&clean) > MAX_TEXT_CHARS {
        return false;
    }
    buffer.replace_range(start..end, &clean);
    let caret = utf16_index_for_byte(buffer, start + clean.len());
    *selection = caret..caret;
    !clean.is_empty() || start != end
}

/// Removes the UTF-16 selection, or one grapheme cluster around the caret.
fn delete_selection_or_grapheme(
    buffer: &mut String,
    selection: &mut Range<usize>,
    forward: bool,
) -> bool {
    let start = byte_index_for_utf16(buffer, selection.start);
    let end = byte_index_for_utf16(buffer, selection.end).max(start);
    let range = if start != end {
        start..end
    } else if forward {
        start..next_grapheme_boundary(buffer, start)
    } else {
        prev_grapheme_boundary(buffer, start)..start
    };
    if range.is_empty() {
        return false;
    }
    buffer.replace_range(range.clone(), "");
    let caret = utf16_index_for_byte(buffer, range.start);
    *selection = caret..caret;
    true
}

/// Inserts one character at the selection, enforcing the shared limits.
fn insert_char(buffer: &mut String, selection: &mut Range<usize>, ch: char, numeric: bool) -> bool {
    if ch.is_control() || is_bidi_control(ch) {
        return false;
    }
    let ch = if numeric {
        normalize_decimal_digit(ch).unwrap_or(ch)
    } else {
        ch
    };
    let start = byte_index_for_utf16(buffer, selection.start);
    let end = byte_index_for_utf16(buffer, selection.end).max(start);
    let mut remaining = String::with_capacity(buffer.len() - (end - start));
    remaining.push_str(&buffer[..start]);
    remaining.push_str(&buffer[end..]);
    if grapheme_count(&remaining) >= MAX_TEXT_CHARS || (numeric && !is_numeric_char(ch, &remaining))
    {
        return false;
    }
    let mut encoded = [0_u8; 4];
    replace_selection(buffer, selection, ch.encode_utf8(&mut encoded))
}

/// Shared edit core of every in-app text field.
///
/// `modified` marks a shortcut combination: the raw key name is then never
/// treated as text, so Ctrl+V cannot type `v` when the platform reports no
/// character.
fn apply_key(
    buffer: &mut String,
    selection: &mut Range<usize>,
    key: &str,
    key_char: Option<&str>,
    modified: bool,
    numeric: bool,
) -> bool {
    match key {
        "backspace" => return delete_selection_or_grapheme(buffer, selection, false),
        "delete" => return delete_selection_or_grapheme(buffer, selection, true),
        "escape" | "enter" | "tab" | "shift" | "control" | "alt" | "windows" | "capslock"
        | "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown" => {
            return false;
        }
        _ => {}
    }
    let ch = match key_char.filter(|chars| !chars.is_empty()) {
        Some(chars) => chars.chars().next(),
        None if !modified => key.chars().next(),
        None => None,
    };
    let Some(ch) = ch else {
        return false;
    };
    insert_char(buffer, selection, ch, numeric)
}

/// Applies a GPUI keystroke to a text buffer at a UTF-16 selection.
///
/// Modifier combinations are shortcuts, not text: only a character reported by
/// the platform is inserted, so Ctrl+V never types `v`. Backspace and Delete
/// remove the selection or one whole grapheme cluster. Returns whether the
/// buffer changed.
#[cfg(feature = "gpui")]
pub fn apply_keystroke_at(
    buffer: &mut String,
    selection: &mut Range<usize>,
    keystroke: &gpui::Keystroke,
    numeric: bool,
) -> bool {
    let modifiers = keystroke.modifiers;
    let modified = modifiers.control || modifiers.alt || modifiers.platform || modifiers.function;
    apply_key(
        buffer,
        selection,
        &keystroke.key,
        keystroke.key_char.as_deref(),
        modified,
        numeric,
    )
}

/// Applies a GPUI keystroke with the caret at the end of the buffer, for fields
/// that do not track a selection.
#[cfg(feature = "gpui")]
pub fn apply_keystroke_event(
    buffer: &mut String,
    keystroke: &gpui::Keystroke,
    numeric: bool,
) -> bool {
    let len = buffer.encode_utf16().count();
    let mut selection = len..len;
    apply_keystroke_at(buffer, &mut selection, keystroke, numeric)
}

/// Applies a modifier-free keystroke to a text buffer. Returns `true` when the buffer changed.
///
/// Only single printable characters are accepted; modifier-only and navigation keys are ignored.
/// Callers that have the full GPUI keystroke should prefer [`apply_keystroke_at`], which also
/// knows the modifier state.
pub fn apply_keystroke(
    buffer: &mut String,
    key: &str,
    key_char: Option<&str>,
    numeric: bool,
) -> bool {
    let len = buffer.encode_utf16().count();
    let mut selection = len..len;
    apply_key(buffer, &mut selection, key, key_char, false, numeric)
}

/// Clamps a numeric buffer to `min..=max`, normalizing integral values (`5.0` → `5`).
pub fn clamp_numeric(buffer: &mut String, min: f64, max: f64) {
    normalize_numeric(buffer, min, max);
}

#[cfg(test)]
mod tests;
