//! Anchors the native Windows Start flyout to the dock's Start button on both
//! Windows 10 (a small `CoreWindow` popup) and Windows 11 (a monitor-sized
//! XAML canvas with the real flyout drawn inside it).
//!
//! The public surface is deliberately tiny so the app crate can drive it from
//! its cloak/foreground hooks:
//!
//! - [`find_start_window`] discovers the live Start window by process identity,
//!   with a class-only fallback,
//! - [`reposition_flyout`] schedules a bounded, generation-cancellable move
//!   loop for [`FlyoutKind::Start`], [`FlyoutKind::Search`] or
//!   [`FlyoutKind::ControlCenter`]; [`reposition_start`] is the Start wrapper,
//! - [`is_anchored`] reports whether the last Start loop actually succeeded and
//!   the window is still open, [`anchor_pending`] reports an in-flight attempt,
//! - [`close_start`] focuses the flyout and injects `VK_ESCAPE` (falling back to
//!   posted key messages when focus cannot be acquired), and
//!   [`open_start_via_syscommand`] posts `SC_TASKLIST` **without blocking**.
//!
//! Generation ownership is strict: `mark_opened()` is fired only by the
//! UNCLOAKED hook, *before* the new anchor worker is scheduled, so a
//! verification step can never cancel that worker. Verification of a shell
//! open (and its `VK_LWIN` fallback) runs on a worker thread and never touches
//! the generation counter. A delayed close carries a token/HWND guard so it
//! cannot invalidate a newer open.
//!
//! `flyout_writer::remember()` is called with the *original* position before
//! the first move, so the native watchdog can restore every flyout on
//! shutdown.

mod discovery;
mod geometry;
mod input;
mod model;
mod state;
mod workers;

pub(crate) use discovery::active_search_window;
pub use discovery::{exe_is_start_host, find_search_window, find_start_window, is_valid_hwnd};
pub use geometry::{
    canvas_local_x, compute_control_center_target, compute_flyout_target, compute_search_target,
    compute_target, edge_implied_by_anchor, hwnd_is_usable, is_full_screen_canvas, side_flyout_y,
};
pub use input::{
    StartCloseResult, close_is_verified, close_search, close_start, esc_delivery, escape_inputs,
    escape_messages, open_fallback_needed, open_is_verified, open_start_via_syscommand,
    target_ready_for_escape,
};
pub use model::{Anchor, CORE_WINDOW_CLASS, EscDelivery, FlyoutKind, START_MENU_EXE};
pub use state::{anchor_pending, is_anchored, is_enabled, mark_closed, mark_opened, set_enabled};
#[cfg(test)]
pub(crate) use workers::{
    SearchStability, configured_edge, consistent_edge, fast_canvas_eligible, search_monitor_action,
    search_rect_is_panel,
};
pub use workers::{
    apply_cached_search_window, apply_cached_start_canvas, reposition_flyout, reposition_start,
    set_configured_edge,
};

// Test-only aliases: the relocated unit module uses `use super::*` and must see
// the same private helpers it saw before the split.
#[cfg(test)]
use crate::flyout_writer;
#[cfg(test)]
use discovery::{cache_entry_fresh, cached_process_exe_with, is_window_live, pid_exe_cache};
#[cfg(test)]
use model::{
    CONTROL_CENTER_ATTEMPTS, CONTROL_CENTER_DELAY_MS, CONTROL_CENTER_REASSERT_MS,
    PID_EXE_CACHE_TTL, SEARCH_ATTEMPTS, SEARCH_DELAY_MS, SEARCH_MONITOR_MAX_CORRECTIONS,
    SEARCH_MONITOR_TIMEOUT, SEARCH_SETTLE_DELAY_MS, SEARCH_SETTLE_FRAMES, SEARCH_SETTLE_RETRIES,
};
#[cfg(test)]
use opentaskbar_core::settings::DockEdge;
#[cfg(test)]
use state::{
    CloseSessionGuard, begin_close, bump_generation, cancelled, clear_close_session,
    close_session_is_current, generation_for, invalidate_anchor, mark_closed_for_session,
    override_is_enabled, token_is_current, with_close_session,
};
#[cfg(test)]
use std::sync::Mutex;
#[cfg(test)]
use std::time::{Duration, Instant};
#[cfg(test)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VK_ESCAPE, VK_LWIN,
};
#[cfg(test)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SC_TASKLIST, WM_KEYDOWN, WM_KEYUP, WM_SYSCOMMAND,
};

#[cfg(test)]
#[path = "../tests/unit/flyout_reposition_tests.rs"]
mod tests;
