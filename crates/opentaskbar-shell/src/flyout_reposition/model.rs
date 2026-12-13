//! Shared model: flyout kinds, anchor rects, constants and process-wide state.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicU64, AtomicUsize};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER};

pub use crate::flyout_writer::START_EXE as START_MENU_EXE;
pub const CORE_WINDOW_CLASS: &str = "windows.ui.core.corewindow";
pub(crate) const ATTEMPTS: usize = 40;
pub(crate) const ATTEMPT_DELAY_MS: u64 = 20;
/// `RepositionSearchAsync`: 35 attempts x 20 ms, then 5 settle frames x 30 ms.
pub(crate) const SEARCH_ATTEMPTS: usize = 35;
pub(crate) const SEARCH_DELAY_MS: u64 = 20;
pub(crate) const SEARCH_SETTLE_FRAMES: usize = 5;
pub(crate) const SEARCH_SETTLE_DELAY_MS: u64 = 30;
/// Bounded retries after the settle frames if the window still sits away from
/// the target recomputed from its current size.
pub(crate) const SEARCH_SETTLE_RETRIES: usize = 3;
/// Search's own post-placement monitor: bounded in time and in corrections so
/// a cold SearchHost that shrinks late still lands on its anchor without a
/// monitor thread living for the whole open session.
pub(crate) const SEARCH_MONITOR_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const SEARCH_MONITOR_POLL_MS: u64 = 100;
pub(crate) const SEARCH_MONITOR_MAX_CORRECTIONS: u8 = 10;
/// `RepositionControlCenterAsync`: 24 attempts x 25 ms and one 75 ms re-assert.
pub(crate) const CONTROL_CENTER_ATTEMPTS: usize = 24;
pub(crate) const CONTROL_CENTER_DELAY_MS: u64 = 25;
pub(crate) const CONTROL_CENTER_REASSERT_MS: u64 = 75;
pub(crate) const SWP_FLAGS: u32 = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
pub(crate) const CONTROL_CENTER_CLASS: &str = "ControlCenterWindow";
/// The `is_anchored` → `is_valid_hwnd` → `pid_is_start_host` chain is polled on
/// the dock's 200 ms tick. Reopening the process and reading its image path on
/// every tick is pure disk/process I/O on a hot path, so both successful and
/// failed lookups are memoized for a short window. An empty string is the
/// failure sentinel; a failed lookup keeps returning `false` just like the
/// uncached code, but no longer retries the process query on the next tick.
pub(crate) const PID_EXE_CACHE_TTL: Duration = Duration::from_secs(2);
pub(crate) static PID_EXE_CACHE: OnceLock<Mutex<HashMap<u32, (String, Instant)>>> = OnceLock::new();
/// Which native shell flyout a reposition worker owns. Each kind has its own
/// generation, mirroring the reference per-surface `CancellationTokenSource`: opening
/// Search must not cancel an in-flight Start worker (and vice versa).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlyoutKind {
    #[default]
    Start,
    Search,
    ControlCenter,
}

impl FlyoutKind {
    #[must_use]
    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Start => 0,
            Self::Search => 1,
            Self::ControlCenter => 2,
        }
    }

    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Search => "Search",
            Self::ControlCenter => "ControlCenter",
        }
    }
}
/// Bumped on every new reposition request for a given flyout. Workers capture
/// it and abort as soon as a newer request (or a journal restore) supersedes
/// them. A single global counter would let one surface cancel another.
pub(crate) static GENERATION: [AtomicU64; 3] =
    [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
pub(crate) static ANCHORED: AtomicBool = AtomicBool::new(false);
pub(crate) static ANCHOR_VALID: AtomicBool = AtomicBool::new(false);
pub(crate) static ANCHORED_HWND: AtomicUsize = AtomicUsize::new(0);
/// True between scheduling a reposition attempt and its conclusion (success or
/// exhaustion). The reposition scheduler uses this to suppress the auto-hide
/// fallback while an attempt is still running.
pub(crate) static ANCHOR_ATTEMPT: AtomicBool = AtomicBool::new(false);
/// -1 = enabled by default, 0/1 = explicit override from the app settings flag.
/// Deliberately independent of `flyout_writer`'s (journal) flag.
pub(crate) static ENABLED_OVERRIDE: AtomicI8 = AtomicI8::new(-1);
/// Screen-space rectangle of the dock Start button (physical pixels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Anchor {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Anchor {
    #[must_use]
    pub const fn width(self) -> i32 {
        self.right - self.left
    }

    #[must_use]
    pub const fn height(self) -> i32 {
        self.bottom - self.top
    }

    #[must_use]
    pub const fn is_valid(self) -> bool {
        self.right > self.left && self.bottom > self.top
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscDelivery {
    SendInput,
    Posted,
}
