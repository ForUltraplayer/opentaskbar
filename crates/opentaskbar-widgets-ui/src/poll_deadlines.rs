//! Per-source deadlines for the widget telemetry tick.
//!
//! `WidgetRuntime::tick` is driven by several clocks: the dock's widget timer, the
//! animation timer, hover and click refreshes. A single global gate made every one of
//! those ticks run the whole provider graph even when a source's own refresh rule
//! (weather retry, prayer minute, wireless interval, DDC brightness, ...) could not
//! have anything new. This module keeps at most one deadline per source in a sorted
//! list and answers two pure questions: which sources are due now, and when the
//! driving timer should wake next.

use std::time::{Duration, Instant};

/// One poll group of [`WidgetRuntime::tick`](crate::WidgetRuntime::tick), each with
/// its own deadline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PollSource {
    /// Disk/keyboard snapshot, storage width, system stats, audio endpoint, battery,
    /// network speed and screen time.
    Sensors,
    /// SMTC session refresh and the lyrics line. The media timeline sync is never
    /// gated and keeps running on every tick.
    Media,
    /// Night-light and radio state read by the quick settings flyout.
    QuickSettings,
    /// DDC/CI brightness probe.
    Brightness,
    /// Weather for the selected city and the extra locations.
    Weather,
    /// Prayer times, reminders and the extra locations.
    Prayer,
    /// Wireless battery devices and their change events.
    Bluetooth,
    /// Content providers that throttle themselves internally (Twitch, Kick, currency,
    /// crypto, markets, stocks, GitHub, email, AI, analytics, social, custom widgets,
    /// developer feeds).
    Feeds,
    /// Keyboard layout / IME conversion mode. Polled fast (150 ms) only while
    /// the keyboard widget is enabled and a Japanese IME layout is active;
    /// otherwise follows the normal 2 s poll cadence.
    Keyboard,
}

impl PollSource {
    /// Every source, in stable order.
    pub(crate) const ALL: [Self; 9] = [
        Self::Sensors,
        Self::Media,
        Self::QuickSettings,
        Self::Brightness,
        Self::Weather,
        Self::Prayer,
        Self::Bluetooth,
        Self::Feeds,
        Self::Keyboard,
    ];

    const fn bit(self) -> u16 {
        1 << (self as u16)
    }
}

/// The set of sources due in one tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PollDue(u16);

impl PollDue {
    pub(crate) const fn contains(self, source: PollSource) -> bool {
        self.0 & source.bit() != 0
    }

    pub(crate) const fn any(self) -> bool {
        self.0 != 0
    }

    pub(crate) const fn only(source: PollSource) -> Self {
        Self(source.bit())
    }

    /// Every source, for an explicit full poll.
    pub(crate) fn all() -> Self {
        let mut due = Self::default();
        for source in PollSource::ALL {
            due.insert(source);
        }
        due
    }

    fn insert(&mut self, source: PollSource) {
        self.0 |= source.bit();
    }
}

/// At most one deadline per source, kept sorted by time.
#[derive(Clone, Debug)]
pub(crate) struct PollDeadlines {
    entries: Vec<(Instant, PollSource)>,
}

impl PollDeadlines {
    /// Every source starts due at `now`, so the first tick polls everything.
    pub(crate) fn all_due(now: Instant) -> Self {
        Self {
            entries: PollSource::ALL
                .iter()
                .map(|&source| (now, source))
                .collect(),
        }
    }

    /// Sources whose deadline is at or before `now`.
    pub(crate) fn due(&self, now: Instant) -> PollDue {
        let mut due = PollDue::default();
        for &(at, source) in &self.entries {
            if at > now {
                break;
            }
            due.insert(source);
        }
        due
    }

    /// Earliest deadline strictly after `now`. Overdue entries are handled by the
    /// current tick; arming a timer for them would only spin.
    pub(crate) fn next_after(&self, now: Instant) -> Option<Instant> {
        self.entries.iter().map(|&(at, _)| at).find(|&at| at > now)
    }

    /// Delay until the next deadline, for arming the driving timer.
    pub(crate) fn next_delay(&self, now: Instant) -> Option<Duration> {
        self.next_after(now).map(|at| at.duration_since(now))
    }

    /// Whether the earliest upcoming deadline is the keyboard/IME poll, so
    /// the driving timer can arm exactly instead of with background
    /// tolerance that would add up to 50 ms to the indicator.
    pub(crate) fn next_is_keyboard(&self, now: Instant) -> bool {
        self.entries
            .iter()
            .find(|&&(at, _)| at > now)
            .is_some_and(|&(_, source)| source == PollSource::Keyboard)
    }

    /// Re-arms one source, replacing its previous deadline: a source is never listed
    /// twice and the list stays sorted.
    pub(crate) fn note(&mut self, source: PollSource, at: Instant) {
        self.entries.retain(|&(_, entry)| entry != source);
        let index = self.entries.partition_point(|&(time, _)| time <= at);
        self.entries.insert(index, (at, source));
    }

    /// Re-arms one source only when `at` is earlier than its current deadline.
    /// A state-dependent re-arm must never push a deadline out: it is computed
    /// before the due check, so moving it past `now` would starve the source.
    pub(crate) fn note_min(&mut self, source: PollSource, at: Instant) {
        if let Some(&(current, _)) = self.entries.iter().find(|&&(_, entry)| entry == source)
            && current <= at
        {
            return;
        }
        self.note(source, at);
    }

    /// Number of scheduled sources.
    #[cfg(test)]
    pub(crate) fn scheduled(&self) -> usize {
        self.entries.len()
    }
}

impl Default for PollDeadlines {
    fn default() -> Self {
        Self::all_due(Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    #[test]
    fn due_selects_exactly_the_sources_whose_deadline_passed() {
        let now = Instant::now();
        let mut deadlines = PollDeadlines::all_due(now);
        deadlines.note(PollSource::Sensors, at(now, 2000));
        deadlines.note(PollSource::Media, at(now, 1000));
        deadlines.note(PollSource::Brightness, at(now, 30_000));

        let due = deadlines.due(now);
        assert!(due.any());
        assert!(!due.contains(PollSource::Media));
        assert!(!due.contains(PollSource::Sensors));
        assert!(!due.contains(PollSource::Brightness));

        let due = deadlines.due(at(now, 1000));
        assert!(due.contains(PollSource::Media));
        assert!(!due.contains(PollSource::Sensors));

        let due = deadlines.due(at(now, 2000));
        assert!(due.contains(PollSource::Media));
        assert!(due.contains(PollSource::Sensors));
        assert!(!due.contains(PollSource::Brightness));
    }

    #[test]
    fn arm_targets_the_earliest_deadline_still_ahead() {
        let now = Instant::now();
        let mut deadlines = PollDeadlines::all_due(now);
        // Overdue entries must not drive the timer.
        deadlines.note(PollSource::Sensors, at(now, 500));
        deadlines.note(PollSource::Prayer, at(now, 1500));
        deadlines.note(PollSource::Brightness, at(now, 30_000));
        assert_eq!(deadlines.next_delay(now), Some(Duration::from_millis(500)));
        assert_eq!(
            deadlines.next_delay(at(now, 700)),
            Some(Duration::from_millis(800))
        );
        assert_eq!(deadlines.next_after(at(now, 30_000)), None);
    }

    #[test]
    fn next_is_keyboard_only_when_keyboard_deadline_is_earliest() {
        let now = Instant::now();
        let mut deadlines = PollDeadlines::all_due(now);
        for source in PollSource::ALL {
            deadlines.note(source, at(now, 2000));
        }
        deadlines.note(PollSource::Keyboard, at(now, 150));
        assert!(deadlines.next_is_keyboard(now));
        deadlines.note(PollSource::Sensors, at(now, 100));
        assert!(!deadlines.next_is_keyboard(now));
    }

    #[test]
    fn a_long_ttl_source_is_not_polled_every_tick() {
        let now = Instant::now();
        let mut deadlines = PollDeadlines::all_due(now);
        deadlines.note(PollSource::Sensors, at(now, 2000));
        deadlines.note(PollSource::Brightness, at(now, 30_000));
        // One tick per second: brightness stays out of the due set until its own
        // deadline, the 2 s sensor group runs every other tick.
        for second in 1..30 {
            let tick = at(now, second * 1000);
            let due = deadlines.due(tick);
            assert!(
                !due.contains(PollSource::Brightness),
                "brightness polled at {second} s"
            );
            assert_eq!(
                due.contains(PollSource::Sensors),
                second.is_multiple_of(2),
                "sensor deadline at {second} s"
            );
            if due.contains(PollSource::Sensors) {
                deadlines.note(PollSource::Sensors, tick + Duration::from_secs(2));
            }
        }
        assert!(
            deadlines
                .due(at(now, 30_000))
                .contains(PollSource::Brightness)
        );
    }

    #[test]
    fn note_min_never_starves_a_source_by_pushing_its_deadline_out() {
        let now = Instant::now();
        let mut deadlines = PollDeadlines::all_due(now);
        // The source ran and armed its next deadline.
        deadlines.note(PollSource::Weather, at(now, 2000));
        // A state-dependent re-arm before the due check must not push it out.
        deadlines.note_min(PollSource::Weather, at(now, 4000));
        assert!(deadlines.due(at(now, 2000)).contains(PollSource::Weather));
        // A retry instant that appeared still pulls the deadline in.
        deadlines.note_min(PollSource::Weather, at(now, 500));
        assert!(deadlines.due(at(now, 500)).contains(PollSource::Weather));
        assert_eq!(deadlines.scheduled(), PollSource::ALL.len());
    }

    #[test]
    fn noting_a_source_replaces_its_deadline_and_keeps_the_list_sorted() {
        let now = Instant::now();
        let mut deadlines = PollDeadlines::all_due(now);
        deadlines.note(PollSource::Feeds, at(now, 5000));
        deadlines.note(PollSource::Feeds, at(now, 1000));
        assert_eq!(deadlines.scheduled(), PollSource::ALL.len());
        assert_eq!(deadlines.next_after(now), Some(at(now, 1000)));
        // The replaced 5 s deadline is gone; the other sources stay due at `now`.
        assert!(!deadlines.due(at(now, 999)).contains(PollSource::Feeds));
        assert!(deadlines.due(at(now, 1000)).contains(PollSource::Feeds));
        assert!(deadlines.due(at(now, 1000)).contains(PollSource::Sensors));
    }
}
