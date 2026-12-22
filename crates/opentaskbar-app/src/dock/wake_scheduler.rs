//! One coalesced USER timer for the dock's periodic UI wake sources.
//!
//! Each dock window owns several independent periodic activities (widget
//! refresh, close watching, the seconds clock). Giving each its own Win32 timer
//! means a separate message and thread wake for every period. This scheduler
//! keeps one deadline list per window, arms a single timer at the earliest
//! deadline, and lets sources whose deadline is close run in the same wake.
//!
//! The animation timers (`TIMER_WIDGET_ANIM`) and the VSync producer stay on
//! their own clocks: they are frame-paced and must not be delayed by a batch.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetCoalescableTimer, SetTimer};

/// Periodic UI work driven by the coalesced timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WakeSource {
    Widgets,
    WindowClose,
    ClockSecond,
    Poll,
}

impl WakeSource {
    const fn bit(self) -> u8 {
        match self {
            Self::Widgets => 1 << 0,
            Self::WindowClose => 1 << 1,
            Self::ClockSecond => 1 << 2,
            Self::Poll => 1 << 3,
        }
    }

    /// How early this source may run to share a wake with an earlier one.
    /// The clock must stay exact: it paints the wall-clock second.
    const fn slack(self) -> Duration {
        match self {
            Self::Widgets => Duration::from_millis(250),
            Self::WindowClose | Self::Poll => Duration::from_millis(50),
            Self::ClockSecond => Duration::ZERO,
        }
    }

    /// How late the OS may run this deadline to batch it with other timers.
    const fn tolerance(self) -> Tolerance {
        match self {
            Self::Widgets | Self::Poll => Tolerance::Background,
            Self::WindowClose | Self::ClockSecond => Tolerance::Exact,
        }
    }
}

/// The sources a wake may run, as a small bit set (no allocation on the UI thread).
#[derive(Clone, Copy, Default)]
pub(crate) struct WakeBatch(u8);

impl WakeBatch {
    pub(crate) fn contains(self, source: WakeSource) -> bool {
        self.0 & source.bit() != 0
    }

    pub(crate) const fn all() -> Self {
        Self(u8::MAX)
    }

    pub(crate) const fn only(source: WakeSource) -> Self {
        Self(source.bit())
    }

    const fn allows(self, source: WakeSource) -> bool {
        self.0 & source.bit() != 0
    }

    fn insert(&mut self, source: WakeSource) {
        self.0 |= source.bit();
    }
}

/// How late the OS may run a deadline to batch it with other timers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tolerance {
    Exact,
    Background,
}

impl Tolerance {
    const BACKGROUND_MS: u32 = 50;

    const fn ms(self) -> u32 {
        match self {
            Self::Exact => 0,
            Self::Background => Self::BACKGROUND_MS,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Wake {
    deadline: Instant,
    source: WakeSource,
}

/// What the OS timer should be armed with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ArmPlan {
    pub(crate) delay_ms: u32,
    pub(crate) tolerance_ms: u32,
}

/// Deadline list for one window: at most one entry per source, ascending by
/// deadline. Tiny (4 entries today), so a sorted `Vec` beats a heap.
#[derive(Default)]
pub(crate) struct WakeScheduler {
    entries: Vec<Wake>,
    armed: Option<(Instant, u32)>,
    arm_failures: u8,
    next_recovery_at: Option<Instant>,
}

const MAX_ARM_RETRIES: u8 = 5;

const fn recovery_backoff(attempt: u8) -> Duration {
    let raw = attempt.saturating_sub(1);
    let shift = if raw > 4 { 4 } else { raw };
    Duration::from_millis(250u64 << shift)
}

impl WakeScheduler {
    /// Registers or moves a source to an absolute deadline.
    pub(crate) fn set_at(&mut self, source: WakeSource, deadline: Instant) {
        match self.entries.iter_mut().find(|wake| wake.source == source) {
            Some(wake) => wake.deadline = deadline,
            None => self.entries.push(Wake { deadline, source }),
        }
        self.entries.sort_unstable_by_key(|wake| wake.deadline);
    }

    pub(crate) fn cancel(&mut self, source: WakeSource) {
        let before = self.entries.len();
        self.entries.retain(|wake| wake.source != source);
        if self.entries.len() != before {
            self.armed = None;
        }
    }

    pub(crate) fn cancel_all(&mut self) {
        self.entries.clear();
        self.armed = None;
        self.next_recovery_at = None;
    }

    pub(crate) fn recovery_due(&self, now: Instant) -> bool {
        !self.entries.is_empty() && self.next_recovery_at.is_some_and(|at| now >= at)
    }

    pub(crate) fn reset_recovery(&mut self) {
        self.arm_failures = 0;
        self.next_recovery_at = None;
    }

    pub(crate) fn contains(&self, source: WakeSource) -> bool {
        self.entries.iter().any(|wake| wake.source == source)
    }

    /// Removes and returns the sources due now: the earliest always (it is why
    /// the timer fired), later ones only within their own slack.
    pub(crate) fn take_due(&mut self, now: Instant) -> WakeBatch {
        self.take_due_allowing(now, WakeBatch::all())
    }

    /// Like [`Self::take_due`], but only sources in `allowed` are taken; the
    /// others keep their deadlines for the main loop (tray flyout nested loop).
    pub(crate) fn take_due_allowing(&mut self, now: Instant, allowed: WakeBatch) -> WakeBatch {
        let mut batch = WakeBatch::default();
        let Some(index) = self
            .entries
            .iter()
            .position(|wake| allowed.allows(wake.source))
        else {
            return batch;
        };
        // Invalidate the cached OS arm unconditionally whenever an entry is consumed.
        self.armed = None;
        let earliest = self.entries.remove(index);
        batch.insert(earliest.source);
        self.entries.retain(|wake| {
            if allowed.allows(wake.source) && wake.deadline <= now + wake.source.slack() {
                batch.insert(wake.source);
                false
            } else {
                true
            }
        });
        batch
    }

    /// Takes due sources only when the earliest deadline has actually passed.
    /// A stale or duplicate `WM_TIMER` (queued before a suspend disarmed the
    /// timer) must not consume the next deadline up to one interval early.
    pub(crate) fn take_due_if_ready(&mut self, now: Instant) -> Option<WakeBatch> {
        let ready = self
            .next_deadline(WakeBatch::all())
            .is_some_and(|deadline| deadline <= now);
        if !ready {
            return None;
        }
        self.armed = None;
        Some(self.take_due(now))
    }

    /// Earliest deadline among `allowed` sources.
    pub(crate) fn next_deadline(&self, allowed: WakeBatch) -> Option<Instant> {
        self.entries
            .iter()
            .find(|wake| allowed.allows(wake.source))
            .map(|wake| wake.deadline)
    }

    /// Pure arm decision so the clamping and tolerance rules are unit-testable.
    pub(crate) fn arm_plan(&self, now: Instant, allowed: WakeBatch) -> Option<ArmPlan> {
        let next = self
            .entries
            .iter()
            .find(|wake| allowed.allows(wake.source))?;
        let delay_ms = next
            .deadline
            .saturating_duration_since(now)
            .as_millis()
            .clamp(1, u128::from(u32::MAX)) as u32;
        Some(ArmPlan {
            delay_ms,
            tolerance_ms: next.source.tolerance().ms(),
        })
    }

    /// Arms the window's timer at the earliest deadline, or kills it when empty.
    pub(crate) fn arm(&mut self, hwnd: HWND, timer_id: usize) -> bool {
        self.arm_allowing(hwnd, timer_id, WakeBatch::all())
    }

    /// Arms the timer at the earliest deadline among `allowed` sources. Used by
    /// the tray flyout nested loop, which only serves the poll source; other
    /// deadlines stay queued for the main loop.
    pub(crate) fn arm_allowing(&mut self, hwnd: HWND, timer_id: usize, allowed: WakeBatch) -> bool {
        let now = Instant::now();
        if self.entries.iter().all(|wake| !allowed.allows(wake.source)) {
            if self.entries.is_empty() {
                // SAFETY: stopping this window's own scheduler timer.
                unsafe { KillTimer(hwnd, timer_id) };
                self.armed = None;
                self.arm_failures = 0;
                self.next_recovery_at = None;
            }
            return true;
        }
        let mut last_plan = None;
        let ok = self.arm_with_fn(now, allowed, |plan| {
            last_plan = Some(plan);
            // SAFETY: arming this window's own timer; the id is owned by the dock.
            unsafe {
                let result = if plan.tolerance_ms == 0 {
                    SetTimer(hwnd, timer_id, plan.delay_ms, None)
                } else {
                    let coalesced =
                        SetCoalescableTimer(hwnd, timer_id, plan.delay_ms, None, plan.tolerance_ms);
                    if coalesced != 0 {
                        coalesced
                    } else {
                        SetTimer(hwnd, timer_id, plan.delay_ms, None)
                    }
                };
                result != 0
            }
        });
        if !ok && let Some(plan) = last_plan {
            let n = self.arm_failures;
            if n <= MAX_ARM_RETRIES {
                opentaskbar_core::log::warn(format!(
                    "WakeScheduler failed to arm timer {timer_id} (delay={}ms, tol={}ms, attempt={n}/{MAX_ARM_RETRIES})",
                    plan.delay_ms, plan.tolerance_ms
                ));
            }
        }
        ok
    }

    fn arm_with_fn(
        &mut self,
        now: Instant,
        allowed: WakeBatch,
        try_arm: impl FnOnce(ArmPlan) -> bool,
    ) -> bool {
        let Some(next) = self
            .entries
            .iter()
            .find(|wake| allowed.allows(wake.source))
            .copied()
        else {
            return true;
        };
        let Some(plan) = self.arm_plan(now, allowed) else {
            return true;
        };
        if let Some((armed_deadline, armed_tol)) = self.armed
            && armed_tol == plan.tolerance_ms
            && armed_deadline
                .max(next.deadline)
                .saturating_duration_since(armed_deadline.min(next.deadline))
                <= Duration::from_millis(2)
        {
            return true;
        }
        if try_arm(plan) {
            self.armed = Some((next.deadline, plan.tolerance_ms));
            self.arm_failures = 0;
            self.next_recovery_at = None;
            true
        } else {
            self.armed = None;
            self.arm_failures = self.arm_failures.saturating_add(1);
            self.next_recovery_at = if self.arm_failures <= MAX_ARM_RETRIES {
                Some(now + recovery_backoff(self.arm_failures))
            } else {
                None
            };
            false
        }
    }

    /// Stops the timer without dropping the deadlines (suspension, teardown).
    pub(crate) fn disarm(&mut self, hwnd: HWND, timer_id: usize) {
        self.armed = None;
        // SAFETY: stopping this window's own scheduler timer; a missing timer is a no-op.
        unsafe {
            KillTimer(hwnd, timer_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn due_batch_takes_the_earliest_and_close_sources_only() {
        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at(WakeSource::WindowClose, now + Duration::from_millis(10));
        wakes.set_at(WakeSource::Widgets, now + Duration::from_millis(200));
        wakes.set_at(WakeSource::ClockSecond, now + Duration::from_millis(900));

        let batch = wakes.take_due(now);
        // Close is the reason the timer fired; widgets is inside its 250 ms slack.
        assert!(batch.contains(WakeSource::WindowClose));
        assert!(batch.contains(WakeSource::Widgets));
        assert!(!batch.contains(WakeSource::ClockSecond));
        assert!(wakes.contains(WakeSource::ClockSecond));
        assert!(!wakes.contains(WakeSource::Widgets));
    }

    #[test]
    fn a_stale_timer_does_not_consume_the_next_deadline() {
        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at(WakeSource::Poll, now + Duration::from_millis(400));

        // A duplicate WM_TIMER from a previous arm arrives before the deadline.
        assert!(wakes.take_due_if_ready(now).is_none());
        assert!(wakes.contains(WakeSource::Poll));

        // The real timer fires at the deadline and is served.
        let batch = wakes
            .take_due_if_ready(now + Duration::from_millis(400))
            .unwrap();
        assert!(batch.contains(WakeSource::Poll));
        assert!(!wakes.contains(WakeSource::Poll));
    }

    #[test]
    fn the_seconds_clock_never_runs_early() {
        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at(WakeSource::Widgets, now);
        wakes.set_at(WakeSource::ClockSecond, now + Duration::from_millis(100));

        let batch = wakes.take_due(now);
        assert!(batch.contains(WakeSource::Widgets));
        assert!(!batch.contains(WakeSource::ClockSecond));
    }

    #[test]
    fn set_at_replaces_and_cancel_removes() {
        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at(WakeSource::Widgets, now + Duration::from_millis(500));
        wakes.set_at(WakeSource::Widgets, now + Duration::from_millis(50));
        assert_eq!(wakes.entries.len(), 1);
        assert_eq!(
            wakes
                .arm_plan(now, WakeBatch::all())
                .map(|plan| plan.delay_ms),
            Some(50)
        );

        wakes.cancel(WakeSource::Widgets);
        assert!(!wakes.contains(WakeSource::Widgets));
        assert_eq!(wakes.arm_plan(now, WakeBatch::all()), None);
    }

    #[test]
    fn arm_plan_clamps_past_deadlines_and_picks_tolerance() {
        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at(
            WakeSource::Widgets,
            now.checked_sub(Duration::from_millis(5)).unwrap_or(now),
        );
        let plan = wakes.arm_plan(now, WakeBatch::all()).unwrap();
        assert_eq!(plan.delay_ms, 1);
        assert_eq!(plan.tolerance_ms, Tolerance::BACKGROUND_MS);

        wakes.cancel(WakeSource::Widgets);
        wakes.set_at(WakeSource::ClockSecond, now + Duration::from_millis(30));
        let plan = wakes.arm_plan(now, WakeBatch::all()).unwrap();
        assert_eq!(plan.delay_ms, 30);
        assert_eq!(plan.tolerance_ms, 0);
    }

    #[test]
    fn filtered_batch_leaves_other_sources_queued() {
        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at(WakeSource::Widgets, now);
        wakes.set_at(WakeSource::Poll, now + Duration::from_millis(20));

        let batch = wakes.take_due_allowing(now, WakeBatch::only(WakeSource::Poll));
        assert!(batch.contains(WakeSource::Poll));
        assert!(!batch.contains(WakeSource::Widgets));
        assert!(wakes.contains(WakeSource::Widgets));
        assert!(!wakes.contains(WakeSource::Poll));
    }

    #[test]
    fn arm_failure_uses_bounded_backoff_and_recovers_on_success() {
        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at(WakeSource::Poll, now + Duration::from_millis(100));

        for attempt in 1..=MAX_ARM_RETRIES {
            assert!(!wakes.arm_with_fn(now, WakeBatch::all(), |_| false));
            assert_eq!(wakes.arm_failures, attempt);
            let expected = now + recovery_backoff(attempt);
            assert_eq!(wakes.next_recovery_at, Some(expected));
            assert!(!wakes.recovery_due(expected.checked_sub(Duration::from_millis(1)).unwrap()));
            assert!(wakes.recovery_due(expected));
        }
        // After exhausting bounded retries, automatic recovery stops until reset.
        assert!(!wakes.arm_with_fn(now, WakeBatch::all(), |_| false));
        assert_eq!(wakes.next_recovery_at, None);
        assert!(!wakes.recovery_due(now + Duration::from_secs(60)));

        wakes.reset_recovery();
        assert!(wakes.arm_with_fn(now, WakeBatch::all(), |_| true));
        assert_eq!(wakes.arm_failures, 0);
        assert_eq!(wakes.next_recovery_at, None);
    }
}
