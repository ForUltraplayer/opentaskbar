//! Request queue of on-demand helper threads that exit once it runs dry.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

struct State<T> {
    running: usize,
    pending: VecDeque<T>,
}

impl<T> State<T> {
    /// Counts one more worker in, unless the queue already has `max_workers`.
    fn claim_worker(&mut self, max_workers: usize) -> bool {
        let start = self.running < max_workers;
        self.running += usize::from(start);
        start
    }
}

/// Every transition happens under one mutex: a request queued before a worker
/// decides to exit is served by it, and one queued afterwards sees no worker and
/// starts a new one.
pub(super) struct IdleExitQueue<T> {
    state: Mutex<State<T>>,
    /// Most workers that may serve the queue at the same time.
    max_workers: usize,
}

impl<T> IdleExitQueue<T> {
    pub(super) const fn new() -> Self {
        Self::with_workers(1)
    }

    pub(super) const fn with_workers(max_workers: usize) -> Self {
        Self {
            state: Mutex::new(State {
                running: 0,
                pending: VecDeque::new(),
            }),
            max_workers,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Appends `request`. Returns whether the caller must start a worker.
    pub(super) fn push(&self, request: T) -> bool {
        let mut state = self.lock();
        state.pending.push_back(request);
        state.claim_worker(self.max_workers)
    }

    /// Makes `request` the only pending one. Returns whether the caller must
    /// start the worker, and the request it superseded.
    pub(super) fn replace(&self, request: T) -> (bool, Option<T>) {
        let mut state = self.lock();
        let superseded = state.pending.pop_front();
        state.pending.push_back(request);
        (state.claim_worker(self.max_workers), superseded)
    }

    /// The worker's next request. `None` retires the worker, which must return.
    pub(super) fn next_or_retire(&self) -> Option<T> {
        let mut state = self.lock();
        let next = state.pending.pop_front();
        if next.is_none() {
            state.running = state.running.saturating_sub(1);
        }
        next
    }

    /// Recovers from a worker that could not start, handing back the requests that no
    /// other worker is left to serve.
    pub(super) fn abort_start(&self) -> Vec<T> {
        let mut state = self.lock();
        state.running = state.running.saturating_sub(1);
        if state.running > 0 {
            return Vec::new();
        }
        state.pending.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::IdleExitQueue;

    #[test]
    fn worker_retires_when_idle_and_the_next_request_respawns_it() {
        let queue = IdleExitQueue::new();
        assert!(queue.push(1), "the first request starts the worker");
        assert!(!queue.push(2), "a running worker picks up later requests");
        assert_eq!(queue.next_or_retire(), Some(1));
        assert_eq!(queue.next_or_retire(), Some(2));
        assert_eq!(queue.next_or_retire(), None);
        assert!(queue.push(3), "a retired worker must be started again");
        assert_eq!(queue.next_or_retire(), Some(3));
    }

    #[test]
    fn replace_supersedes_the_request_that_has_not_started() {
        let queue = IdleExitQueue::new();
        assert_eq!(queue.replace(1), (true, None));
        assert_eq!(queue.replace(2), (false, Some(1)));
        assert_eq!(queue.next_or_retire(), Some(2));
        assert_eq!(
            queue.replace(3),
            (false, None),
            "still running until it retires"
        );
        assert_eq!(queue.next_or_retire(), Some(3));
        assert_eq!(queue.next_or_retire(), None);
    }

    #[test]
    fn a_failed_start_hands_back_pending_requests() {
        let queue = IdleExitQueue::new();
        assert!(queue.push(1));
        assert_eq!(queue.abort_start(), vec![1]);
        assert!(queue.push(2));
    }

    #[test]
    fn a_shared_queue_never_exceeds_its_workers() {
        let queue = IdleExitQueue::with_workers(2);
        assert!(queue.push(1));
        assert!(queue.push(2), "a second request may start a second worker");
        assert!(!queue.push(3), "the limit holds however much is pending");
        assert_eq!(
            queue.abort_start(),
            Vec::<i32>::new(),
            "the worker that is left serves what is pending"
        );
        assert_eq!(queue.next_or_retire(), Some(1));
        assert_eq!(queue.next_or_retire(), Some(2));
        assert_eq!(queue.next_or_retire(), Some(3));
        assert_eq!(queue.next_or_retire(), None);
        assert!(queue.push(4) && queue.push(5) && !queue.push(6));
    }
}
