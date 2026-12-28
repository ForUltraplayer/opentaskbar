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

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{FILETIME, HWND};
use windows_sys::Win32::System::Threading::{
    CloseThreadpoolTimer, CreateThreadpoolTimer, PTP_CALLBACK_INSTANCE, PTP_TIMER,
    SetThreadpoolTimer, WaitForThreadpoolTimerCallbacks,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    KillTimer, PostMessageW, SetCoalescableTimer, SetTimer, WM_TIMER,
};

/// Periodic UI work driven by the coalesced timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WakeSource {
    Widgets,
    WindowClose,
    ClockSecond,
    Poll,
    ClockHand,
    /// The next turn of a rotating widget group.
    WidgetRotation,
    /// A chip expands under a resting pointer or collapses after it.
    WidgetExpand,
}

impl WakeSource {
    const fn bit(self) -> u8 {
        match self {
            Self::Widgets => 1 << 0,
            Self::WindowClose => 1 << 1,
            Self::ClockSecond => 1 << 2,
            Self::Poll => 1 << 3,
            Self::ClockHand => 1 << 4,
            Self::WidgetRotation => 1 << 5,
            Self::WidgetExpand => 1 << 6,
        }
    }

    /// How early this source may run to share a wake with an earlier one.
    /// The clock must stay exact: it paints the wall-clock second.
    pub(super) const fn slack(self) -> Duration {
        match self {
            Self::Widgets | Self::WidgetRotation => Duration::from_millis(250),
            Self::WindowClose | Self::Poll => Duration::from_millis(50),
            Self::ClockSecond | Self::ClockHand | Self::WidgetExpand => Duration::ZERO,
        }
    }

    /// How late the OS may run this deadline to batch it with other timers.
    const fn tolerance(self) -> Tolerance {
        match self {
            Self::Widgets | Self::Poll | Self::WidgetRotation => Tolerance::Background,
            Self::WindowClose | Self::ClockSecond | Self::ClockHand | Self::WidgetExpand => {
                Tolerance::Exact
            }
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
    /// Arm with zero OS tolerance even for a background source (the
    /// keyboard/IME deadline, where 50 ms of coalescing is visible lag).
    exact: bool,
}

/// What the OS timer should be armed with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ArmPlan {
    pub(crate) delay_ms: u32,
    pub(crate) tolerance_ms: u32,
}

/// Deadline list for one window: at most one entry per source, ascending by
/// deadline. Tiny (7 entries at most), so a sorted `Vec` beats a heap.
#[derive(Default)]
pub(crate) struct WakeScheduler {
    entries: Vec<Wake>,
    armed: Option<(Instant, u32)>,
    arm_defer_depth: u32,
}

impl WakeScheduler {
    /// Registers or moves a source to an absolute deadline.
    pub(crate) fn set_at(&mut self, source: WakeSource, deadline: Instant) {
        self.set_at_exact(source, deadline, false);
    }

    /// Like [`Self::set_at`], with an explicit exactness for this deadline.
    pub(crate) fn set_at_exact(&mut self, source: WakeSource, deadline: Instant, exact: bool) {
        match self.entries.iter_mut().find(|wake| wake.source == source) {
            Some(wake) => {
                wake.deadline = deadline;
                wake.exact = exact;
            }
            None => self.entries.push(Wake {
                deadline,
                source,
                exact,
            }),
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
    }

    pub(crate) fn begin_arm_batch(&mut self) {
        self.arm_defer_depth = self.arm_defer_depth.saturating_add(1);
    }

    pub(crate) fn end_arm_batch(&mut self) {
        self.arm_defer_depth = self.arm_defer_depth.saturating_sub(1);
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
            tolerance_ms: if next.exact {
                Tolerance::Exact.ms()
            } else {
                next.source.tolerance().ms()
            },
        })
    }

    /// Arms the timer at the earliest deadline among `allowed` sources. Used by
    /// the tray flyout nested loop, which only serves the poll source; other
    /// deadlines stay queued for the main loop.
    pub(crate) fn arm_allowing(&mut self, hwnd: HWND, timer_id: usize, allowed: WakeBatch) -> bool {
        if self.arm_defer_depth > 0 {
            return true;
        }
        let now = Instant::now();
        if self.entries.iter().all(|wake| !allowed.allows(wake.source)) {
            if self.entries.is_empty() {
                // SAFETY: stopping this window's own scheduler timer.
                unsafe { KillTimer(hwnd, timer_id) };
                self.armed = None;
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
            static FAIL_COUNT: AtomicU32 = AtomicU32::new(0);
            let n = FAIL_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 4 || n.is_power_of_two() {
                opentaskbar_core::log::warn(format!(
                    "WakeScheduler failed to arm timer {timer_id} (delay={}ms, tol={}ms, count={n})",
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
        if self.arm_defer_depth > 0 {
            return true;
        }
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
            true
        } else {
            self.armed = None;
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

/// Delivers `WM_TIMER` through a threadpool timer when the USER timer cannot be
/// armed (handle quota, invalid window timer). The posted message reuses the
/// normal timer dispatch, so the scheduler keeps serving deadlines instead of
/// stopping after a single failure. One timer object is reused; each deadline
/// schedules at most one delivery, and a successful arm simply leaves the next
/// posted tick to the existing stale-timer guard.
pub(crate) struct WakeFallback {
    timer: PTP_TIMER,
    context: Box<WakeFallbackContext>,
}

struct WakeFallbackContext {
    /// Window to post to; zero while cancelled or torn down.
    hwnd: AtomicIsize,
    /// Set once by `cancel`: the fallback is never re-armed after shutdown.
    cancelled: AtomicBool,
}

unsafe extern "system" fn wake_fallback_callback(
    _instance: PTP_CALLBACK_INSTANCE,
    context: *mut c_void,
    _timer: PTP_TIMER,
) {
    // SAFETY: `context` points at the `WakeFallbackContext` owned by the
    // `WakeFallback` that scheduled this callback; Drop cancels and waits for
    // pending callbacks before freeing it.
    let context = unsafe { &*(context as *const WakeFallbackContext) };
    if context.cancelled.load(Ordering::Acquire) {
        return;
    }
    let hwnd = context.hwnd.load(Ordering::Acquire);
    if hwnd != 0 {
        // SAFETY: posting to the scheduler's own window; a destroyed window
        // makes PostMessage fail without side effects.
        unsafe {
            PostMessageW(hwnd as HWND, WM_TIMER, super::TIMER_SCHEDULER, 0);
        }
    }
}

impl WakeFallback {
    /// Creates the reusable fallback timer, or `None` when the threadpool
    /// timer itself cannot be created.
    pub(crate) fn new() -> Option<Self> {
        let context = Box::new(WakeFallbackContext {
            hwnd: AtomicIsize::new(0),
            cancelled: AtomicBool::new(false),
        });
        // SAFETY: the callback only reads `context`, which the returned value
        // keeps alive until Drop cancels and waits for pending callbacks.
        let timer = unsafe {
            CreateThreadpoolTimer(
                Some(wake_fallback_callback),
                &raw const *context as *mut c_void,
                std::ptr::null(),
            )
        };
        if timer == 0 {
            return None;
        }
        Some(Self { timer, context })
    }

    /// Schedules one `WM_TIMER` delivery after `delay`; a no-op after shutdown.
    pub(crate) fn schedule(&self, hwnd: HWND, delay: Duration) {
        if self.context.cancelled.load(Ordering::Acquire) {
            return;
        }
        self.context.hwnd.store(hwnd as isize, Ordering::Release);
        // Relative due time: negative 100 ns units. Clamped away from zero so a
        // rounding to 0 does not become "fire immediately, repeatedly".
        let due_100ns = i64::try_from(delay.as_nanos().div_ceil(100))
            .unwrap_or(i64::MAX / 2)
            .clamp(1, i64::MAX / 2);
        let due = -due_100ns;
        let due = FILETIME {
            dwLowDateTime: due as u32,
            dwHighDateTime: (due >> 32) as u32,
        };
        // SAFETY: one-shot (zero period) on our own timer object.
        unsafe {
            SetThreadpoolTimer(self.timer, &raw const due, 0, 0);
        }
    }

    /// Stops delivering permanently: pending and future callbacks become no-ops.
    pub(crate) fn cancel(&self) {
        self.context.cancelled.store(true, Ordering::Release);
        self.context.hwnd.store(0, Ordering::Release);
        // SAFETY: cancels this timer; a running callback sees `cancelled`.
        unsafe {
            SetThreadpoolTimer(self.timer, std::ptr::null(), 0, 0);
        }
    }
}

impl Drop for WakeFallback {
    fn drop(&mut self) {
        self.cancel();
        // SAFETY: wait for a possibly running callback before the context is freed.
        unsafe {
            WaitForThreadpoolTimerCallbacks(self.timer, 1);
            CloseThreadpoolTimer(self.timer);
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
    fn every_source_has_its_own_bit_and_an_expansion_never_runs_early() {
        let sources = [
            WakeSource::Widgets,
            WakeSource::WindowClose,
            WakeSource::ClockSecond,
            WakeSource::Poll,
            WakeSource::WidgetRotation,
            WakeSource::WidgetExpand,
        ];
        let bits = sources
            .iter()
            .fold(0_u8, |bits, source| bits | source.bit());
        assert_eq!(bits.count_ones() as usize, sources.len());

        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at(WakeSource::Widgets, now);
        wakes.set_at(WakeSource::WidgetRotation, now + Duration::from_millis(200));
        wakes.set_at(WakeSource::WidgetExpand, now + Duration::from_millis(100));
        // A turn joins the widget refresh, a pointer delay does not.
        let batch = wakes.take_due(now);
        assert!(batch.contains(WakeSource::WidgetRotation));
        assert!(!batch.contains(WakeSource::WidgetExpand));
        assert!(wakes.contains(WakeSource::WidgetExpand));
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
    fn exact_deadline_arms_without_background_tolerance() {
        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at_exact(WakeSource::Widgets, now + Duration::from_millis(150), true);
        let plan = wakes.arm_plan(now, WakeBatch::all()).unwrap();
        assert_eq!(plan.delay_ms, 150);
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
    fn deferred_arm_batch_suppresses_intermediate_arm_calls() {
        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at(WakeSource::Poll, now + Duration::from_millis(200));

        let mut calls = 0u32;
        wakes.begin_arm_batch();
        for _ in 0..4 {
            assert!(wakes.arm_with_fn(now, WakeBatch::all(), |_| {
                calls += 1;
                false
            }));
        }
        wakes.end_arm_batch();
        assert_eq!(calls, 0);
        assert!(!wakes.arm_with_fn(now, WakeBatch::all(), |_| {
            calls += 1;
            false
        }));
        assert_eq!(calls, 1);
    }

    #[test]
    fn clock_hand_runs_only_at_its_own_deadline_and_cancels_cleanly() {
        let now = Instant::now();
        let mut wakes = WakeScheduler::default();
        wakes.set_at(WakeSource::Widgets, now);
        wakes.set_at(WakeSource::ClockHand, now + Duration::from_millis(30));
        wakes.set_at(WakeSource::ClockSecond, now + Duration::from_millis(1000));

        // Zero slack: ClockHand stays queued when Widgets fires earlier.
        let batch = wakes.take_due(now);
        assert!(batch.contains(WakeSource::Widgets));
        assert!(!batch.contains(WakeSource::ClockHand));
        assert!(!batch.contains(WakeSource::ClockSecond));
        assert!(wakes.contains(WakeSource::ClockHand));
        assert!(wakes.contains(WakeSource::ClockSecond));

        // Exact tolerance when ClockHand is the next deadline.
        let plan = wakes.arm_plan(now, WakeBatch::all()).unwrap();
        assert_eq!(plan.delay_ms, 30);
        assert_eq!(plan.tolerance_ms, 0);

        // At its own deadline ClockHand is taken while ClockSecond stays queued.
        let due_at = now + Duration::from_millis(30);
        let batch = wakes.take_due(due_at);
        assert!(batch.contains(WakeSource::ClockHand));
        assert!(!batch.contains(WakeSource::ClockSecond));
        assert!(wakes.contains(WakeSource::ClockSecond));

        // Cancelling ClockHand leaves other sources untouched.
        wakes.set_at(WakeSource::Widgets, due_at + Duration::from_millis(200));
        wakes.set_at(WakeSource::ClockHand, due_at + Duration::from_millis(30));
        wakes.cancel(WakeSource::ClockHand);
        assert!(!wakes.contains(WakeSource::ClockHand));
        assert!(wakes.contains(WakeSource::Widgets));
        assert!(wakes.contains(WakeSource::ClockSecond));
    }

    #[test]
    fn wake_fallback_schedules_cancels_and_drops_cleanly() {
        let fallback = WakeFallback::new().expect("threadpool timer");
        fallback.schedule(std::ptr::null_mut(), Duration::from_millis(5));
        fallback.cancel();
        // A cancelled fallback refuses further scheduling.
        fallback.schedule(std::ptr::null_mut(), Duration::from_millis(5));
        drop(fallback);
    }
}
