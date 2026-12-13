//! `WidgetHoverCoordinator` — `WidgetHoverCoordinator.cs` parity.
//!
//! Owns hover-to-expand intent (350 ms), inline widget expansion, slider pointer capture,
//! cursor verification against the widget rectangle, and post-click suppression (300 ms).
//! The coordinator calls the public API from the dock's `WM_MOUSEMOVE` / `WM_MOUSELEAVE` handlers.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{POINT, RECT};

/// `WidgetHoverCoordinator.HoverIntentDelayMs`.
pub const HOVER_INTENT_MS: u64 = 350;
/// `WidgetPanelHost` suppression window after a flyout is dismissed.
pub const SUPPRESS_MS: u64 = 300;

/// What changed after a coordinator tick. The dock uses this to decide whether
/// to call `update_visuals()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverChange {
    None,
    /// Hover intent fired — expand this widget inline.
    Expand,
    /// Cursor left / capture ended — collapse this widget inline.
    Collapse,
}

/// Lifecycle phase of a hovered widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverPhase {
    Idle,
    /// Cursor is inside, 350 ms intent timer running.
    Pending,
    /// Intent fired; the widget renders its expanded inline content.
    Expanded,
    /// A flyout slider owns the pointer; hover-leave must not collapse.
    Captured,
    /// Suppressed after a click/dismiss; hover must be re-armed.
    Suppressed,
}

/// Pure, UI-thread-owned state machine. No locks (the dock is single-threaded).
pub struct WidgetHoverCoordinator {
    phase: HoverPhase,
    pending_id: Option<String>,
    pending_since: Option<Instant>,
    expanded_id: Option<String>,
    captured: Option<(String, u32)>,
    suppressed: Option<(String, Instant)>,
    last_cursor: POINT,
    /// Rectangle of the currently expanded widget (DIP-free physical pixels).
    expanded_rect: Option<RECT>,
}

impl Default for WidgetHoverCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl WidgetHoverCoordinator {
    pub fn new() -> Self {
        Self {
            phase: HoverPhase::Idle,
            pending_id: None,
            pending_since: None,
            expanded_id: None,
            captured: None,
            suppressed: None,
            last_cursor: POINT { x: 0, y: 0 },
            expanded_rect: None,
        }
    }

    pub fn phase(&self) -> HoverPhase {
        self.phase
    }

    pub fn expanded_id(&self) -> Option<&str> {
        self.expanded_id.as_deref()
    }

    pub fn is_captured(&self) -> bool {
        self.captured.is_some()
    }

    /// Records the latest cursor position (physical pixels) for verification.
    pub fn set_cursor(&mut self, x: i32, y: i32) {
        self.last_cursor = POINT { x, y };
    }

    /// `WidgetHoverCoordinator.Enter`: arm the 350 ms intent timer.
    /// Returns `true` when the widget was already expanded (no visual change needed).
    ///
    /// this is also called on every `WM_MOUSEMOVE` while the pointer stays on
    /// the same chip. Only the *first* entry (or an inconsistent pending state)
    /// may (re)arm `pending_since`; repeated moves must not restart the intent
    /// timer, otherwise hover intent can never fire under a high polling rate.
    pub fn on_enter(&mut self, id: &str, now: Instant) -> bool {
        if self.expanded_id.as_deref() == Some(id) {
            return true;
        }
        if self.is_suppressed(id, now) {
            self.phase = HoverPhase::Suppressed;
            return false;
        }
        if self.captured.is_some() {
            return false;
        }
        let first_entry = self.pending_id.as_deref() != Some(id);
        self.pending_id = Some(id.to_owned());
        if first_entry || self.pending_since.is_none() {
            self.pending_since = Some(now);
        }
        if self.phase != HoverPhase::Captured {
            self.phase = HoverPhase::Pending;
        }
        false
    }

    /// `WidgetHoverCoordinator.Leave`: cancel pending intent. An expanded widget is kept
    /// expanded until `verify_cursor` proves the pointer left its rect (avoids flicker when the
    /// pointer crosses a gap between inline sub-buttons).
    pub fn on_leave(&mut self, id: &str, now: Instant) -> HoverChange {
        if self.pending_id.as_deref() == Some(id) {
            self.pending_id = None;
            self.pending_since = None;
            if self.phase == HoverPhase::Pending {
                self.phase = HoverPhase::Idle;
            }
        }
        if self.expanded_id.as_deref() == Some(id) && self.captured.is_none() {
            self.collapse(id, now)
        } else {
            HoverChange::None
        }
    }

    /// Drives the intent timer. Call once per UI frame (or on a 16 ms tick).
    pub fn tick(&mut self, now: Instant) -> HoverChange {
        if self.phase == HoverPhase::Pending
            && let (Some(id), Some(since)) = (self.pending_id.as_deref(), self.pending_since)
            && now.duration_since(since) >= Duration::from_millis(HOVER_INTENT_MS)
        {
            self.expanded_id = Some(id.to_owned());
            self.pending_id = None;
            self.pending_since = None;
            self.phase = HoverPhase::Expanded;
            return HoverChange::Expand;
        }
        HoverChange::None
    }

    /// `WidgetHoverCoordinator.VerifyCursor`: collapse if the cursor is no longer inside the
    /// expanded widget rectangle. Returns `true` when still inside.
    pub fn verify_cursor(&mut self, rect: RECT, cursor: POINT) -> bool {
        self.last_cursor = cursor;
        let inside = cursor.x >= rect.left
            && cursor.x < rect.right
            && cursor.y >= rect.top
            && cursor.y < rect.bottom;
        if !inside && self.captured.is_none() {
            // Clear pending intent too: leaving the widget must not let a 350 ms
            // timer fire after the cursor has already gone (verify_cursor_stored
            // path, where on_leave is not guaranteed to run).
            self.pending_id = None;
            self.pending_since = None;
            if self.expanded_id.take().is_some() {
                self.expanded_rect = None;
                self.phase = HoverPhase::Idle;
            }
        } else if inside {
            self.expanded_rect = Some(rect);
        }
        inside
    }

    /// Stores the live rect of the expanded widget for subsequent `verify_cursor` calls that
    /// omit an explicit rect.
    pub fn set_expanded_rect(&mut self, rect: RECT) {
        self.expanded_rect = Some(rect);
    }

    /// Verifies against the stored rect (convenience for).
    pub fn verify_cursor_stored(&mut self, cursor: POINT) -> bool {
        match self.expanded_rect {
            Some(rect) => self.verify_cursor(rect, cursor),
            None => true,
        }
    }

    /// reference slider pointer capture: while a flyout/inline slider is dragged, hover-leave and cursor
    /// verification must not collapse the widget (otherwise the drag target disappears).
    pub fn begin_slider_capture(&mut self, id: &str, slider_id: u32) {
        self.captured = Some((id.to_owned(), slider_id));
        self.phase = HoverPhase::Captured;
    }

    pub fn end_slider_capture(&mut self, now: Instant) -> HoverChange {
        let was = self.captured.take();
        if let Some((id, _)) = was {
            self.phase = HoverPhase::Idle;
            if self.expanded_id.as_deref() == Some(&id) {
                return self.collapse(&id, now);
            }
        }
        HoverChange::None
    }

    /// `WidgetHoverCoordinator.Suppress`: ignore hover for this widget for a short window
    /// (called after a flyout is dismissed so the pointer landing back on the card doesn't
    /// immediately re-open it).
    pub fn suppress(&mut self, id: &str, now: Instant) {
        self.suppressed = Some((id.to_owned(), now));
        self.pending_id = None;
        self.pending_since = None;
        if self.expanded_id.as_deref() != Some(id) {
            self.phase = HoverPhase::Suppressed;
        }
    }

    pub fn is_suppressed(&self, id: &str, now: Instant) -> bool {
        self.suppressed.as_ref().is_some_and(|(sid, at)| {
            sid.eq_ignore_ascii_case(id)
                && now.saturating_duration_since(*at) < Duration::from_millis(SUPPRESS_MS)
        })
    }

    /// Clears suppression immediately (e.g. on an explicit user click).
    pub fn clear_suppression(&mut self) {
        self.suppressed = None;
        if self.phase == HoverPhase::Suppressed {
            self.phase = HoverPhase::Idle;
        }
    }

    fn collapse(&mut self, id: &str, _now: Instant) -> HoverChange {
        if self.expanded_id.as_deref() == Some(id) {
            self.expanded_id = None;
            self.expanded_rect = None;
            self.phase = HoverPhase::Idle;
            HoverChange::Collapse
        } else {
            HoverChange::None
        }
    }

    /// Full state reset (session switch / dock relocate / settings reload).
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

#[cfg(test)]
#[path = "../tests/unit/hover_tests.rs"]
mod tests;
