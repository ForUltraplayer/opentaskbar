//! Keep Awake power request built on `SetThreadExecutionState`.
//!
//! The execution state is owned by the calling thread: Windows keeps the request alive
//! until the same thread clears it, or until the thread or process exits. The guard is
//! therefore created, changed and dropped on the dock UI thread only, and every exit
//! path (explicit release, timed expiry, `Drop` during shutdown) restores
//! `ES_CONTINUOUS` so the PC can never stay stuck awake.

use std::cell::Cell;
use std::marker::PhantomData;

use windows_sys::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, EXECUTION_STATE,
    SetThreadExecutionState,
};

thread_local! {
    /// Per-thread refcounts `(system_only_or_display, display_required)` so overlapping
    /// guards on one thread never clear each other's active `SetThreadExecutionState`.
    static HELD_COUNTS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

fn desired_flags(counts: (usize, usize)) -> EXECUTION_STATE {
    match counts {
        (_, d) if d > 0 => ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
        (s, _) if s > 0 => ES_CONTINUOUS | ES_SYSTEM_REQUIRED,
        _ => RELEASED_EXECUTION_FLAGS,
    }
}

fn with_scope_added(counts: (usize, usize), scope: KeepAwakeScope) -> (usize, usize) {
    match scope {
        KeepAwakeScope::SystemAndDisplay => (counts.0 + 1, counts.1 + 1),
        KeepAwakeScope::SystemOnly => (counts.0 + 1, counts.1),
    }
}

fn with_scope_removed(counts: (usize, usize), scope: KeepAwakeScope) -> (usize, usize) {
    match scope {
        KeepAwakeScope::SystemAndDisplay => {
            (counts.0.saturating_sub(1), counts.1.saturating_sub(1))
        }
        KeepAwakeScope::SystemOnly => (counts.0.saturating_sub(1), counts.1),
    }
}

/// What a running Keep Awake session holds on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeepAwakeScope {
    /// System sleep and display power-off are both blocked.
    SystemAndDisplay,
    /// System sleep is blocked; the display may still dim and turn off.
    SystemOnly,
}

impl KeepAwakeScope {
    pub fn from_keep_display(keep_display: bool) -> Self {
        if keep_display {
            Self::SystemAndDisplay
        } else {
            Self::SystemOnly
        }
    }

    /// Continuous execution-state flags requested for this scope.
    pub fn execution_flags(self) -> EXECUTION_STATE {
        match self {
            Self::SystemAndDisplay => ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
            Self::SystemOnly => ES_CONTINUOUS | ES_SYSTEM_REQUIRED,
        }
    }
}

/// Flags that clear every continuous requirement set by this thread.
pub const RELEASED_EXECUTION_FLAGS: EXECUTION_STATE = ES_CONTINUOUS;

/// An active `SetThreadExecutionState` request. Thread-bound (`!Send`, `!Sync`) and
/// refcounted per thread so overlapping guards never release each other prematurely.
#[derive(Debug)]
pub struct KeepAwakeRequest {
    scope: KeepAwakeScope,
    _not_send: PhantomData<*mut ()>,
}

impl KeepAwakeRequest {
    /// Applies `scope` on the current thread. Returns `None` when Windows rejected the call,
    /// in which case nothing is held and no cleanup is needed.
    pub fn acquire(scope: KeepAwakeScope) -> Option<Self> {
        let current = HELD_COUNTS.with(Cell::get);
        let next = with_scope_added(current, scope);
        if desired_flags(next) != desired_flags(current)
            && !set_execution_state(desired_flags(next))
        {
            return None;
        }
        HELD_COUNTS.with(|cell| cell.set(next));
        Some(Self {
            scope,
            _not_send: PhantomData,
        })
    }

    pub fn scope(&self) -> KeepAwakeScope {
        self.scope
    }

    /// Switches the held scope in place. On failure the previous request stays active.
    pub fn set_scope(&mut self, scope: KeepAwakeScope) -> bool {
        if scope == self.scope {
            return true;
        }
        let current = HELD_COUNTS.with(Cell::get);
        let next = with_scope_added(with_scope_removed(current, self.scope), scope);
        if desired_flags(next) != desired_flags(current)
            && !set_execution_state(desired_flags(next))
        {
            return false;
        }
        HELD_COUNTS.with(|cell| cell.set(next));
        self.scope = scope;
        true
    }
}

impl Drop for KeepAwakeRequest {
    fn drop(&mut self) {
        let current = HELD_COUNTS.with(Cell::get);
        let next = with_scope_removed(current, self.scope);
        HELD_COUNTS.with(|cell| cell.set(next));
        if desired_flags(next) != desired_flags(current) {
            // Best effort: if this ever failed, the OS still releases the request when the
            // owning thread or process exits.
            let _ = set_execution_state(desired_flags(next));
        }
    }
}

fn set_execution_state(flags: EXECUTION_STATE) -> bool {
    // SAFETY: `SetThreadExecutionState` takes plain flag bits, has no pointer arguments and
    // only affects the calling thread's power request; a zero return reports failure.
    unsafe { SetThreadExecutionState(flags) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_map_to_continuous_execution_flags() {
        let both = KeepAwakeScope::SystemAndDisplay.execution_flags();
        assert_eq!(
            both,
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
        );
        let system = KeepAwakeScope::SystemOnly.execution_flags();
        assert_eq!(system, ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        assert_eq!(system & ES_DISPLAY_REQUIRED, 0);
        assert_eq!(RELEASED_EXECUTION_FLAGS, ES_CONTINUOUS);
        assert_eq!(
            KeepAwakeScope::from_keep_display(true),
            KeepAwakeScope::SystemAndDisplay
        );
        assert_eq!(
            KeepAwakeScope::from_keep_display(false),
            KeepAwakeScope::SystemOnly
        );
    }

    #[test]
    fn request_switches_scope_and_releases_on_drop() {
        // Runs on a private test thread, so the request cannot leak past the test.
        std::thread::spawn(|| {
            let mut request = KeepAwakeRequest::acquire(KeepAwakeScope::SystemAndDisplay)
                .expect("SetThreadExecutionState accepts a continuous request");
            assert!(request.set_scope(KeepAwakeScope::SystemOnly));
            assert_eq!(request.scope(), KeepAwakeScope::SystemOnly);
            drop(request);
            // After release the previous state reported by the OS is the plain
            // continuous flag: no system or display requirement is held any more.
            // SAFETY: flag-only Win32 call scoped to this test thread.
            let previous = unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            assert_eq!(previous & (ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED), 0);
        })
        .join()
        .expect("keep awake test thread");
    }
}
