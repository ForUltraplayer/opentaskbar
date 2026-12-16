//! Window-free parts of suspending and resuming an island.
use super::*;

/// The timer-driven fields of an island window, borrowed so they can be normalised
/// without a window.
pub(super) struct TimedState<'a> {
    pub(super) fast_tick: &'a mut bool,
    pub(super) waveform_timer: &'a mut bool,
    pub(super) atmosphere_timer: &'a mut bool,
    pub(super) hide_last_tick: &'a mut Option<Instant>,
    pub(super) slide_anim: &'a mut Option<SlideAnim>,
    pub(super) slide_offset_px: &'a mut f32,
    pub(super) entrance: &'a mut Option<Instant>,
    pub(super) detail_transition: &'a mut Option<(Instant, i32)>,
    pub(super) morph_anim: &'a mut Option<(Instant, bool)>,
}

impl TimedState<'_> {
    /// Brings every field to rest: no flag claims a live timer and no animation is left
    /// running. Returns whether the capsule transform was mid-animation and needs
    /// resetting to identity.
    #[must_use]
    pub(super) fn settle(self) -> bool {
        *self.fast_tick = false;
        *self.waveform_timer = false;
        *self.atmosphere_timer = false;
        *self.hide_last_tick = None;
        if let Some(slide) = self.slide_anim.take() {
            *self.slide_offset_px = slide.to_px;
        }
        *self.entrance = None;
        let detail = self.detail_transition.take().is_some();
        self.morph_anim.take().is_some() || detail
    }
}

/// Drops what was on screen or waiting when the island was suspended. Only prayer
/// reminders that are still current stay queued; the rest is stale by now.
pub(super) fn discard_suspended_overlays(
    active: &mut Option<Box<IslandOverlay>>,
    queue: &mut VecDeque<IslandOverlay>,
    now_unix: Option<u64>,
) -> bool {
    let had_active = if let Some(overlay) = active.take() {
        queue.push_front(*overlay);
        true
    } else {
        false
    };
    queue.retain(|overlay| now_unix.is_some_and(|now| overlay.is_current_prayer_reminder(now)));
    had_active
}
