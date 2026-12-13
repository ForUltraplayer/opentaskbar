//! One-second TTL snapshot for expensive per-chip inputs.
//!
//! `WidgetRuntime::tick` is called on every dock frame (up to 144 Hz). Storage and keyboard
//! chips used to call `sample_drives()` / `GetKeyboardLayout` directly from `chip_spec`,
//! producing roughly 300 disk / locale queries per second on an idle dock. This module keeps a
//! single immutable snapshot that `tick` refreshes behind the existing `last_poll` (1 s) gate;
//! every chip renderer reads only that cached copy.
// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::time::{Duration, Instant};

use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

use super::telemetry::{DriveSpace, active_keyboard_code, sample_drives};

/// Sensor polling cadence shared with `WidgetRuntime::last_poll`.
pub const POLL_TTL: Duration = Duration::from_secs(1);

/// `StorageWidget`: `DriveType.Fixed && IsReady`. Filtering happens once per snapshot, never
/// inside a chip renderer (which runs at VSync frequency).
fn fixed_ready(drives: &[DriveSpace]) -> Vec<DriveSpace> {
    const DRIVE_FIXED: u32 = 3;
    drives
        .iter()
        .filter(|d| {
            let root: Vec<u16> = format!("{}:\\\0", d.letter).encode_utf16().collect();
            unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
        })
        .cloned()
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct WidgetPollSnapshot {
    /// All sampled drives (used by the dynamic width calculation).
    pub drives: Vec<DriveSpace>,
    /// Fixed + ready drives only (used by the chip, tooltip and flyout).
    pub fixed_ready_drives: Vec<DriveSpace>,
    pub keyboard_code: String,
    sampled_at: Option<Instant>,
}

impl WidgetPollSnapshot {
    /// Builds a snapshot with explicit data (used by unit tests and by the runtime bootstrap).
    pub fn with_samples(
        drives: Vec<DriveSpace>,
        keyboard_code: String,
        sampled_at: Instant,
    ) -> Self {
        let fixed_ready_drives = fixed_ready(&drives);
        Self {
            drives,
            fixed_ready_drives,
            keyboard_code,
            sampled_at: Some(sampled_at),
        }
    }

    /// True when the cached values are younger than `POLL_TTL`.
    pub fn is_fresh(&self, now: Instant) -> bool {
        self.sampled_at
            .is_some_and(|at| now.duration_since(at) < POLL_TTL)
    }

    /// Refreshes all snapshot fields from the real providers and stamps them atomically.
    pub fn refresh(&mut self) {
        self.refresh_for(true, true);
    }

    /// Demand-gated refresh: drive scans (`GetDiskFreeSpaceExW`) and keyboard-layout polling only
    /// run when a visible consumer (`storage` / `keyboard` widget) needs them. A gated-off input
    /// releases its retained reading (empty list / empty code) instead of keeping stale data.
    pub fn refresh_for(&mut self, need_drives: bool, need_keyboard: bool) {
        let drives = if need_drives {
            sample_drives()
        } else {
            Vec::new()
        };
        let keyboard_code = if need_keyboard {
            active_keyboard_code()
        } else {
            String::new()
        };
        *self = Self::with_samples(drives, keyboard_code, Instant::now());
    }

    pub fn release_unused(&mut self, need_drives: bool, need_keyboard: bool) {
        if !need_drives {
            self.drives = Vec::new();
            self.fixed_ready_drives = Vec::new();
        }
        if !need_keyboard {
            self.keyboard_code = String::new();
        }
    }

    /// Fixed + ready drives for chip renderers (zero per-frame disk/drive-type queries).
    pub fn fixed_drives(&self) -> &[DriveSpace] {
        &self.fixed_ready_drives
    }

    pub fn sampled_at(&self) -> Option<Instant> {
        self.sampled_at
    }
}

#[cfg(test)]
#[path = "../tests/unit/widget_snapshot_tests.rs"]
mod tests;
