//! Bounded joins for long-lived worker threads.
//!
//! Teardown paths must confirm a worker exited without ever blocking on a
//! wedged one: these helpers wait for the thread handle up to a deadline and
//! detach the handle when the deadline expires. [`StopSignal`] is the matching
//! wake source for parking workers.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Waits up to `timeout` for `handle` to finish and joins it when it did.
///
/// Returns `true` when the thread was joined. A thread still running at the
/// deadline is detached (the handle is dropped), so the caller never blocks
/// longer than `timeout` on a worker stuck in an OS call.
#[must_use]
pub fn join_with_deadline(handle: JoinHandle<()>, timeout: Duration) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;

        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;

        let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: the raw thread handle is owned by `handle` and remains valid
        // until `handle` is dropped after this wait.
        let exited =
            unsafe { WaitForSingleObject(handle.as_raw_handle(), timeout_ms) } == WAIT_OBJECT_0;
        if exited {
            let _joined = handle.join();
        }
        exited
    }
    #[cfg(not(windows))]
    {
        let _ = timeout;
        if handle.is_finished() {
            let _joined = handle.join();
            true
        } else {
            false
        }
    }
}

/// A stop flag paired with a condvar, for workers that park on a long sleep
/// between periodic checks: a stop request wakes them immediately instead of
/// waiting out the full interval.
#[derive(Clone, Default)]
pub struct StopSignal(Arc<(Mutex<bool>, Condvar)>);

impl StopSignal {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Requests a stop and wakes every waiter. Sticky: later waits return
    /// immediately.
    pub fn request(&self) {
        let (flag, cvar) = &*self.0;
        let mut stopped = flag
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *stopped = true;
        drop(stopped);
        cvar.notify_all();
    }

    #[must_use]
    pub fn is_requested(&self) -> bool {
        let (flag, _) = &*self.0;
        *flag
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Waits up to `timeout` for a stop request. Returns `true` when one was
    /// observed (immediately if already requested).
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        let (flag, cvar) = &*self.0;
        let stopped = flag
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (stopped, _) = cvar
            .wait_timeout_while(stopped, timeout, |stopped| !*stopped)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *stopped
    }
}

/// Hands `job` to `tx`, retrying while the bounded queue is full until
/// `deadline`. Returns whether the job was queued; on timeout it is dropped.
pub fn send_until_deadline<J>(tx: &SyncSender<J>, mut job: J, deadline: Instant) -> bool {
    loop {
        match tx.try_send(job) {
            Ok(()) => return true,
            Err(TrySendError::Full(returned)) => {
                if Instant::now() >= deadline {
                    return false;
                }
                job = returned;
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(TrySendError::Disconnected(_)) => return false,
        }
    }
}

/// A lazily started singleton worker: its request sender plus the join handle
/// that teardown uses to stop it.
///
/// `J` is the worker's command type; a shutdown command must make the worker
/// loop exit. [`Self::shutdown`] hands that command over and joins the thread
/// within the timeout, detaching a wedged worker instead of blocking.
pub struct WorkerSlot<J> {
    tx: SyncSender<J>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl<J> WorkerSlot<J> {
    #[must_use]
    pub fn new(tx: SyncSender<J>, join: JoinHandle<()>) -> Self {
        Self {
            tx,
            join: Mutex::new(Some(join)),
        }
    }

    #[must_use]
    pub fn sender(&self) -> &SyncSender<J> {
        &self.tx
    }

    /// Queues `shutdown` (waiting for queue space up to `timeout`) and joins
    /// the worker with whatever time remains. Idempotent: a slot already
    /// stopped returns `true` without blocking.
    pub fn shutdown(&self, shutdown: J, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let _queued = send_until_deadline(&self.tx, shutdown, deadline);
        let handle = self.join.lock().ok().and_then(|mut slot| slot.take());
        handle.is_none_or(|handle| {
            join_with_deadline(handle, deadline.saturating_duration_since(Instant::now()))
        })
    }
}

#[cfg(test)]
#[path = "../tests/unit/threads_tests.rs"]
mod tests;

type Job = Box<dyn FnOnce() + Send + 'static>;

/// Maximum workers the shared pool keeps alive at once.
const SHARED_MAX_WORKERS: usize = 8;
/// Explicit stack reservation for pooled workers (Rust's default is 2 MiB).
const SHARED_STACK_BYTES: usize = 1024 * 1024;
/// Parked workers exit after this long without a job.
const SHARED_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

static SHARED: OnceLock<WorkerPool> = OnceLock::new();

fn shared_pool() -> &'static WorkerPool {
    SHARED.get_or_init(|| {
        WorkerPool::new(SHARED_MAX_WORKERS, SHARED_STACK_BYTES, SHARED_IDLE_TIMEOUT)
    })
}

/// Runs `work` on a reusable worker of the shared pool when one is parked (or
/// can be started below the cap); otherwise on a dedicated thread. Never blocks
/// the caller and never drops the job. `Err` only when even the fallback thread
/// could not be spawned.
pub fn spawn_shared(work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    shared_pool().spawn(work)
}

/// Stops the shared pool and joins its workers within `timeout`.
///
/// Idempotent and no-op when the pool was never used. Returns `true` when every
/// worker exited in time; a worker still blocked in a job is detached so
/// shutdown stays bounded.
pub fn shutdown_shared(timeout: Duration) -> bool {
    SHARED.get().is_none_or(|pool| pool.shutdown(timeout))
}

struct PoolState {
    jobs: VecDeque<Job>,
    /// Live worker threads (parked or running).
    workers: usize,
    /// Workers parked on the condvar.
    parked: usize,
    /// Queued jobs that a parked worker is already promised to.
    reserved: usize,
    shutdown: bool,
    handles: Vec<std::thread::JoinHandle<()>>,
    next_id: u64,
}

struct PoolInner {
    state: Mutex<PoolState>,
    wake: Condvar,
    max_workers: usize,
    stack_bytes: usize,
    idle_timeout: Duration,
}

/// A bounded pool of reusable workers for short on-demand jobs.
///
/// Workers park on a condvar between jobs and exit after the idle timeout.
/// When every worker is busy and the cap is reached, [`Self::spawn`] falls back
/// to a dedicated thread, so a blocked job can never delay another action.
/// A panicking job is contained and leaves the worker reusable.
pub struct WorkerPool {
    inner: Arc<PoolInner>,
}

impl WorkerPool {
    pub fn new(max_workers: usize, stack_bytes: usize, idle_timeout: Duration) -> Self {
        Self {
            inner: Arc::new(PoolInner {
                state: Mutex::new(PoolState {
                    jobs: VecDeque::new(),
                    workers: 0,
                    parked: 0,
                    reserved: 0,
                    shutdown: false,
                    handles: Vec::new(),
                    next_id: 0,
                }),
                wake: Condvar::new(),
                max_workers: max_workers.max(1),
                stack_bytes,
                idle_timeout,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, PoolState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Runs `work` on a parked worker, a new worker below the cap, or a
    /// dedicated thread - in that order. Never blocks the caller.
    pub fn spawn(&self, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
        let mut state = self.state();
        if !state.shutdown {
            if state.parked > state.reserved {
                // Hand the job to a parked worker; the reservation keeps a
                // second dispatcher from promising the same worker.
                state.reserved += 1;
                state.jobs.push_back(Box::new(work));
                drop(state);
                self.inner.wake.notify_one();
                return Ok(());
            }
            if state.workers < self.inner.max_workers {
                state.workers += 1;
                state.jobs.push_back(Box::new(work));
                drop(state);
                return self.start_worker();
            }
        }
        drop(state);
        self.spawn_dedicated(Box::new(work))
    }

    fn start_worker(&self) -> std::io::Result<()> {
        let inner = Arc::clone(&self.inner);
        let id = {
            let mut state = self.state();
            state.next_id += 1;
            state.next_id
        };
        let spawned = std::thread::Builder::new()
            .name(format!("otb-worker-{id}"))
            .stack_size(self.inner.stack_bytes)
            .spawn(move || worker(inner));
        if let Ok(handle) = spawned {
            let mut state = self.state();
            reap_finished(&mut state);
            state.handles.push(handle);
            drop(state);
            Ok(())
        } else {
            // No worker will drain the job we queued for it: hand one queued
            // job to a dedicated thread so the action is not lost, and surface
            // the error if even the fallback thread cannot start.
            let fallback = {
                let mut state = self.state();
                state.workers = state.workers.saturating_sub(1);
                state.jobs.pop_front()
            };
            match fallback {
                Some(job) => self.spawn_dedicated(job).inspect_err(|error| {
                    crate::log::warn(format!("Worker fallback spawn failed: {error}"));
                }),
                None => Ok(()),
            }
        }
    }

    fn spawn_dedicated(&self, work: Job) -> std::io::Result<()> {
        std::thread::Builder::new()
            .name("otb-worker-fallback".to_owned())
            .stack_size(self.inner.stack_bytes)
            .spawn(work)
            .map(|_| ())
    }

    /// Stops accepting pooled work and joins every worker within `timeout`.
    ///
    /// Queued jobs are still drained first. Idempotent: later calls see no
    /// workers and return immediately. Returns `false` when a worker was still
    /// running a job at the deadline; it is detached so shutdown stays bounded.
    /// Must not be called from a job running on this pool (it would wait for
    /// itself until the deadline).
    pub fn shutdown(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let handles = {
            let mut state = self.state();
            state.shutdown = true;
            self.inner.wake.notify_all();
            while state.workers > 0 {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let (next, _) = self
                    .inner
                    .wake
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                state = next;
            }
            std::mem::take(&mut state.handles)
        };
        handles.into_iter().fold(true, |joined, handle| {
            // The worker decremented `workers` before its thread finished, so an
            // immediate `is_finished` check races its exit (observed on slower
            // CI runners). Wait for the handle with whatever deadline is left.
            let remaining = deadline.saturating_duration_since(Instant::now());
            join_with_deadline(handle, remaining) && joined
        })
    }
}

fn worker(inner: Arc<PoolInner>) {
    loop {
        let job = {
            let mut state = inner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(job) = state.jobs.pop_front() {
                state.reserved = state.reserved.saturating_sub(1);
                job
            } else {
                state.parked += 1;
                let job = loop {
                    if let Some(job) = state.jobs.pop_front() {
                        // A reservation was consumed with this job, if any.
                        state.reserved = state.reserved.saturating_sub(1);
                        break Some(job);
                    }
                    if state.shutdown {
                        break None;
                    }
                    let (next, timeout) = inner
                        .wake
                        .wait_timeout(state, inner.idle_timeout)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    state = next;
                    if timeout.timed_out() && state.jobs.is_empty() {
                        break None;
                    }
                };
                state.parked -= 1;
                if let Some(job) = job {
                    job
                } else {
                    state.workers -= 1;
                    reap_finished(&mut state);
                    drop(state);
                    inner.wake.notify_all();
                    return;
                }
            }
        };
        // The panic hook already reported the payload; keep the worker alive.
        let _outcome = catch_unwind(AssertUnwindSafe(job));
    }
}

/// Drops handles of workers that already exited so the pool does not retain one
/// `JoinHandle` per worker ever created. Live workers stay joinable at shutdown.
fn reap_finished(state: &mut PoolState) {
    state.handles.retain(|handle| !handle.is_finished());
}
