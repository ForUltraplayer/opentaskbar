//! Request queue of an on-demand helper thread that exits once it runs dry.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

struct State<T> {
    running: bool,
    pending: VecDeque<T>,
}

/// Every transition happens under one mutex: a request queued before the worker
/// decides to exit is served by it, and one queued afterwards sees no worker and
/// starts a new one.
pub(super) struct IdleExitQueue<T> {
    state: Mutex<State<T>>,
}

impl<T> IdleExitQueue<T> {
    pub(super) const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                running: false,
                pending: VecDeque::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Appends `request`. Returns whether the caller must start the worker.
    pub(super) fn push(&self, request: T) -> bool {
        let mut state = self.lock();
        state.pending.push_back(request);
        !std::mem::replace(&mut state.running, true)
    }

    /// Makes `request` the only pending one. Returns whether the caller must
    /// start the worker, and the request it superseded.
    pub(super) fn replace(&self, request: T) -> (bool, Option<T>) {
        let mut state = self.lock();
        let superseded = state.pending.pop_front();
        state.pending.push_back(request);
        (!std::mem::replace(&mut state.running, true), superseded)
    }

    /// The worker's next request. `None` retires the worker, which must return.
    pub(super) fn next_or_retire(&self) -> Option<T> {
        let mut state = self.lock();
        let next = state.pending.pop_front();
        if next.is_none() {
            state.running = false;
        }
        next
    }

    /// Recovers from a worker that could not start, handing back what it owed.
    pub(super) fn abort_start(&self) -> Vec<T> {
        let mut state = self.lock();
        state.running = false;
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
}
