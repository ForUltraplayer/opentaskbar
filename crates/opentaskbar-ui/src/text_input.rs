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
    if !focused {
        return div().w(px(0.0)).h(px(0.0)).into_any_element();
    }
    let caret = div().flex_shrink_0().w(px(1.0)).h(px(13.0)).bg(rgba(color));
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
        .items_center()
        .overflow_hidden()
        .child(span(before));
    if selected.is_empty() {
        if focused {
            row = row.child(blinking_caret(caret_id, text_color, true));
        }
    } else {
        row = row
            .child(span(selected).bg(rgba(selection_color)))
            .when(focused, |row| {
                row.child(blinking_caret(caret_id, text_color, true))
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

/// Whether `ch` continues the grapheme cluster started by `previous`.
///
/// A pragmatic subset of UAX #29 without Unicode property tables:
/// - CRLF pairs, Hangul jamo/syllable sequences and regional-indicator flags
///   are handled with their exact UAX #29 rules;
/// - combining marks and other extending code points in the common scripts,
///   variation selectors, emoji modifiers/tags, Thai/Lao SARA AM and ZWJ
///   sequences are covered by explicit ranges.
///
/// `regional_run` is the number of consecutive regional indicators ending at
/// `previous` (inclusive); flags pair up, so only an odd run joins.
/// It never rewrites text; the answer only decides where an edit may split.
fn continues_cluster(previous: char, ch: char, regional_run: usize) -> bool {
    if previous == '\r' && ch == '\n' {
        return true;
    }
    if is_regional_indicator(previous) && is_regional_indicator(ch) {
        return regional_run % 2 == 1;
    }
    if hangul_continues(previous, ch) {
        return true;
    }
    if previous == '\u{200D}' {
        return true; // A ZWJ glues the following code point into the cluster.
    }
    matches!(
        ch,
        '\u{200C}' | '\u{200D}'                       // ZWNJ / ZWJ
            | '\u{FE00}'..='\u{FE0F}'                 // variation selectors
            | '\u{1F3FB}'..='\u{1F3FF}'               // emoji skin-tone modifiers
            | '\u{E0020}'..='\u{E007F}'               // emoji tag sequences
            | '\u{0300}'..='\u{036F}'                 // combining diacritical marks
            | '\u{0483}'..='\u{0489}'                 // Cyrillic
            | '\u{0591}'..='\u{05BD}' | '\u{05BF}' | '\u{05C1}'..='\u{05C2}'
            | '\u{05C4}'..='\u{05C5}' | '\u{05C7}'     // Hebrew
            | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}'
            | '\u{06D6}'..='\u{06DC}' | '\u{06DF}'..='\u{06E4}'
            | '\u{06E7}'..='\u{06E8}' | '\u{06EA}'..='\u{06ED}' // Arabic
            | '\u{0900}'..='\u{0903}' | '\u{093A}'..='\u{093C}'
            | '\u{093E}'..='\u{094F}' | '\u{0951}'..='\u{0957}'
            | '\u{0962}'..='\u{0963}'                 // Devanagari
            | '\u{0981}'..='\u{0983}' | '\u{09BC}' | '\u{09BE}'..='\u{09CD}'
            | '\u{09D7}' | '\u{09E2}'..='\u{09E3}'     // Bengali
            | '\u{0A01}'..='\u{0A03}' | '\u{0A3C}' | '\u{0A3E}'..='\u{0A4D}'
            | '\u{0A51}'                             // Gurmukhi
            | '\u{0A81}'..='\u{0A83}' | '\u{0ABC}' | '\u{0ABE}'..='\u{0ACD}'
            | '\u{0AE2}'..='\u{0AE3}'                 // Gujarati
            | '\u{0B01}'..='\u{0B03}' | '\u{0B3C}' | '\u{0B3E}'..='\u{0B4D}'
            | '\u{0B56}'..='\u{0B57}'                 // Oriya
            | '\u{0B82}' | '\u{0BBE}'..='\u{0BCD}' | '\u{0BD7}' // Tamil
            | '\u{0C00}'..='\u{0C04}' | '\u{0C3E}'..='\u{0C56}' // Telugu
            | '\u{0C81}'..='\u{0C83}' | '\u{0CBC}' | '\u{0CBE}'..='\u{0CD6}'
            | '\u{0CE2}'..='\u{0CE3}'                 // Kannada
            | '\u{0D00}'..='\u{0D03}' | '\u{0D3B}'..='\u{0D4D}' | '\u{0D57}'
            | '\u{0D62}'..='\u{0D63}'                 // Malayalam
            | '\u{0D81}'..='\u{0D83}' | '\u{0DCA}' | '\u{0DCF}'..='\u{0DDF}' // Sinhala
            | '\u{0E31}' | '\u{0E33}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}' // Thai
            | '\u{0EB1}' | '\u{0EB3}' | '\u{0EB4}'..='\u{0EBC}' | '\u{0EC8}'..='\u{0ECD}' // Lao
            | '\u{0F18}'..='\u{0F19}' | '\u{0F35}' | '\u{0F37}' | '\u{0F39}'
            | '\u{0F3E}'..='\u{0F3F}' | '\u{0F71}'..='\u{0F84}'
            | '\u{0F86}'..='\u{0F87}'                 // Tibetan
            | '\u{102B}'..='\u{103E}' | '\u{1056}'..='\u{1059}' // Myanmar
            | '\u{135D}'..='\u{135F}'                 // Ethiopic
            | '\u{1712}'..='\u{1715}' | '\u{1732}'..='\u{1734}' // Tagalog
            | '\u{17B4}'..='\u{17D3}'                 // Khmer
            | '\u{180B}'..='\u{180F}'                 // Mongolian
            | '\u{18A9}'                             // Limbu
            | '\u{1920}'..='\u{192B}' | '\u{1930}'..='\u{193B}' // Lontara
            | '\u{1A17}'..='\u{1A1B}'                 // Buginese
            | '\u{1AB0}'..='\u{1AFF}'                 // combining extended
            | '\u{1B00}'..='\u{1B04}' | '\u{1B34}'..='\u{1B44}' // Balinese
            | '\u{1B6B}'..='\u{1B73}'                 // musical
            | '\u{1DC0}'..='\u{1DFF}'                 // combining supplement
            | '\u{20D0}'..='\u{20FF}'                 // combining for symbols
            | '\u{2CEF}'..='\u{2CF1}' | '\u{2D7F}' | '\u{2DE0}'..='\u{2DFF}' // Coptic/Cyrillic
            | '\u{302A}'..='\u{302F}'                 // Chinese tone marks
            | '\u{3099}'..='\u{309A}'                 // Japanese voicing
            | '\u{A66F}' | '\u{A674}'..='\u{A67D}' | '\u{A69E}'..='\u{A69F}' // Cyrillic extended
            | '\u{A6F0}'..='\u{A6F1}' | '\u{A802}' | '\u{A806}' | '\u{A80B}'
            | '\u{A823}'..='\u{A827}' | '\u{A880}'..='\u{A881}' // Syloti/Kaithi
            | '\u{A8B4}'..='\u{A8C5}' | '\u{A8E0}'..='\u{A8F1}' // Devanagari extended
            | '\u{A926}'..='\u{A92D}' | '\u{A947}'..='\u{A953}' // Kayah
            | '\u{A980}'..='\u{A983}' | '\u{A9B3}'..='\u{A9C0}' // Javanese
            | '\u{AA29}'..='\u{AA36}' | '\u{AA43}' | '\u{AA4C}'..='\u{AA4D}' // Cham
            | '\u{AAB0}' | '\u{AAB2}'..='\u{AAB4}' | '\u{AAB7}'..='\u{AAB8}'
            | '\u{AABE}'..='\u{AABF}' | '\u{AAC1}'    // Tai Viet
            | '\u{AAEB}'..='\u{AAEF}' | '\u{AAF5}'..='\u{AAF6}' // Meetei
            | '\u{ABE3}'..='\u{ABEA}' | '\u{ABEC}'..='\u{ABED}' // Meetei ext
            | '\u{FB1E}' | '\u{FE20}'..='\u{FE2F}'    // Hebrew/Arabic + combining half marks
            | '\u{101FD}' | '\u{102E0}' | '\u{10376}'..='\u{1037A}' // ancient marks
            | '\u{10A01}'..='\u{10A03}' | '\u{10A05}'..='\u{10A06}'
            | '\u{10A0C}'..='\u{10A0F}' | '\u{10A38}'..='\u{10A3A}'
            | '\u{10A3F}'                            // Kharoshthi
            | '\u{11000}'..='\u{11002}' | '\u{11038}'..='\u{11046}' // Brahmi
            | '\u{11080}'..='\u{11082}' | '\u{110B0}'..='\u{110BA}' // Kaithi
            | '\u{11100}'..='\u{11102}' | '\u{11127}'..='\u{11134}' // Chakma
            | '\u{1122C}'..='\u{11237}' | '\u{1123E}' // Khojki
            | '\u{11300}'..='\u{11303}' | '\u{1133B}'..='\u{11340}' // Grantha
            | '\u{114B0}'..='\u{114BD}' | '\u{115AF}'..='\u{115B5}' // Newa/Siddham
            | '\u{1D165}'..='\u{1D169}' | '\u{1D16D}'..='\u{1D172}' // musical symbols
            | '\u{1E000}'..='\u{1E02A}'               // Glagolitic supplement
    )
}

fn is_regional_indicator(ch: char) -> bool {
    matches!(ch, '\u{1F1E6}'..='\u{1F1FF}')
}

/// Hangul syllable class for UAX #29 cluster rules.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hangul {
    /// Leading consonant jamo.
    L,
    /// Vowel jamo.
    V,
    /// Trailing consonant jamo.
    T,
    /// Precomposed syllable without a trailing consonant.
    Lv,
    /// Precomposed syllable with a trailing consonant.
    Lvt,
}

fn hangul_class(ch: char) -> Option<Hangul> {
    match ch as u32 {
        0x1100..=0x115F | 0xA960..=0xA97C => Some(Hangul::L),
        0x1160..=0x11A7 | 0xD7B0..=0xD7C6 => Some(Hangul::V),
        0x11A8..=0x11FF | 0xD7CB..=0xD7FB => Some(Hangul::T),
        0xAC00..=0xD7A3 => Some(if (ch as u32 - 0xAC00).is_multiple_of(28) {
            Hangul::Lv
        } else {
            Hangul::Lvt
        }),
        _ => None,
    }
}

/// UAX #29 Hangul rules: L × (L | V | LV | LVT), (LV | V) × (V | T), (LVT | T) × T.
fn hangul_continues(previous: char, ch: char) -> bool {
    let (Some(previous), Some(next)) = (hangul_class(previous), hangul_class(ch)) else {
        return false;
    };
    matches!(
        (previous, next),
        (Hangul::L, Hangul::L | Hangul::V | Hangul::Lv | Hangul::Lvt)
            | (Hangul::Lv | Hangul::V, Hangul::V | Hangul::T)
            | (Hangul::Lvt | Hangul::T, Hangul::T)
    )
}

/// Byte offsets where a grapheme cluster may start, including 0 and the end.
fn grapheme_boundaries(text: &str) -> Vec<usize> {
    let mut boundaries = Vec::with_capacity(text.len() + 1);
    boundaries.push(0);
    let mut previous = None;
    let mut regional_run = 0_usize;
    for (index, ch) in text.char_indices() {
        if let Some(prev) = previous
            && !continues_cluster(prev, ch, regional_run)
        {
            boundaries.push(index);
        }
        regional_run = if is_regional_indicator(ch) {
            regional_run + 1
        } else {
            0
        };
        previous = Some(ch);
    }
    if boundaries.last() != Some(&text.len()) {
        boundaries.push(text.len());
    }
    boundaries
}

/// Previous grapheme-cluster boundary before `byte` (clamped to 0).
#[must_use]
pub fn prev_grapheme_boundary(text: &str, byte: usize) -> usize {
    let byte = byte.min(text.len());
    grapheme_boundaries(text)
        .into_iter()
        .rev()
        .find(|&boundary| boundary < byte)
        .unwrap_or(0)
}

/// Next grapheme-cluster boundary after `byte` (clamped to the text length).
#[must_use]
pub fn next_grapheme_boundary(text: &str, byte: usize) -> usize {
    let byte = byte.min(text.len());
    grapheme_boundaries(text)
        .into_iter()
        .find(|&boundary| boundary > byte)
        .unwrap_or(text.len())
}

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
    match ch {
        '0'..='9' => true,
        '-' => buffer.is_empty(),
        '.' => !buffer.is_empty() && !buffer.ends_with('-') && !buffer.contains('.'),
        _ => false,
    }
}

/// Appends one printable character, enforcing the shared character limit.
/// Returns `true` when the buffer changed.
pub fn push_char(buffer: &mut String, ch: char, numeric: bool, max_chars: usize) -> bool {
    if ch.is_control() || buffer.chars().count() >= max_chars {
        return false;
    }
    if numeric && !is_numeric_char(ch, buffer) {
        return false;
    }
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
    let selection = clamp_selection(text, selection);
    let (sel_start, sel_end) = (selection.start, selection.end);
    let start = byte_index_for_utf16(text, sel_start);
    let end = byte_index_for_utf16(text, sel_end).max(start);
    let len = text.encode_utf16().count();
    if extend {
        // Anchor the opposite edge and move the edge the key points at:
        // repeated Shift+Left/Right keeps growing instead of collapsing
        // onto the anchor after the first step.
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

/// Replaces a UTF-16 selection with `text`, enforcing the shared character
/// limit. Returns whether the buffer changed; the selection collapses after
/// the inserted text.
pub fn replace_selection(buffer: &mut String, selection: &mut Range<usize>, text: &str) -> bool {
    let clean: String = text.chars().filter(|ch| !ch.is_control()).collect();
    let start = byte_index_for_utf16(buffer, selection.start);
    let end = byte_index_for_utf16(buffer, selection.end).max(start);
    let kept = buffer.chars().count() - buffer[start..end].chars().count();
    if kept + clean.chars().count() > MAX_TEXT_CHARS {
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
    if ch.is_control() {
        return false;
    }
    let start = byte_index_for_utf16(buffer, selection.start);
    let end = byte_index_for_utf16(buffer, selection.end).max(start);
    let mut remaining = String::with_capacity(buffer.len() - (end - start));
    remaining.push_str(&buffer[..start]);
    remaining.push_str(&buffer[end..]);
    if remaining.chars().count() >= MAX_TEXT_CHARS || (numeric && !is_numeric_char(ch, &remaining))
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
