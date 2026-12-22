//! Process-wide session suspension (lock screen / display off) for background workers.
//!
//! The dock receives WTS session and display-status notifications and records the
//! combined state here, so workers in this crate (radio monitor, update watcher) can
//! skip periodic work while nothing can be seen. The watchdog heartbeat deliberately
//! ignores it: taskbar recovery must keep running.

use std::sync::atomic::{AtomicBool, Ordering};

static SUSPENDED: AtomicBool = AtomicBool::new(false);

/// Records the suspension state; returns whether it changed.
pub fn set_suspended(suspended: bool) -> bool {
    SUSPENDED.swap(suspended, Ordering::AcqRel) != suspended
}

/// True while the Windows session is locked or the display is powered off.
pub fn is_suspended() -> bool {
    SUSPENDED.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspension_flag_reports_changes() {
        // The flag is process-wide: restore the previous value even on a failed assertion.
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_suspended(self.0);
            }
        }
        let _restore = Restore(is_suspended());
        assert!(set_suspended(true));
        assert!(is_suspended());
        assert!(!set_suspended(true), "a repeated state is not a change");
        assert!(set_suspended(false));
        assert!(!is_suspended());
    }
}
