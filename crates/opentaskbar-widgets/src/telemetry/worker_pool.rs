//! Bounded, self-shrinking pool for fire-and-forget telemetry workers.
//!
//! Each provider refresh used to spawn a fresh OS thread. A startup burst or
//! several slow providers then created dozens of threads at once, each
//! reserving a stack, and every one was thrown away afterwards. Jobs are now
//! queued to a shared pool that grows on demand up to [`MAX_WORKERS`], keeps
//! workers around for [`IDLE_TIMEOUT`] so bursts reuse them, and lets them
//! exit when the dock is quiet. Submitting never blocks the caller.
//!
//! Jobs must not wait for other jobs submitted to the same pool, or a full
//! pool could deadlock; the telemetry refreshes are independent fetches.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

/// Upper bound on concurrent workers.
const MAX_WORKERS: usize = 12;
/// Queued jobs kept before submissions are refused; callers already treat a
/// spawn error as a failed refresh and retry on their next interval.
const MAX_QUEUED: usize = 64;
/// How long an idle worker waits for another job before exiting.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

type Job = Box<dyn FnOnce() + Send + 'static>;

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    /// Workers waiting on `ready`.
    idle: usize,
    /// Workers alive, running or waiting.
    live: usize,
    /// Set by [`WorkerPool::shutdown`]: no new jobs are accepted.
    closed: bool,
}

struct WorkerPool {
    state: Mutex<State>,
    /// Workers wait here for a job.
    ready: Condvar,
    /// `shutdown` waits here for the last worker to exit.
    stopped: Condvar,
}

// Injects a spawn failure into the next submit on this thread (`thread_local`
// so parallel tests cannot consume each other's flag).
#[cfg(test)]
thread_local! {
    static SPAWN_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn spawn_worker(pool: &Arc<WorkerPool>) -> std::io::Result<()> {
    #[cfg(test)]
    if SPAWN_FAILS.with(|fails| fails.replace(false)) {
        return Err(std::io::Error::other("injected spawn failure"));
    }
    std::thread::Builder::new()
        .name("opentaskbar-worker".to_owned())
        .spawn({
            let pool = Arc::clone(pool);
            move || pool.run()
        })
        .map(|_| ())
}

impl WorkerPool {
    fn new() -> Self {
        Self {
            state: Mutex::new(State::default()),
            ready: Condvar::new(),
            stopped: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `work`, starting a worker when none is idle and the bound allows.
    ///
    /// The job is accepted only while the pool is open; the push always happens
    /// in the same critical section as the `closed` check, so a concurrent
    /// [`Self::shutdown`] can never strand an accepted job.
    fn submit(self: &Arc<Self>, work: Job) -> std::io::Result<()> {
        let mut state = self.lock();
        if state.closed {
            return Err(std::io::Error::other("telemetry worker pool is shut down"));
        }
        if state.queue.len() >= MAX_QUEUED {
            return Err(std::io::Error::other("telemetry worker queue is full"));
        }
        if state.idle > 0 {
            // An idle worker takes it now.
            state.queue.push_back(work);
            drop(state);
            self.ready.notify_one();
            return Ok(());
        }
        if state.live >= MAX_WORKERS {
            // A busy worker takes it when its current job finishes.
            state.queue.push_back(work);
            return Ok(());
        }
        state.live += 1;
        drop(state);
        if let Err(error) = spawn_worker(self) {
            let mut state = self.lock();
            state.live -= 1;
            drop(state);
            self.stopped.notify_all();
            return Err(error);
        }
        let mut state = self.lock();
        // Another submit may have filled the queue or shutdown may have started
        // while the worker was being created; the job is then refused, not lost.
        if state.closed {
            return Err(std::io::Error::other("telemetry worker pool is shut down"));
        }
        if state.queue.len() >= MAX_QUEUED {
            return Err(std::io::Error::other("telemetry worker queue is full"));
        }
        state.queue.push_back(work);
        drop(state);
        self.ready.notify_one();
        Ok(())
    }

    /// Refuses new jobs, lets workers drain the queue, and waits up to
    /// `timeout` for every worker to exit. Returns whether the pool is empty.
    ///
    /// Workers still busy at the deadline stay detached; the process is
    /// shutting down at that point anyway.
    fn shutdown(&self, timeout: Duration) -> bool {
        let mut state = self.lock();
        state.closed = true;
        drop(state);
        self.ready.notify_all();
        let deadline = std::time::Instant::now() + timeout;
        let mut state = self.lock();
        while state.live > 0 {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return state.live == 0;
            }
            let (guard, _) = self
                .stopped
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            state = guard;
        }
        drop(state);
        true
    }

    /// Serves queued jobs until the pool is shut down or has been idle for
    /// [`IDLE_TIMEOUT`].
    fn run(self: Arc<Self>) {
        loop {
            let job = {
                let mut state = self.lock();
                loop {
                    if let Some(job) = state.queue.pop_front() {
                        break job;
                    }
                    if state.closed {
                        state.live -= 1;
                        drop(state);
                        self.stopped.notify_all();
                        return;
                    }
                    state.idle += 1;
                    let (guard, timeout) = self
                        .ready
                        .wait_timeout(state, IDLE_TIMEOUT)
                        .unwrap_or_else(PoisonError::into_inner);
                    state = guard;
                    state.idle -= 1;
                    if timeout.timed_out() && state.queue.is_empty() && !state.closed {
                        state.live -= 1;
                        drop(state);
                        self.stopped.notify_all();
                        return;
                    }
                }
            };
            // A panicking provider must not take its worker down with it.
            if catch_unwind(AssertUnwindSafe(job)).is_err() {
                // The panic was already reported by the default hook; the
                // worker stays available for the next job.
            }
        }
    }
}

fn global() -> &'static Arc<WorkerPool> {
    static POOL: OnceLock<Arc<WorkerPool>> = OnceLock::new();
    POOL.get_or_init(|| Arc::new(WorkerPool::new()))
}

/// Queues `work` on the shared telemetry pool.
pub fn submit(work: Job) -> std::io::Result<()> {
    global().submit(work)
}

/// Shuts the shared pool down (see [`WorkerPool::shutdown`]); called once when
/// the dock exits.
pub fn shutdown(timeout: Duration) -> bool {
    global().shutdown(timeout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;

    fn run(pool: &Arc<WorkerPool>, work: impl FnOnce() + Send + 'static) {
        pool.submit(Box::new(work)).expect("pool accepts the job");
    }

    /// Waits until `check` holds for the pool's counters (deadline-bounded, no
    /// fixed sleeps that could race a slow thread).
    fn wait_for(
        pool: &Arc<WorkerPool>,
        what: &str,
        check: impl Fn((usize, usize, usize, bool)) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snapshot = {
                let state = pool.lock();
                (state.idle, state.live, state.queue.len(), state.closed)
            };
            if check(snapshot) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn an_idle_worker_serves_the_next_job_on_the_same_thread() {
        let pool = Arc::new(WorkerPool::new());
        let (tx, rx) = mpsc::channel();
        let first = tx.clone();
        run(&pool, move || {
            first.send(std::thread::current().id()).unwrap();
        });
        let first_id = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        wait_for(&pool, "the worker to idle", |s| s.0 == 1);
        run(&pool, move || {
            tx.send(std::thread::current().id()).unwrap();
        });
        let second_id = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(first_id, second_id, "the idle worker was reused");
    }

    #[test]
    fn jobs_run_in_parallel_up_to_the_worker_bound() {
        let pool = Arc::new(WorkerPool::new());
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::channel();
        for _ in 0..MAX_WORKERS {
            let gate = Arc::clone(&gate);
            let started_tx = started_tx.clone();
            run(&pool, move || {
                started_tx.send(()).unwrap();
                let (lock, ready) = &*gate;
                let mut open = lock.lock().unwrap();
                while !*open {
                    open = ready.wait(open).unwrap();
                }
                drop(open);
            });
        }
        for _ in 0..MAX_WORKERS {
            started_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("every worker started");
        }
        // The bound is reached: one more job waits in the queue instead of
        // growing the pool.
        let extra_done = Arc::new(AtomicUsize::new(0));
        let done = Arc::clone(&extra_done);
        run(&pool, move || {
            done.fetch_add(1, Ordering::SeqCst);
        });
        wait_for(&pool, "the extra job to queue", |s| {
            s.1 == MAX_WORKERS && s.2 == 1
        });
        assert_eq!(extra_done.load(Ordering::SeqCst), 0, "pool is bounded");

        let (lock, ready) = &*gate;
        *lock.lock().unwrap() = true;
        ready.notify_all();
        wait_for(&pool, "the queued job to run", |s| s.2 == 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        while extra_done.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(extra_done.load(Ordering::SeqCst), 1, "queued job ran");
    }

    #[test]
    fn a_panicking_job_leaves_the_worker_running() {
        let pool = Arc::new(WorkerPool::new());
        run(&pool, || {
            panic!("expected panic from the pool resilience test")
        });
        let (tx, rx) = mpsc::channel();
        run(&pool, move || tx.send(()).unwrap());
        rx.recv_timeout(Duration::from_secs(5))
            .expect("the next job still runs");
    }

    #[test]
    fn concurrent_submits_never_exceed_the_queue_bound() {
        let pool = Arc::new(WorkerPool::new());
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::channel();
        // Occupy every worker so new jobs can only queue.
        for _ in 0..MAX_WORKERS {
            let gate = Arc::clone(&gate);
            let started_tx = started_tx.clone();
            run(&pool, move || {
                started_tx.send(()).unwrap();
                let (lock, ready) = &*gate;
                let mut open = lock.lock().unwrap();
                while !*open {
                    open = ready.wait(open).unwrap();
                }
                drop(open);
            });
        }
        for _ in 0..MAX_WORKERS {
            started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        let ran = Arc::new(AtomicUsize::new(0));
        let accepted = Arc::new(AtomicUsize::new(0));
        let rejected = Arc::new(AtomicUsize::new(0));
        let mut submitters = Vec::new();
        for _ in 0..4 {
            let pool = Arc::clone(&pool);
            let ran = Arc::clone(&ran);
            let accepted = Arc::clone(&accepted);
            let rejected = Arc::clone(&rejected);
            submitters.push(std::thread::spawn(move || {
                for _ in 0..(MAX_QUEUED / 2) {
                    let ran = Arc::clone(&ran);
                    match pool.submit(Box::new(move || {
                        ran.fetch_add(1, Ordering::SeqCst);
                    })) {
                        Ok(()) => accepted.fetch_add(1, Ordering::SeqCst),
                        Err(_) => rejected.fetch_add(1, Ordering::SeqCst),
                    };
                }
            }));
        }
        for submitter in submitters {
            submitter.join().unwrap();
        }
        let queued = pool.lock().queue.len();
        assert_eq!(queued, MAX_QUEUED, "the queue is exactly full");
        assert_eq!(
            accepted.load(Ordering::SeqCst) + rejected.load(Ordering::SeqCst),
            4 * (MAX_QUEUED / 2)
        );
        assert_eq!(
            accepted.load(Ordering::SeqCst),
            MAX_QUEUED,
            "every accepted job is queued exactly once"
        );

        let (lock, ready) = &*gate;
        *lock.lock().unwrap() = true;
        ready.notify_all();
        let deadline = Instant::now() + Duration::from_secs(10);
        while ran.load(Ordering::SeqCst) < MAX_QUEUED && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            ran.load(Ordering::SeqCst),
            MAX_QUEUED,
            "no accepted job was lost"
        );
    }

    #[test]
    fn a_failed_spawn_is_reported_and_the_pool_recovers() {
        let pool = Arc::new(WorkerPool::new());
        SPAWN_FAILS.with(|fails| fails.set(true));
        let err = pool
            .submit(Box::new(|| {}))
            .expect_err("the injected spawn failure is reported");
        assert_eq!(err.kind(), std::io::ErrorKind::Other);
        assert_eq!(pool.lock().live, 0, "the failed worker is not counted");

        let (tx, rx) = mpsc::channel();
        run(&pool, move || tx.send(()).unwrap());
        rx.recv_timeout(Duration::from_secs(5))
            .expect("a later submit still runs");
    }

    #[test]
    fn shutdown_refuses_new_jobs_and_waits_for_the_workers() {
        let pool = Arc::new(WorkerPool::new());
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::channel();
        // Every worker is busy, so the next job can only queue.
        for _ in 0..MAX_WORKERS {
            let gate = Arc::clone(&gate);
            let started_tx = started_tx.clone();
            run(&pool, move || {
                started_tx.send(()).unwrap();
                let (lock, ready) = &*gate;
                let mut open = lock.lock().unwrap();
                while !*open {
                    open = ready.wait(open).unwrap();
                }
                drop(open);
            });
        }
        for _ in 0..MAX_WORKERS {
            started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        let queued_ran = Arc::new(AtomicUsize::new(0));
        let queued = Arc::clone(&queued_ran);
        run(&pool, move || {
            queued.fetch_add(1, Ordering::SeqCst);
        });
        wait_for(&pool, "the job to queue", |s| {
            s.1 == MAX_WORKERS && s.2 == 1
        });

        let (first_tx, first_rx) = mpsc::channel();
        let shutdown_pool = Arc::clone(&pool);
        let waiter = std::thread::spawn(move || {
            // Too short while the gate holds every worker.
            let first = shutdown_pool.shutdown(Duration::from_millis(50));
            first_tx.send(first).unwrap();
            if first {
                return false;
            }
            shutdown_pool.shutdown(Duration::from_secs(10))
        });
        wait_for(&pool, "shutdown to close the pool", |s| s.3);
        assert!(
            pool.submit(Box::new(|| {})).is_err(),
            "new jobs are refused after shutdown"
        );
        assert!(
            !first_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            "a shutdown with running workers reports them"
        );

        let (lock, ready) = &*gate;
        *lock.lock().unwrap() = true;
        ready.notify_all();
        assert!(waiter.join().unwrap(), "workers exit and the pool drains");
        assert_eq!(
            queued_ran.load(Ordering::SeqCst),
            1,
            "queued job was drained"
        );
        assert_eq!(pool.lock().live, 0, "no worker is left");
    }
}
