use super::{StopSignal, WorkerPool, WorkerSlot, join_with_deadline, send_until_deadline};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn a_finished_thread_is_joined() {
    let handle = std::thread::spawn(|| {});
    assert!(join_with_deadline(handle, Duration::from_secs(2)));
}

#[test]
fn a_running_thread_is_detached_at_the_deadline() {
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        while !worker_stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let started = Instant::now();
    assert!(!join_with_deadline(handle, Duration::from_millis(50)));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the bounded join must return at its deadline"
    );
    stop.store(true, Ordering::Release);
}

#[test]
fn stop_signal_times_out_without_a_request() {
    let stop = StopSignal::new();
    let started = Instant::now();
    assert!(!stop.wait_timeout(Duration::from_millis(30)));
    assert!(started.elapsed() >= Duration::from_millis(30));
    assert!(!stop.is_requested());
}

#[test]
fn stop_signal_wakes_a_parked_waiter_and_stays_requested() {
    let stop = StopSignal::new();
    let waiter = stop.clone();
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let started = Instant::now();
        let stopped = waiter.wait_timeout(Duration::from_secs(30));
        let _ = tx.send((stopped, started.elapsed()));
    });
    std::thread::sleep(Duration::from_millis(20));
    stop.request();
    let (stopped, elapsed) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("a stop request must wake the waiter");
    handle.join().expect("waiter thread");
    assert!(stopped);
    assert!(
        elapsed < Duration::from_secs(5),
        "the waiter must wake on the request, not the timeout: {elapsed:?}"
    );
    // Sticky: an immediate wait still observes the request.
    assert!(stop.wait_timeout(Duration::from_secs(30)));
}

#[derive(Debug, PartialEq, Eq)]
enum TestJob {
    Work,
    Shutdown,
}

#[test]
fn send_until_deadline_reports_full_and_disconnected_channels() {
    let (tx, rx) = mpsc::sync_channel::<TestJob>(1);
    tx.try_send(TestJob::Work).expect("empty channel");
    let started = Instant::now();
    assert!(!send_until_deadline(
        &tx,
        TestJob::Shutdown,
        Instant::now() + Duration::from_millis(20)
    ));
    assert!(started.elapsed() >= Duration::from_millis(20));
    drop(rx);
    assert!(!send_until_deadline(
        &tx,
        TestJob::Shutdown,
        Instant::now() + Duration::from_millis(20)
    ));
}

#[test]
fn send_until_deadline_waits_for_the_receiver_to_drain() {
    let (tx, rx) = mpsc::sync_channel::<TestJob>(1);
    tx.try_send(TestJob::Work).expect("empty channel");
    let (done_tx, done_rx) = mpsc::channel();
    let drain = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(rx.recv(), Ok(TestJob::Work));
        // Keep the receiver open until the sender has observed the free slot;
        // dropping it earlier would race the send into `Disconnected`.
        done_rx.recv().expect("hold the receiver open");
    });
    assert!(send_until_deadline(
        &tx,
        TestJob::Shutdown,
        Instant::now() + Duration::from_secs(2)
    ));
    done_tx.send(()).expect("release the receiver");
    drain.join().expect("drain thread");
}

#[test]
fn worker_slot_stops_the_worker_and_is_idempotent() {
    let (tx, rx) = mpsc::sync_channel::<TestJob>(1);
    let handle = std::thread::spawn(move || {
        while let Ok(job) = rx.recv() {
            if job == TestJob::Shutdown {
                break;
            }
        }
    });
    let slot = WorkerSlot::new(tx, handle);
    assert!(slot.shutdown(TestJob::Shutdown, Duration::from_secs(2)));
    assert!(slot.shutdown(TestJob::Shutdown, Duration::from_secs(2)));
}

#[test]
fn worker_slot_detaches_a_wedged_worker_at_the_deadline() {
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let (tx, _rx) = mpsc::sync_channel::<TestJob>(1);
    let handle = std::thread::spawn(move || {
        while !worker_stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let slot = WorkerSlot::new(tx, handle);
    let started = Instant::now();
    assert!(!slot.shutdown(TestJob::Shutdown, Duration::from_millis(50)));
    assert!(started.elapsed() < Duration::from_secs(2));
    stop.store(true, Ordering::Release);
}

fn spawn(pool: &WorkerPool, work: impl FnOnce() + Send + 'static) {
    pool.spawn(work).expect("pool dispatch must succeed");
}

fn pool(max_workers: usize, idle_ms: u64) -> WorkerPool {
    WorkerPool::new(max_workers, 256 * 1024, Duration::from_millis(idle_ms))
}

/// Waits until the pool has exactly `parked` workers waiting for a job.
fn wait_parked(pool: &WorkerPool, parked: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if pool.state().parked == parked {
            return;
        }
        assert!(Instant::now() < deadline, "worker did not park in time");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn sequential_jobs_reuse_one_parked_worker() {
    let pool = pool(1, 60_000);
    let mut ids = Vec::new();
    for _ in 0..3 {
        let (tx, rx) = mpsc::channel();
        spawn(&pool, move || tx.send(std::thread::current().id()).unwrap());
        ids.push(
            rx.recv_timeout(Duration::from_secs(5))
                .expect("pooled job must run"),
        );
        wait_parked(&pool, 1);
    }
    assert!(
        ids.windows(2).all(|pair| pair[0] == pair[1]),
        "a parked worker must be reused instead of spawning a thread per job"
    );
    assert!(pool.shutdown(Duration::from_secs(5)));
}

#[test]
fn busy_pool_falls_back_without_delaying_other_actions() {
    let pool = pool(1, 60_000);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (started_tx, started_rx) = mpsc::channel();
    spawn(&pool, move || {
        started_tx.send(()).unwrap();
        let _ = release_rx.recv();
    });
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("first job must start");

    let (done_tx, done_rx) = mpsc::channel();
    let begin = Instant::now();
    spawn(&pool, move || done_tx.send(()).unwrap());
    done_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("a saturated pool must not queue the action behind a blocked worker");
    assert!(begin.elapsed() < Duration::from_secs(2));
    release_tx.send(()).unwrap();
    assert!(pool.shutdown(Duration::from_secs(5)));
}

#[test]
fn panicking_job_leaves_the_pool_usable() {
    let pool = pool(1, 60_000);
    let (tx, rx) = mpsc::channel();
    spawn(&pool, move || {
        let _ = tx.send(());
        panic!("intentional test panic");
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    wait_parked(&pool, 1);

    let (done_tx, done_rx) = mpsc::channel();
    spawn(&pool, move || done_tx.send(()).unwrap());
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the worker must survive a panicking job");
    assert!(pool.shutdown(Duration::from_secs(5)));
}

#[test]
fn shutdown_is_bounded_and_idempotent() {
    let pool = pool(1, 60_000);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (started_tx, started_rx) = mpsc::channel();
    spawn(&pool, move || {
        started_tx.send(()).unwrap();
        let _ = release_rx.recv();
    });
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("job must start");

    let begin = Instant::now();
    assert!(
        !pool.shutdown(Duration::from_millis(50)),
        "a wedged job must not extend shutdown past the deadline"
    );
    assert!(begin.elapsed() < Duration::from_secs(2));

    release_tx.send(()).unwrap();
    assert!(
        pool.shutdown(Duration::from_secs(5)),
        "the second shutdown joins the released worker and is a no-op"
    );
}

#[test]
fn idle_workers_exit_after_the_timeout() {
    let pool = pool(1, 50);
    let (tx, rx) = mpsc::channel();
    spawn(&pool, move || tx.send(std::thread::current().id()).unwrap());
    let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    while pool.state().workers > 0 {
        assert!(Instant::now() < deadline, "idle worker did not exit");
        std::thread::sleep(Duration::from_millis(5));
    }

    let (tx, rx) = mpsc::channel();
    spawn(&pool, move || tx.send(std::thread::current().id()).unwrap());
    let second = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(
        first, second,
        "an idle-exited worker must not be reported as still alive"
    );
    assert!(pool.shutdown(Duration::from_secs(5)));
}
