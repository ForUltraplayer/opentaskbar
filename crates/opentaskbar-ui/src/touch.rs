//! Pure touch gesture recognition shared by the dock, the Dynamic Island and
//! the flyouts.
//!
//! `WM_TOUCH` delivers raw contacts (physical pixels, system timestamps). Each
//! surface decodes them into client DIPs and feeds [`TouchRecognizer::feed`],
//! which classifies contact sequences into [`TouchGesture`] decisions:
//!
//! - one finger, quick still lift -> `Tap` (activate / open)
//! - one finger, held still past [`LONG_PRESS`] -> `LongPress` (context menu)
//! - one finger past [`TAP_SLOP_DIPS`] -> `DragBegan` / `DragMoved` / `DragEnded`
//!   (icon reorder, scroll-pan, media scrub — the caller owns the drag)
//! - two or more fingers moving -> `PanMoved`; when a finger lifts leaving one
//!   behind the pan ends: `PanEnded` with a release velocity the caller may
//!   turn into flick inertia, or `TwoFingerTap` when nothing moved
//!
//! No Win32: the state machine is unit-testable in isolation, mirroring
//! `WidgetHoverCoordinator`'s pure-state pattern. Each surface owns one
//! recognizer instance (the dock is single-threaded, so no locks).
//!
//! `RegisterTouchWindow` stops the OS touch->mouse emulation for the window, so
//! once a surface registers, *this* module is the only touch authority; mouse
//! and pen keep their existing message paths untouched.

use std::time::{Duration, Instant};

pub mod win32;

/// Movement (DIPs) a single contact may travel and still count as a tap.
/// Beyond it the contact becomes a drag; at or below it, tap / long-press.
pub const TAP_SLOP_DIPS: f32 = 10.0;

/// A still single contact held at least this long is a long-press (the touch
/// equivalent of a right-click). Matches the dock's existing 450 ms
/// drag-hover bring-to-front gesture timing.
pub const LONG_PRESS: Duration = Duration::from_millis(450);

/// Release samples older than this window are ignored when computing flick
/// velocity, so a pan that stopped before the lift does not flick.
const FLICK_SAMPLE_WINDOW: Duration = Duration::from_millis(120);

/// Bounded flick sample buffer (AGENTS.md: no unbounded caches).
const FLICK_MAX_SAMPLES: usize = 8;

/// Release speed (DIPs/s) above which a [`TouchGesture::PanEnded`] counts as a
/// flick and should run inertia; below it the pan simply ends.
pub const FLICK_MIN_VELOCITY: f32 = 250.0;

/// A decoded `WM_TOUCH` contact event, in the surface's client DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TouchEvent {
    /// A contact touched the surface.
    Down { id: u32, x: f32, y: f32 },
    /// An existing contact moved.
    Move { id: u32, x: f32, y: f32 },
    /// A contact lifted off the surface.
    Up { id: u32 },
}

/// A gesture decision produced by [`TouchRecognizer::feed`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TouchGesture {
    /// One finger lifted quickly within [`TAP_SLOP_DIPS`]: activate / open.
    Tap { x: f32, y: f32 },
    /// One finger held still past [`LONG_PRESS`]: context menu.
    LongPress { x: f32, y: f32 },
    /// Two fingers lifted without moving: right-click equivalent, at the
    /// remaining finger's position. Decided when the first finger lifts (the
    /// remaining finger is re-anchored).
    TwoFingerTap { x: f32, y: f32 },
    /// A single contact moved past [`TAP_SLOP_DIPS`]: the caller starts its
    /// drag (icon reorder, scroll-pan, media scrub) from here.
    DragBegan { x: f32, y: f32 },
    /// The drag continues; `x`/`y` is the contact's current position.
    DragMoved { x: f32, y: f32 },
    /// The drag ended with the contact lift.
    DragEnded { x: f32, y: f32 },
    /// Two or more fingers moved; `dx`/`dy` is the centroid delta since the
    /// previous move event.
    PanMoved { dx: f32, dy: f32 },
    /// The pan ended when a finger lifted leaving one behind. `velocity_x` /
    /// `velocity_y` is the release velocity in DIPs/s; compare against
    /// [`FLICK_MIN_VELOCITY`] to decide whether to run flick inertia.
    PanEnded { velocity_x: f32, velocity_y: f32 },
}

/// One live contact's recognition state.
#[derive(Clone, Copy, Debug)]
struct Contact {
    id: u32,
    /// Current position (DIPs).
    x: f32,
    y: f32,
    /// Position at `Down`, the slop / drag reference.
    start_x: f32,
    start_y: f32,
    down_at: Instant,
    /// True once this contact exited the slop and became a drag.
    dragging: bool,
    /// True when this contact was re-anchored after a handoff (a finger lifted
    /// from a multi-finger gesture). The two-finger decision already fired, so
    /// a quiet lift of this contact adds no further gesture.
    handoff: bool,
}

/// Pure, UI-thread-owned touch state machine. Feed every decoded contact
/// event; each [`feed`] call produces at most one [`TouchGesture`].
#[derive(Debug, Default)]
pub struct TouchRecognizer {
    contacts: Vec<Contact>,
    /// Centroid anchor while two or more contacts are down (pan mode).
    pan_anchor: Option<(f32, f32)>,
    /// True once a multi-finger pan actually moved (vs a two-finger tap).
    pan_moved: bool,
    /// Bounded `(Instant, x, y)` centroid samples for release velocity.
    flick_samples: Vec<(Instant, f32, f32)>,
}

impl TouchRecognizer {
    /// Feeds one decoded contact event and returns the gesture decision it
    /// produced, if any. `now` is the caller's clock (injectable for tests).
    pub fn feed(&mut self, event: TouchEvent, now: Instant) -> Option<TouchGesture> {
        match event {
            TouchEvent::Down { id, x, y } => self.on_down(id, x, y, now),
            TouchEvent::Move { id, x, y } => self.on_move(id, x, y, now),
            TouchEvent::Up { id } => self.on_up(id, now),
        }
    }

    /// Full state reset (dock relocate, settings reload, Escape cancel).
    pub fn cancel(&mut self) {
        self.contacts.clear();
        self.pan_anchor = None;
        self.pan_moved = false;
        self.flick_samples.clear();
    }

    /// Number of live contacts currently tracked. Surfaces use it to tell a
    /// first finger (single-contact press) from a second finger (pan mode).
    pub fn contact_count(&self) -> usize {
        self.contacts.len()
    }

    fn on_down(&mut self, id: u32, x: f32, y: f32, now: Instant) -> Option<TouchGesture> {
        // A repeated Down for a live contact (malformed batch) only refreshes
        // its position; it must not re-anchor or re-emit.
        if let Some(contact) = self.contacts.iter_mut().find(|c| c.id == id) {
            contact.x = x;
            contact.y = y;
            return None;
        }
        self.contacts.push(Contact {
            id,
            x,
            y,
            start_x: x,
            start_y: y,
            down_at: now,
            dragging: false,
            handoff: false,
        });
        if self.contacts.len() >= 2 {
            // Pan mode: (re-)anchor the centroid so an added finger does not
            // read as pan movement. The first pair also resets pan state.
            self.pan_anchor = Some(self.centroid());
            if self.contacts.len() == 2 {
                self.pan_moved = false;
                self.flick_samples.clear();
            }
        }
        None
    }

    fn on_move(&mut self, id: u32, x: f32, y: f32, now: Instant) -> Option<TouchGesture> {
        let index = self.contacts.iter().position(|c| c.id == id)?;
        self.contacts[index].x = x;
        self.contacts[index].y = y;
        if self.contacts.len() >= 2 {
            return self.on_pan_move(now);
        }
        let contact = &mut self.contacts[index];
        if contact.dragging {
            Some(TouchGesture::DragMoved { x, y })
        } else if (x - contact.start_x).hypot(y - contact.start_y) > TAP_SLOP_DIPS {
            contact.dragging = true;
            Some(TouchGesture::DragBegan { x, y })
        } else {
            None
        }
    }

    fn on_pan_move(&mut self, now: Instant) -> Option<TouchGesture> {
        let centroid = self.centroid();
        let previous = self.pan_anchor?;
        self.pan_anchor = Some(centroid);
        let dx = centroid.0 - previous.0;
        let dy = centroid.1 - previous.1;
        if dx == 0.0 && dy == 0.0 {
            return None;
        }
        self.pan_moved = true;
        self.push_flick_sample(now, centroid);
        Some(TouchGesture::PanMoved { dx, dy })
    }

    fn on_up(&mut self, id: u32, now: Instant) -> Option<TouchGesture> {
        let position = self.contacts.iter().position(|c| c.id == id)?;
        let contact = self.contacts.remove(position);
        match self.contacts.len() {
            // Two or more remain: the pan continues; re-anchor silently.
            2.. => {
                self.pan_anchor = Some(self.centroid());
                None
            }
            // A finger lifted leaving exactly one: the multi-finger gesture
            // ends here. Decide it (flick or two-finger tap) and re-anchor the
            // remaining finger as a fresh single contact so its release is a
            // tap / drag decision and a long hold cannot read as an instant
            // long-press.
            1 => {
                let remaining = &mut self.contacts[0];
                remaining.start_x = remaining.x;
                remaining.start_y = remaining.y;
                remaining.dragging = false;
                remaining.handoff = true;
                remaining.down_at = now;
                if self.pan_anchor.take().is_some() {
                    let pan_moved = std::mem::take(&mut self.pan_moved);
                    let gesture = if pan_moved {
                        self.prune_flick_samples(now);
                        let (velocity_x, velocity_y) = self.flick_velocity();
                        self.flick_samples.clear();
                        Some(TouchGesture::PanEnded {
                            velocity_x,
                            velocity_y,
                        })
                    } else {
                        self.flick_samples.clear();
                        Some(TouchGesture::TwoFingerTap {
                            x: remaining.x,
                            y: remaining.y,
                        })
                    };
                    return gesture;
                }
                None
            }
            // Last contact lifted: single-contact decision. A handoff-re-
            // anchored finger that lifts quietly adds nothing (the two-finger
            // gesture already decided); a dragged finger ends its drag.
            0 => {
                if contact.handoff && !contact.dragging {
                    return None;
                }
                if contact.dragging {
                    Some(TouchGesture::DragEnded {
                        x: contact.x,
                        y: contact.y,
                    })
                } else if now.duration_since(contact.down_at) >= LONG_PRESS {
                    Some(TouchGesture::LongPress {
                        x: contact.x,
                        y: contact.y,
                    })
                } else {
                    Some(TouchGesture::Tap {
                        x: contact.x,
                        y: contact.y,
                    })
                }
            }
        }
    }

    fn centroid(&self) -> (f32, f32) {
        // Only called with at least one live contact.
        let count = self.contacts.len() as f32;
        let sum_x: f32 = self.contacts.iter().map(|c| c.x).sum();
        let sum_y: f32 = self.contacts.iter().map(|c| c.y).sum();
        (sum_x / count, sum_y / count)
    }

    fn push_flick_sample(&mut self, now: Instant, centroid: (f32, f32)) {
        self.flick_samples.push((now, centroid.0, centroid.1));
        self.prune_flick_samples(now);
        if self.flick_samples.len() > FLICK_MAX_SAMPLES {
            let excess = self.flick_samples.len() - FLICK_MAX_SAMPLES;
            self.flick_samples.drain(..excess);
        }
    }

    fn prune_flick_samples(&mut self, now: Instant) {
        self.flick_samples
            .retain(|(at, ..)| now.saturating_duration_since(*at) <= FLICK_SAMPLE_WINDOW);
    }

    /// Release velocity from the retained samples; `(0, 0)` when the pan
    /// stopped before the lift or only one sample survived.
    fn flick_velocity(&self) -> (f32, f32) {
        let (Some(first), Some(last)) = (self.flick_samples.first(), self.flick_samples.last())
        else {
            return (0.0, 0.0);
        };
        let dt = last.0.saturating_duration_since(first.0).as_secs_f32();
        if dt <= 0.0 {
            return (0.0, 0.0);
        }
        ((last.1 - first.1) / dt, (last.2 - first.2) / dt)
    }
}

#[cfg(test)]
mod tests;
