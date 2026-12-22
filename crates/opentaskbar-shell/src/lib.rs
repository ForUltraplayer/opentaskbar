//! Windows taskbar replacement safety layer: recovery journal, out-of-process
//! watchdog with heartbeat, non-blocking Explorer hide/restore, flyout position
//! journal, AppBar choke point and running-window tracker.
#![cfg(windows)]
// Two `syn` majors come from third-party build/proc-macro dependencies; the
// workspace dependency versions are outside this crate's control.
#![allow(clippy::multiple_crate_versions)]
// Tests exercise failure paths by design: `unwrap`/`expect`/`panic!` keep assertions
// terse, and `let _ = ...` is best-effort cleanup of temp files/directories.
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::let_underscore_must_use,
        clippy::let_underscore_untyped
    )
)]

pub mod appbar;
pub mod flyout_journal;
pub mod flyout_reposition;
pub mod flyout_writer;
pub mod journal;
pub mod modifiers;
pub mod native_tray;
pub mod session;
pub mod taskbar;
pub mod tracker;
pub mod watchdog;
pub mod window_events;
pub mod window_rules;
