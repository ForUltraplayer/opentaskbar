//! One snapshot for expensive per-chip inputs.
//!
//! `WidgetRuntime::tick` is called on every dock frame (up to 144 Hz). Storage and keyboard
//! chips used to call `sample_drives()` / `GetKeyboardLayout` directly from `chip_spec`,
//! producing roughly 300 disk / locale queries per second on an idle dock. This module keeps a
//! single immutable snapshot that `tick` refreshes behind the poll gate and reuses while it is
//! younger than [`SNAPSHOT_TTL`]; every chip renderer reads only that cached copy. Drive scans
//! run on a parked worker because `GetDiskFreeSpaceExW` can block for seconds on a sleeping USB
//! or disconnected network drive.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

use super::telemetry::{DriveSpace, active_keyboard_code_with_previous, sample_drives};

/// Floor between event-driven refresh calls (hover, click, animation frames) that
/// share [`WidgetPollSnapshot`]; the periodic widget tick runs on its own per-source
/// deadlines.
pub const POLL_TTL: Duration = Duration::from_secs(1);
/// Keyboard/IME sample freshness while a Japanese IME layout is active.
pub const KEYBOARD_POLL_TTL: Duration = Duration::from_millis(150);

/// How long a sampled snapshot stays valid. Strictly longer than [`POLL_TTL`]:
/// a TTL equal to the poll gate expires exactly when the next poll is accepted,
/// so every poll re-sampled drives and keyboard layouts. With the longer TTL the
/// 1 s poll gate (hover/click bursts, an open flyout) reuses every other sample.
pub const SNAPSHOT_TTL: Duration = Duration::from_secs(2);

/// `StorageWidget`: `DriveType.Fixed && IsReady`. Filtering happens once per snapshot, never
/// inside a chip renderer (which runs at VSync frequency).
fn fixed_ready(drives: &[DriveSpace]) -> Vec<DriveSpace> {
    const DRIVE_FIXED: u32 = 3;
    drives
        .iter()
        .filter(|d| {
            if !d.letter.is_ascii_alphabetic() {
                return false;
            }
            let root = [d.letter as u16, u16::from(b':'), u16::from(b'\\'), 0];
            unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
        })
        .cloned()
        .collect()
}

/// Latest drive listing published by the background scanner.
#[derive(Clone, Debug, Default)]
pub struct DriveSample {
    pub drives: Vec<DriveSpace>,
    pub fixed_ready: Vec<DriveSpace>,
    /// Increments with every completed scan.
    pub generation: u64,
}

static DRIVE_SAMPLE: Mutex<DriveSample> = Mutex::new(DriveSample {
    drives: Vec::new(),
    fixed_ready: Vec::new(),
    generation: 0,
});
static DRIVE_SCAN_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static DRIVE_WORKER: OnceLock<SyncSender<()>> = OnceLock::new();

/// Releases the scan slot so a later tick can request another scan.
fn release_drive_scan() {
    DRIVE_SCAN_IN_FLIGHT.store(false, Ordering::Release);
}

/// Claims the single scan slot and runs `send` unless a scan is already queued
/// or running (its result satisfies this request too). `send` returning false
/// means no worker accepted the request, so the slot is released for a retry.
fn request_drive_scan_with(in_flight: &AtomicBool, send: impl FnOnce() -> bool) -> bool {
    if in_flight.swap(true, Ordering::AcqRel) {
        return false;
    }
    if !send() {
        in_flight.store(false, Ordering::Release);
    }
    true
}

/// Wakes the drive scanner for the poll snapshot. Never blocks and never
/// touches a drive on the calling thread.
fn request_drive_scan() {
    request_drive_scan_with(&DRIVE_SCAN_IN_FLIGHT, || {
        drive_worker_sender().is_some_and(|worker| {
            !matches!(worker.try_send(()), Err(TrySendError::Disconnected(())))
        })
    });
}

/// The parked drive worker, spawned on first use and kept for the process
/// lifetime so scans cost no thread create/teardown.
fn drive_worker_sender() -> Option<&'static SyncSender<()>> {
    if let Some(sender) = DRIVE_WORKER.get() {
        return Some(sender);
    }
    let (sender, requests) = mpsc::sync_channel(1);
    match std::thread::Builder::new()
        .name("opentaskbar-drives".to_owned())
        .spawn(move || drive_worker_loop(&requests))
    {
        Ok(_) => Some(DRIVE_WORKER.get_or_init(|| sender)),
        Err(_) => None,
    }
}

/// Clears the in-flight slot when a scan iteration ends, including on a panic,
/// so drive sampling is never permanently wedged.
struct ScanInFlightGuard;

impl Drop for ScanInFlightGuard {
    fn drop(&mut self) {
        release_drive_scan();
    }
}

fn drive_worker_loop(requests: &Receiver<()>) {
    while requests.recv().is_ok() {
        let _in_flight = ScanInFlightGuard;
        // Wake-ups queued behind this one are satisfied by the scan below.
        while requests.try_recv().is_ok() {}
        let drives = sample_drives();
        let fixed_ready = fixed_ready(&drives);
        if let Ok(mut sample) = DRIVE_SAMPLE.lock() {
            sample.generation = sample.generation.wrapping_add(1);
            sample.drives = drives;
            sample.fixed_ready = fixed_ready;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct WidgetPollSnapshot {
    /// All sampled drives (used by the dynamic width calculation).
    pub drives: Vec<DriveSpace>,
    /// Fixed + ready drives only (used by the chip, tooltip and flyout).
    pub fixed_ready_drives: Vec<DriveSpace>,
    pub keyboard_code: String,
    sampled_at: Option<Instant>,
    /// When each input was last sampled. The process-wide shared snapshot is
    /// used by docks with different widget sets, so freshness is per input: a
    /// dock that does not use Storage must not erase another dock's drives.
    drives_at: Option<Instant>,
    keyboard_at: Option<Instant>,
    /// Generation of the published drive listing this snapshot holds.
    drive_generation: u64,
}

impl WidgetPollSnapshot {
    /// Builds a snapshot with explicit data (used by unit tests and by the runtime bootstrap).
    pub fn with_samples(
        drives: Vec<DriveSpace>,
        keyboard_code: String,
        sampled_at: Instant,
    ) -> Self {
        let fixed_ready_drives = fixed_ready(&drives);
        Self::with_fixed_samples(drives, fixed_ready_drives, keyboard_code, sampled_at)
    }

    /// Builds a snapshot without probing `GetDriveTypeW` (used by isolated Preview Studio).
    pub fn with_fixed_samples(
        drives: Vec<DriveSpace>,
        fixed_ready_drives: Vec<DriveSpace>,
        keyboard_code: String,
        sampled_at: Instant,
    ) -> Self {
        Self {
            drives,
            fixed_ready_drives,
            keyboard_code,
            sampled_at: Some(sampled_at),
            drives_at: Some(sampled_at),
            keyboard_at: Some(sampled_at),
            drive_generation: 0,
        }
    }

    /// True when the cached values are younger than [`SNAPSHOT_TTL`].
    pub fn is_fresh(&self, now: Instant) -> bool {
        self.sampled_at
            .is_some_and(|at| now.duration_since(at) < SNAPSHOT_TTL)
    }

    /// Drops the sample timestamp so the next freshness check re-samples.
    pub fn invalidate(&mut self) {
        self.sampled_at = None;
    }

    /// Refreshes all snapshot fields from the real providers and stamps them atomically.
    pub fn refresh(&mut self) {
        self.refresh_for(true, true);
    }

    /// Refreshes only when the cached sample is no longer fresh, so repeated
    /// polls inside [`SNAPSHOT_TTL`] reuse one drive/keyboard reading.
    pub fn refresh_if_stale(&mut self, need_drives: bool, need_keyboard: bool) {
        if self.is_fresh(Instant::now()) {
            return;
        }
        self.refresh_for(need_drives, need_keyboard);
    }

    /// Demand-gated refresh: drive scans (`GetDiskFreeSpaceExW`) and keyboard-layout polling only
    /// run when a visible consumer (`storage` / `keyboard` widget) needs them. Drive scans are
    /// handed to a worker and only their latest published result is copied here, so a slow drive
    /// can never stall the caller. A gated-off input releases its retained reading (empty list /
    /// empty code) instead of keeping stale data.
    pub fn refresh_for(&mut self, need_drives: bool, need_keyboard: bool) {
        if need_drives {
            request_drive_scan();
            if let Ok(sample) = DRIVE_SAMPLE.lock() {
                self.apply_drive_sample(&sample);
            }
        } else {
            self.drives.clear();
            self.fixed_ready_drives.clear();
        }
        self.keyboard_code = if need_keyboard {
            active_keyboard_code_with_previous(&self.keyboard_code)
        } else {
            String::new()
        };
        self.sampled_at = Some(Instant::now());
    }

    /// Copies a published listing into the snapshot when it is newer than the
    /// one it holds. Returns whether anything was replaced.
    fn apply_drive_sample(&mut self, sample: &DriveSample) -> bool {
        if sample.generation == self.drive_generation {
            return false;
        }
        self.drive_generation = sample.generation;
        self.drives.clone_from(&sample.drives);
        self.fixed_ready_drives.clone_from(&sample.fixed_ready);
        true
    }

    pub fn release_unused(&mut self, need_drives: bool, need_keyboard: bool) {
        let mut cleared = false;
        if !need_drives {
            cleared = !self.drives.is_empty();
            self.drives = Vec::new();
            self.fixed_ready_drives = Vec::new();
        }
        if !need_keyboard {
            cleared |= !self.keyboard_code.is_empty();
            self.keyboard_code = String::new();
        }
        // Re-enabling a widget must not wait out the TTL of a sample collected
        // while it was off (which no longer holds its reading).
        if cleared {
            self.invalidate();
        }
    }

    /// Refreshes a snapshot shared by several docks: samples only the inputs this dock
    /// needs, and only when no dock sampled them within [`POLL_TTL`]. Inputs that are
    /// not needed keep their last reading instead of being erased, so a dock without
    /// Storage or Keyboard cannot wipe another dock's fresh sample.
    pub fn refresh_shared_for(&mut self, need_drives: bool, need_keyboard: bool, now: Instant) {
        let stale =
            |at: Option<Instant>| at.is_none_or(|at| now.saturating_duration_since(at) >= POLL_TTL);
        let mut sampled = false;
        if need_drives && stale(self.drives_at) {
            // Never scan drives on the UI thread: wake the parked worker and
            // copy its latest published listing; a scan still running is
            // picked up on the next tick.
            request_drive_scan();
            let applied = DRIVE_SAMPLE
                .lock()
                .is_ok_and(|sample| self.apply_drive_sample(&sample));
            if applied {
                self.drives_at = Some(now);
                sampled = true;
            }
        }
        let keyboard_ttl = if super::telemetry::is_japanese_keyboard_code(&self.keyboard_code) {
            KEYBOARD_POLL_TTL
        } else {
            POLL_TTL
        };
        if need_keyboard
            && self
                .keyboard_at
                .is_none_or(|at| now.saturating_duration_since(at) >= keyboard_ttl)
        {
            self.keyboard_code = active_keyboard_code_with_previous(&self.keyboard_code);
            self.keyboard_at = Some(now);
            sampled = true;
        }
        // Only an actual sample advances the stamp, so a second dock can tell
        // that it reused the first dock's reading.
        if sampled {
            self.sampled_at = Some(now);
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
