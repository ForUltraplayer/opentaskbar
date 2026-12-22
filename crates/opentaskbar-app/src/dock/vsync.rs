//! One process-wide VSync producer shared by every dock window.
//!
//! Each dock used to spawn its own `dock-vsync` thread, so a multi-monitor
//! process paid one parked thread, one condvar wait and one `DwmFlush` (or fps
//! sleep) per monitor. The producer here owns a single frame clock and iterates
//! the registered dock targets instead: every target keeps its own animation
//! flag, pending-tick latch, shutdown flag and target FPS, so per-monitor pacing
//! is unchanged while the process keeps exactly one VSync thread.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::WM_APP_VSYNC;
use super::state::AnimSignal;

/// Upper bound for joining the producer after the last dock unregisters.
/// The producer's longest uninterruptible wait is one `DwmFlush`; every other
/// wait is a bounded frame sleep that a wake interrupts.
const JOIN_DEADLINE: Duration = Duration::from_millis(1000);

/// A posted tick that the window never consumed is re-posted after this age,
/// so a lost `WM_APP_VSYNC` cannot freeze an animation loop forever.
const STUCK_TICK_GRACE: Duration = Duration::from_millis(120);

/// Shortest frame interval the producer accepts (the previous per-dock
/// thread used the same `fps.max(15)` floor).
const MIN_FPS: u32 = 15;

/// The producer only waits, sleeps and posts ticks; a compact stack keeps its
/// reserved address space a fraction of the 2 MiB default.
const VSYNC_STACK_SIZE: usize = 256 * 1024;

/// One dock window served by the shared producer.
struct VsyncTarget {
    hwnd: usize,
    anim_signal: Arc<AnimSignal>,
    tick_pending: Arc<AtomicBool>,
    target_fps: Arc<AtomicU32>,
    shutdown: Arc<AtomicBool>,
    /// Producer-owned: when this target is next due for a tick.
    next_due: Instant,
    /// Producer-owned: when a tick was last successfully posted.
    last_post: Instant,
}

impl VsyncTarget {
    fn new(
        hwnd: usize,
        anim_signal: Arc<AnimSignal>,
        tick_pending: Arc<AtomicBool>,
        target_fps: Arc<AtomicU32>,
        shutdown: Arc<AtomicBool>,
    ) -> Self {
        let now = Instant::now();
        Self {
            hwnd,
            anim_signal,
            tick_pending,
            target_fps,
            shutdown,
            next_due: now,
            last_post: now,
        }
    }

    fn is_active(&self) -> bool {
        self.anim_signal.active()
    }

    /// Posts at most one tick for this target and moves its deadline forward.
    /// `post` returns whether the message reached the window's queue.
    fn tick(&mut self, now: Instant, post: &mut impl FnMut(usize) -> bool) {
        let fps = self.target_fps.load(Ordering::Relaxed);
        if fps != 0 && now < self.next_due {
            return;
        }
        let interval = frame_interval(fps);
        if !self.tick_pending.swap(true, Ordering::AcqRel) {
            if post(self.hwnd) {
                self.last_post = now;
            } else {
                self.tick_pending.store(false, Ordering::Release);
            }
        } else if now.saturating_duration_since(self.last_post) > STUCK_TICK_GRACE {
            // The pending tick never reached the window (a modal message loop
            // swallowed it, or the post was lost). Force a fresh one so the
            // animation loop cannot freeze forever. The old message may still
            // sit in the queue: the consumer then sees two ticks, and each one
            // just steps the time-based animation once, so the duplicate is
            // harmless. `wndproc` additionally re-posts at most one VSync per
            // modal visit and recovers dropped ones when the modal guard exits.
            self.tick_pending.store(false, Ordering::Release);
            if !self.tick_pending.swap(true, Ordering::AcqRel) {
                if post(self.hwnd) {
                    self.last_post = now;
                } else {
                    self.tick_pending.store(false, Ordering::Release);
                }
            }
        }
        self.next_due = if fps == 0 { now } else { now + interval };
    }
}

#[derive(Default)]
struct SchedulerState {
    targets: Vec<VsyncTarget>,
    stop: bool,
    thread: Option<JoinHandle<()>>,
}

impl SchedulerState {
    fn register(&mut self, target: VsyncTarget) {
        self.targets.push(target);
    }

    /// Removes `hwnd`; returns `true` when no target is left.
    fn unregister(&mut self, hwnd: usize) -> bool {
        self.targets.retain(|target| target.hwnd != hwnd);
        self.targets.is_empty()
    }

    fn request_stop(&mut self) -> Option<JoinHandle<()>> {
        self.stop = true;
        self.thread.take()
    }
}

/// What the producer should wait for before the next tick pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameWait {
    /// Wait for the next desktop composition pass (`DwmFlush`).
    VBlank,
    /// Sleep until this instant (the earliest target deadline).
    Until(Instant),
}

/// Decides how long the producer may wait before the next tick pass.
///
/// One `DwmFlush` covers every active uncapped target because DWM composes the
/// desktop once per pass (see [`wait_for_vblank`]); capped targets keep their
/// own deadlines and are posted only when due. Mixing a capped and an uncapped
/// dock therefore never serializes two vblank waits (which could halve each
/// display's frame rate) and never lets the capped dock exceed its rate.
fn plan_wait(targets: &[VsyncTarget], now: Instant) -> Option<FrameWait> {
    let mut vblank = false;
    let mut earliest: Option<Instant> = None;
    for target in targets {
        // A shutdown target is not posted to (see `post_due`); it must not keep
        // the producer awake either.
        if target.shutdown.load(Ordering::Relaxed) || !target.is_active() {
            continue;
        }
        if target.target_fps.load(Ordering::Relaxed) == 0 {
            vblank = true;
        } else {
            let due = target.next_due.max(now);
            earliest = Some(earliest.map_or(due, |current| current.min(due)));
        }
    }
    if vblank {
        Some(FrameWait::VBlank)
    } else {
        earliest.map(FrameWait::Until)
    }
}

/// Posts a tick to every active target that is due. `post` returns whether
/// the message reached the window's queue.
fn post_due(targets: &mut [VsyncTarget], now: Instant, mut post: impl FnMut(usize) -> bool) {
    for target in targets {
        if target.shutdown.load(Ordering::Relaxed) || !target.is_active() {
            continue;
        }
        target.tick(now, &mut post);
    }
}

fn frame_interval(fps: u32) -> Duration {
    Duration::from_nanos(1_000_000_000 / u64::from(fps.max(MIN_FPS)))
}

/// Waits for one desktop composition pass.
///
/// `DwmFlush` is a whole-desktop operation: it takes no monitor or window and
/// waits for the next DWM composition, which the compositor drives once for all
/// displays. One wait therefore serves every registered dock; waiting once per
/// monitor would serialize those waits and could halve each display's frame
/// rate. Per-monitor FPS caps are applied when ticks are posted instead.
fn wait_for_vblank() {
    let flush_start = Instant::now();
    // SAFETY: DwmFlush takes no arguments and touches no Rust-owned memory.
    let hr = unsafe { DwmFlush() };
    // If DwmFlush fails (e.g. DWM composition unavailable, RDP/VM, secure
    // desktop) or returns immediately without waiting for VBlank, sleep one
    // frame interval so the producer never spins at 100% of a core.
    if hr != 0 || flush_start.elapsed() < Duration::from_millis(2) {
        std::thread::sleep(Duration::from_millis(16));
    }
}

fn post_vsync(hwnd: usize) -> bool {
    // SAFETY: a target is unregistered only after the producer stops posting
    // to it, and its HWND outlives the registration (run.rs destroys windows
    // after dropping their DockState), so the cast handle is a live dock
    // window here. A failed post is reported to the caller.
    unsafe { PostMessageW(hwnd as HWND, WM_APP_VSYNC, 0, 0) != 0 }
}

/// The single frame-clock thread and the set of dock windows it serves.
struct VsyncScheduler {
    state: Mutex<SchedulerState>,
    wake: Condvar,
    /// Producer exit notification: the sender drops when the thread ends
    /// (even on panic), so teardown can wait with a deadline without polling.
    exited: Mutex<mpsc::Receiver<()>>,
}

impl VsyncScheduler {
    fn start() -> Arc<Self> {
        let (exit_tx, exit_rx) = mpsc::channel();
        let scheduler = Arc::new(Self {
            state: Mutex::new(SchedulerState::default()),
            wake: Condvar::new(),
            exited: Mutex::new(exit_rx),
        });
        let producer = Arc::clone(&scheduler);
        let spawned = std::thread::Builder::new()
            .name("dock-vsync".to_owned())
            .stack_size(VSYNC_STACK_SIZE)
            .spawn(move || {
                producer.run();
                drop(exit_tx);
            });
        match spawned {
            Ok(thread) => scheduler.lock_state().thread = Some(thread),
            Err(error) => opentaskbar_core::log::error(format!(
                "Could not start the shared VSync producer: {error}"
            )),
        }
        scheduler
    }

    fn lock_state(&self) -> MutexGuard<'_, SchedulerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add_target(&self, target: VsyncTarget) {
        let mut state = self.lock_state();
        state.register(target);
        drop(state);
        self.wake.notify_all();
    }

    /// Wakes the producer after a dock's animation flag turns on.
    fn wake(&self) {
        // Take and release the lock before notifying: a producer that checked
        // the animation flag while holding it cannot miss the wake-up between
        // that check and its wait.
        let state = self.lock_state();
        drop(state);
        self.wake.notify_all();
    }

    /// Removes `hwnd`, returning `true` when it was the last target and the
    /// producer should be stopped after releasing any outer scheduler lock.
    fn detach_target(&self, hwnd: usize) -> Option<std::thread::JoinHandle<()>> {
        let mut state = self.lock_state();
        if !state.unregister(hwnd) {
            return None;
        }
        let thread = state.request_stop();
        drop(state);
        self.wake.notify_all();
        thread
    }

    fn wait_stopped(&self, thread: std::thread::JoinHandle<()>) {
        let exited = {
            let receiver = self.exited.lock().unwrap_or_else(PoisonError::into_inner);
            !matches!(
                receiver.recv_timeout(JOIN_DEADLINE),
                Err(RecvTimeoutError::Timeout)
            )
        };
        if exited {
            if thread.join().is_err() {
                opentaskbar_core::log::error("The shared VSync producer panicked.");
            }
        } else {
            // Dropping the handle detaches the thread; it has no target left
            // to serve and exits after its current bounded wait.
            opentaskbar_core::log::warn(
                "The shared VSync producer did not stop before the join deadline; detaching it.",
            );
        }
    }

    /// Removes `hwnd`; returns `true` when it was the last target and the
    /// producer was stopped (and joined or detached).
    #[cfg(test)]
    fn unregister(&self, hwnd: usize) -> bool {
        let Some(thread) = self.detach_target(hwnd) else {
            return self.lock_state().targets.is_empty();
        };
        self.wait_stopped(thread);
        true
    }

    fn run(&self) {
        let mut state = self.lock_state();
        loop {
            if state.stop {
                return;
            }
            let Some(wait) = plan_wait(&state.targets, Instant::now()) else {
                state = self
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            state = match wait {
                FrameWait::VBlank => {
                    drop(state);
                    wait_for_vblank();
                    self.lock_state()
                }
                FrameWait::Until(due) => {
                    let delay = due.saturating_duration_since(Instant::now());
                    // Timed wait on the same condvar: registration, activation
                    // and teardown wake the producer instead of waiting out
                    // the frame.
                    self.wake
                        .wait_timeout(state, delay)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
            if state.stop {
                return;
            }
            let now = Instant::now();
            post_due(&mut state.targets, now, post_vsync);
        }
    }
}

static SCHEDULER: Mutex<Option<Arc<VsyncScheduler>>> = Mutex::new(None);

fn scheduler_slot() -> MutexGuard<'static, Option<Arc<VsyncScheduler>>> {
    SCHEDULER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Registers one dock window with the process-wide VSync producer, starting
/// the producer thread on the first registration.
pub(crate) fn register(
    hwnd: usize,
    anim_signal: Arc<AnimSignal>,
    tick_pending: Arc<AtomicBool>,
    target_fps: Arc<AtomicU32>,
    shutdown: Arc<AtomicBool>,
) -> VsyncRegistration {
    let mut slot = scheduler_slot();
    let scheduler = if let Some(scheduler) = slot.as_ref() {
        Arc::clone(scheduler)
    } else {
        let scheduler = VsyncScheduler::start();
        *slot = Some(Arc::clone(&scheduler));
        scheduler
    };
    scheduler.add_target(VsyncTarget::new(
        hwnd,
        anim_signal,
        tick_pending,
        target_fps,
        shutdown,
    ));
    // The slot stays locked until the target is registered so a concurrent
    // teardown of the last dock cannot stop and clear the producer in between.
    drop(slot);
    VsyncRegistration { scheduler, hwnd }
}

/// Keeps one dock registered with the shared producer for its lifetime.
pub(crate) struct VsyncRegistration {
    scheduler: Arc<VsyncScheduler>,
    hwnd: usize,
}

impl VsyncRegistration {
    /// Wakes the shared producer after this dock's animation flag turns on.
    pub(crate) fn wake(&self) {
        self.scheduler.wake();
    }
}

impl Drop for VsyncRegistration {
    fn drop(&mut self) {
        let thread = {
            let mut slot = scheduler_slot();
            let thread = self.scheduler.detach_target(self.hwnd);
            if self.scheduler.lock_state().targets.is_empty()
                && slot
                    .as_ref()
                    .is_some_and(|scheduler| Arc::ptr_eq(scheduler, &self.scheduler))
            {
                *slot = None;
            }
            thread
        };
        // Wait/join outside the global SCHEDULER mutex so concurrent
        // registrations never stall behind a exiting producer.
        if let Some(thread) = thread {
            self.scheduler.wait_stopped(thread);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(active: bool) -> Arc<AnimSignal> {
        let signal = Arc::new(AnimSignal::new());
        signal.set_active(active);
        signal
    }

    fn target(hwnd: usize, active: bool, fps: u32) -> VsyncTarget {
        VsyncTarget::new(
            hwnd,
            signal(active),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU32::new(fps)),
            Arc::new(AtomicBool::new(false)),
        )
    }

    fn target_at(hwnd: usize, active: bool, fps: u32, now: Instant) -> VsyncTarget {
        let mut target = target(hwnd, active, fps);
        target.next_due = now;
        target.last_post = now;
        target
    }

    fn hwnds(state: &SchedulerState) -> Vec<usize> {
        state.targets.iter().map(|target| target.hwnd).collect()
    }

    fn registration(hwnd: usize) -> VsyncRegistration {
        register(
            hwnd,
            signal(false),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU32::new(0)),
            Arc::new(AtomicBool::new(false)),
        )
    }

    #[test]
    fn registry_holds_one_target() {
        let mut state = SchedulerState::default();
        state.register(target(7, false, 0));
        assert_eq!(hwnds(&state), [7]);
    }

    #[test]
    fn registry_iterates_two_targets_in_registration_order() {
        let mut state = SchedulerState::default();
        state.register(target(1, false, 0));
        state.register(target(2, false, 0));
        assert_eq!(hwnds(&state), [1, 2]);
    }

    #[test]
    fn registry_unregisters_only_the_matching_target() {
        let mut state = SchedulerState::default();
        state.register(target(1, false, 0));
        state.register(target(2, false, 0));
        assert!(!state.unregister(1));
        assert_eq!(hwnds(&state), [2]);
        assert!(state.unregister(2));
        assert!(state.targets.is_empty());
    }

    #[test]
    fn request_stop_sets_the_shutdown_flag() {
        let mut state = SchedulerState::default();
        assert!(!state.stop);
        assert!(state.request_stop().is_none());
        assert!(state.stop);
    }

    #[test]
    fn plan_wait_ignores_inactive_targets() {
        let now = Instant::now();
        let targets = [target(1, false, 0)];
        assert_eq!(plan_wait(&targets, now), None);
    }

    #[test]
    fn plan_wait_ignores_shutdown_targets() {
        let now = Instant::now();
        // A shutdown target keeps its animation flag on until it is
        // unregistered; it must not keep the producer waiting.
        let uncapped = target(1, true, 0);
        uncapped.shutdown.store(true, Ordering::Relaxed);
        assert_eq!(plan_wait(&[uncapped], now), None);

        let capped = target_at(2, true, 60, now);
        let shutdown = target(1, true, 0);
        shutdown.shutdown.store(true, Ordering::Relaxed);
        assert_eq!(
            plan_wait(&[shutdown, capped], now),
            Some(FrameWait::Until(now)),
            "the capped target still plans the wait"
        );
    }

    #[test]
    fn plan_wait_uses_vblank_for_an_uncapped_target() {
        let now = Instant::now();
        let targets = [target(1, true, 0)];
        assert_eq!(plan_wait(&targets, now), Some(FrameWait::VBlank));
    }

    #[test]
    fn plan_wait_uses_the_earliest_deadline() {
        let now = Instant::now();
        let mut slow = target_at(1, true, 30, now);
        let mut fast = target_at(2, true, 60, now);
        fast.next_due = now + Duration::from_millis(5);
        slow.next_due = now + Duration::from_millis(20);
        assert_eq!(
            plan_wait(&[slow, fast], now),
            Some(FrameWait::Until(now + Duration::from_millis(5)))
        );
    }

    #[test]
    fn plan_wait_prefers_vblank_when_mixed() {
        let now = Instant::now();
        let targets = [target(1, true, 0), target(2, true, 60)];
        assert_eq!(plan_wait(&targets, now), Some(FrameWait::VBlank));
    }

    /// One producer pass with a fake post; pending latches are cleared
    /// afterwards as the dock's `WM_APP_VSYNC` handler would consume them.
    fn post_pass(targets: &mut [VsyncTarget], now: Instant) -> Vec<usize> {
        let mut posts = Vec::new();
        post_due(targets, now, |hwnd| {
            posts.push(hwnd);
            true
        });
        for target in targets {
            target.tick_pending.store(false, Ordering::Release);
        }
        posts
    }

    #[test]
    fn inactive_target_is_not_posted() {
        let now = Instant::now();
        let mut targets = [target_at(1, false, 60, now)];
        assert_eq!(post_pass(&mut targets, now), Vec::<usize>::new());
    }

    #[test]
    fn shutdown_target_is_not_posted() {
        let now = Instant::now();
        let target = target_at(1, true, 60, now);
        target.shutdown.store(true, Ordering::Relaxed);
        let mut targets = [target];
        assert_eq!(post_pass(&mut targets, now), Vec::<usize>::new());
    }

    #[test]
    fn two_targets_keep_independent_cadences() {
        let start = Instant::now();
        let mut targets = [target_at(1, true, 60, start), target_at(2, true, 30, start)];
        assert_eq!(
            post_pass(&mut targets, start),
            [1, 2],
            "both targets get their first tick"
        );
        assert_eq!(
            post_pass(&mut targets, start + Duration::from_millis(17)),
            [1],
            "only the 60 fps target is due again"
        );
        assert_eq!(
            post_pass(&mut targets, start + Duration::from_millis(34)),
            [1, 2],
            "the 30 fps target keeps its own deadline"
        );
    }

    #[test]
    fn pending_tick_is_not_reposted_before_the_grace() {
        let now = Instant::now();
        let mut target = target_at(1, true, 60, now);
        let mut posts = 0;
        let mut post = |_| {
            posts += 1;
            true
        };
        target.tick(now, &mut post);
        target.tick(now + Duration::from_millis(17), &mut post);
        assert_eq!(posts, 1, "a pending tick coalesces the next frame");
    }

    #[test]
    fn stuck_tick_is_reposted_after_the_grace() {
        let now = Instant::now();
        let mut target = target_at(1, true, 60, now);
        let mut posts = 0;
        let mut post = |_| {
            posts += 1;
            true
        };
        target.tick(now, &mut post);
        target.tick(now + STUCK_TICK_GRACE + Duration::from_millis(1), &mut post);
        assert_eq!(posts, 2, "a swallowed tick is re-posted after the grace");
    }

    #[test]
    fn failed_post_clears_the_pending_tick() {
        let now = Instant::now();
        let mut target = target_at(1, true, 60, now);
        target.tick(now, &mut |_| false);
        assert!(!target.tick_pending.load(Ordering::Acquire));
    }

    #[test]
    fn scheduler_thread_stops_after_the_last_target() {
        let scheduler = VsyncScheduler::start();
        scheduler.add_target(target(1, false, 0));
        scheduler.add_target(target(2, false, 0));
        scheduler.unregister(1);
        let stopped = scheduler.lock_state().stop;
        assert!(!stopped, "one remaining target keeps the producer alive");
        let started = Instant::now();
        scheduler.unregister(2);
        let stopped = scheduler.lock_state().stop;
        assert!(stopped);
        assert!(started.elapsed() < JOIN_DEADLINE, "teardown joins in time");
    }

    #[test]
    fn global_scheduler_restarts_after_the_last_dock() {
        let first = registration(1);
        let second = registration(2);
        drop(first);
        let still_running = scheduler_slot().is_some();
        assert!(still_running, "the producer stays while another dock lives");
        drop(second);
        let stopped = scheduler_slot().is_none();
        assert!(
            stopped,
            "the producer is joined and released with the last dock"
        );
        let third = registration(3);
        drop(third);
        let stopped = scheduler_slot().is_none();
        assert!(stopped, "a later dock starts and stops a fresh producer");
    }
}
