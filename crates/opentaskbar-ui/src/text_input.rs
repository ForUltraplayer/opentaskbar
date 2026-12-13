//! Text entry helpers for in-app UI surfaces.
//!
//! GPUI 0.2 does not ship a ready-made `Input` element. `TextInput` delegates layout and
//! painting to the wrapped element (usually a stateful `Div`), then registers the owning
//! entity as the active IME/text handler for the frame. Character input, IME composition
//! and paste are handled by the platform; the entity supplies the buffer via
//! `EntityInputHandler`.
//!
//! Settings uses `Div::on_key_down` plus the pure [`apply_keystroke`] / [`clamp_numeric`]
//! helpers so keystroke handling stays testable and consistent with the native C2
//! `TextInput` flyout block.

#[cfg(feature = "gpui")]
use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window, div, prelude::*, px, rgba,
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
impl<T, D> IntoElement for TextInput<T, D>
where
    T: EntityInputHandler,
    D: Element,
{
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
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

/// Shared capacity for both in-app text entry engines (GPUI Settings and the C2 flyout).
pub const MAX_TEXT_CHARS: usize = 64;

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

/// Applies a GPUI keystroke to a text buffer. Returns `true` when the buffer changed.
///
/// Only single printable characters are accepted; modifier-only and navigation keys are ignored.
pub fn apply_keystroke(
    buffer: &mut String,
    key: &str,
    key_char: Option<&str>,
    numeric: bool,
) -> bool {
    match key {
        "backspace" => {
            let changed = buffer.pop().is_some();
            return changed;
        }
        "delete" => {
            if buffer.is_empty() {
                return false;
            }
            buffer.clear();
            return true;
        }
        "escape" | "enter" | "tab" | "shift" | "control" | "alt" | "windows" | "capslock"
        | "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown" => {
            return false;
        }
        _ => {}
    }
    let ch = key_char
        .filter(|s| !s.is_empty())
        .unwrap_or(key)
        .chars()
        .next();
    let Some(ch) = ch else {
        return false;
    };
    push_char(buffer, ch, numeric, MAX_TEXT_CHARS)
}

/// Clamps a numeric buffer to `min..=max`, normalizing integral values (`5.0` → `5`).
pub fn clamp_numeric(buffer: &mut String, min: f64, max: f64) {
    normalize_numeric(buffer, min, max);
}

#[cfg(test)]
mod tests;
