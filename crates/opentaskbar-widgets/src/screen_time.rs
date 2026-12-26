//! Local-only foreground Screen Time accounting, 7-day rolling window, and
//! compact atomic JSON persistence (`%LOCALAPPDATA%\OpenTaskbar\screen-time.json`).
//!
//! Nothing ever leaves the machine: no network access, no telemetry, and zero
//! background polling threads. All accounting methods accept injected monotonic
//! and local wall-clock inputs so midnight rollover, idle/lock/display-off
//! pauses, and clock jumps are deterministically testable.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// Rolling retention window in local calendar days (inclusive of today).
pub const HISTORY_DAYS: usize = 7;
/// User inactivity threshold before time is treated as idle (5 minutes).
pub const IDLE_THRESHOLD_MS: u64 = 5 * 60 * 1_000;
/// Minimum interval between batched background disk writes while dirty.
pub const FLUSH_INTERVAL: Duration = Duration::from_secs(120);
/// Upper bound on persisted file size to guard against corrupt/oversized input.
const MAX_STORE_BYTES: u64 = 8 * 1024 * 1024;
/// Upper bound on distinct apps retained per calendar day.
const MAX_APPS_PER_DAY: usize = 256;
const STORE_VERSION: u32 = 1;

/// Local calendar date (`YYYY-MM-DD`) with exact proleptic Gregorian arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CivilDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl TryFrom<String> for CivilDate {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse_iso(&value).ok_or("invalid date")
    }
}
impl From<CivilDate> for String {
    fn from(value: CivilDate) -> Self {
        value.to_iso()
    }
}

impl CivilDate {
    #[must_use]
    pub const fn new(year: i32, month: u8, day: u8) -> Self {
        Self { year, month, day }
    }

    /// Days since `1970-01-01` (Howard Hinnant's civil algorithm).
    #[must_use]
    pub fn to_days(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = (y - era * 400) as u64;
        let m = u64::from(self.month);
        let d = u64::from(self.day);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe as i64 - 719_468
    }

    /// Inverse of [`Self::to_days`].
    #[must_use]
    pub fn from_days(days: i64) -> Self {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = if m <= 2 { y + 1 } else { y };
        Self {
            year: y as i32,
            month: m as u8,
            day: d as u8,
        }
    }

    #[must_use]
    pub fn add_days(self, delta: i64) -> Self {
        Self::from_days(self.to_days().saturating_add(delta))
    }

    #[must_use]
    pub fn next_day(self) -> Self {
        self.add_days(1)
    }

    #[must_use]
    pub fn prev_day(self) -> Self {
        self.add_days(-1)
    }

    /// Day of week where `0 = Sunday .. 6 = Saturday` (matches `telemetry::weekday_name`).
    #[must_use]
    pub fn weekday_sun0(self) -> u32 {
        (self.to_days() + 4).rem_euclid(7) as u32
    }

    /// Weekday as `0 = Sunday .. 6 = Saturday` in a `u8` for label lookups.
    #[must_use]
    pub fn weekday(self) -> u8 {
        self.weekday_sun0() as u8
    }

    /// Parses `"YYYY-MM-DD"`.
    #[must_use]
    pub fn parse_iso(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return None;
        }
        let year = text.get(0..4)?.parse::<i32>().ok()?;
        let month = text.get(5..7)?.parse::<u8>().ok()?;
        let day = text.get(8..10)?.parse::<u8>().ok()?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        let candidate = Self::new(year, month, day);
        // Reject impossible dates like 2026-02-30 by round-tripping through day count.
        (Self::from_days(candidate.to_days()) == candidate).then_some(candidate)
    }

    #[must_use]
    pub fn to_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// Returns the local calendar date and seconds elapsed since local midnight (`0..86_400`).
#[must_use]
pub fn local_now() -> (CivilDate, u32) {
    let mut st = SYSTEMTIME::default();
    // SAFETY: `GetLocalTime` writes into a stack-allocated `SYSTEMTIME`.
    unsafe {
        GetLocalTime(&raw mut st);
    }
    let date = CivilDate::new(i32::from(st.wYear), st.wMonth as u8, st.wDay as u8);
    let secs = u32::from(st.wHour) * 3600 + u32::from(st.wMinute) * 60 + u32::from(st.wSecond);
    (date, secs.min(86_399))
}

/// Metadata stored once per tracked executable to keep `screen-time.json` compact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredAppMeta {
    /// Original executable path for icon resolution.
    pub p: String,
    /// User-facing display name resolved via the dock's app identity pipeline.
    pub n: String,
    /// Optional packaged shell icon specifier (`shell:AppsFolder\<AUMID>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub i: Option<String>,
}

/// Compact on-disk representation of the last 7 days of screen time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenTimeStore {
    pub v: u32,
    /// Monotonic counter incremented when the user clears history so a running
    /// dock process detects a clear initiated from the Settings process.
    pub reset_seq: u64,
    /// App metadata table keyed by normalized lowercase executable path.
    pub apps: BTreeMap<String, StoredAppMeta>,
    /// Daily usage map: `"YYYY-MM-DD"` -> `exe_key` -> active seconds.
    pub days: BTreeMap<CivilDate, BTreeMap<String, u64>>,
}

impl Default for ScreenTimeStore {
    fn default() -> Self {
        Self {
            v: STORE_VERSION,
            reset_seq: 0,
            apps: BTreeMap::new(),
            days: BTreeMap::new(),
        }
    }
}

impl ScreenTimeStore {
    /// Prunes days outside the 7-day rolling window `[today - 6 ..= today]` and
    /// drops any orphaned app metadata no longer referenced by a retained day.
    pub fn prune_to_window(&mut self, today: CivilDate) -> bool {
        let min_days = today.to_days() - (HISTORY_DAYS as i64 - 1);
        let max_days = today.to_days();
        let before_days = self.days.len();
        self.days.retain(|date, apps| {
            let d = date.to_days();
            apps.retain(|_, secs| *secs > 0);
            d >= min_days && d <= max_days && !apps.is_empty()
        });
        // Enforce per-day app cap to bound file size even on extreme workloads.
        let mut trimmed = self.days.len() != before_days;
        for day_apps in self.days.values_mut() {
            if day_apps.len() > MAX_APPS_PER_DAY {
                let mut pairs: Vec<(String, u64)> =
                    day_apps.iter().map(|(k, &v)| (k.clone(), v)).collect();
                pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                pairs.truncate(MAX_APPS_PER_DAY);
                *day_apps = pairs.into_iter().collect();
                trimmed = true;
            }
        }
        let before_apps = self.apps.len();
        self.apps
            .retain(|key, _| self.days.values().any(|day| day.contains_key(key)));
        trimmed || self.apps.len() != before_apps
    }

    /// Records `secs` of active usage for `exe_key` on `date`.
    pub fn add_seconds(&mut self, date: CivilDate, exe_key: &str, secs: u64) {
        if secs == 0 || exe_key.is_empty() {
            return;
        }
        let day = self.days.entry(date).or_default();
        if let Some(entry) = day.get_mut(exe_key) {
            *entry = entry.saturating_add(secs);
        } else {
            day.insert(exe_key.to_owned(), secs);
        }
    }

    /// Subtracts up to `secs` from `exe_key` on `date` (used to roll back an
    /// unconfirmed idle tail when inactivity crosses `IDLE_THRESHOLD_MS`).
    pub fn subtract_seconds(&mut self, date: CivilDate, exe_key: &str, secs: u64) -> u64 {
        if secs == 0 || exe_key.is_empty() {
            return 0;
        }
        let Some(day) = self.days.get_mut(&date) else {
            return 0;
        };
        let Some(existing) = day.get_mut(exe_key) else {
            return 0;
        };
        let removed = (*existing).min(secs);
        *existing -= removed;
        if *existing == 0 {
            day.remove(exe_key);
        }
        if day.is_empty() {
            self.days.remove(&date);
        }
        removed
    }

    #[must_use]
    pub fn day_total_secs(&self, date: CivilDate) -> u64 {
        self.days.get(&date).map_or(0, |apps| {
            apps.values().copied().fold(0u64, u64::saturating_add)
        })
    }

    /// Returns the 7-day rolling window `[today - 6 ..= today]` in chronological order.
    #[must_use]
    pub fn seven_day_window(&self, today: CivilDate) -> [DaySummary; HISTORY_DAYS] {
        std::array::from_fn(|idx| {
            let offset = idx as i64 - (HISTORY_DAYS as i64 - 1);
            let date = today.add_days(offset);
            DaySummary {
                date,
                total_secs: self.day_total_secs(date),
            }
        })
    }

    /// Include days with no activity in the displayed seven-day average.
    #[must_use]
    pub fn seven_day_average_secs(&self, today: CivilDate) -> u64 {
        self.seven_day_window(today)
            .iter()
            .map(|d| d.total_secs)
            .fold(0u64, u64::saturating_add)
            / HISTORY_DAYS as u64
    }

    /// Ties use the same executable ordering as the pill fingerprint.
    #[must_use]
    pub fn top_apps_for_day(&self, date: CivilDate, limit: usize) -> Vec<AppUsageEntry> {
        if limit == 0 {
            return Vec::new();
        }
        let Some(day) = self.days.get(&date) else {
            return Vec::new();
        };

        let mut ranking: Vec<_> = day.iter().filter(|(_, secs)| **secs > 0).collect();
        ranking.sort_unstable_by(|(a, left), (b, right)| right.cmp(left).then_with(|| a.cmp(b)));
        ranking
            .into_iter()
            .take(limit)
            .map(|(exe_key, &seconds)| {
                let meta = self.apps.get(exe_key);
                let exe_path = meta.map(|m| m.p.clone()).unwrap_or_else(|| exe_key.clone());
                let display_name = meta
                    .map(|m| m.n.clone())
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| {
                        opentaskbar_platform::screen_time::fallback_exe_display_name(&exe_path)
                    });
                let icon_spec = meta.and_then(|m| m.i.clone());
                AppUsageEntry {
                    exe_key: exe_key.clone(),
                    exe_path,
                    display_name,
                    icon_spec,
                    seconds,
                }
            })
            .collect()
    }
}

/// Summary of one calendar day inside the 7-day rolling window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DaySummary {
    pub date: CivilDate,
    pub total_secs: u64,
}

/// One aggregated app row for a given day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppUsageEntry {
    pub exe_key: String,
    pub exe_path: String,
    pub display_name: String,
    pub icon_spec: Option<String>,
    pub seconds: u64,
}

/// Loads `ScreenTimeStore` from `path`. Missing files return an empty store;
/// oversized or corrupt files return an error so callers can recover cleanly.
pub fn load_from(path: &Path) -> io::Result<ScreenTimeStore> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(ScreenTimeStore::default()),
        Err(err) => return Err(err),
    };
    let mut raw = String::new();
    let mut limited = file.take(MAX_STORE_BYTES + 1);
    limited.read_to_string(&mut raw)?;
    if raw.len() as u64 > MAX_STORE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "screen-time store exceeds maximum size",
        ));
    }
    let mut store: ScreenTimeStore = serde_json::from_str(&raw)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    store.v = STORE_VERSION;
    Ok(store)
}

/// Atomically persists `store` as compact JSON via a sibling `.tmp` file.
pub fn save_to(path: &Path, store: &ScreenTimeStore) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json =
        serde_json::to_vec(store).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp_path = PathBuf::from(tmp);
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)?;
        file.write_all(&json)?;
        file.sync_all()?;
    }
    opentaskbar_core::settings::replace_file_with_retry(&tmp_path, path)
}

/// Clears saved history at `path` while bumping `reset_seq` so a running dock
/// process observes the clear on settings reload.
pub fn clear_at(path: &Path) -> io::Result<u64> {
    let _lock = opentaskbar_core::settings::lock_settings_write(path)?;
    let prev_seq = match load_from(path) {
        Ok(store) => store.reset_seq,
        Err(err) if err.kind() == io::ErrorKind::InvalidData => 0,
        Err(err) => return Err(err),
    };
    let next_seq = prev_seq.saturating_add(1);
    let empty = ScreenTimeStore {
        v: STORE_VERSION,
        reset_seq: next_seq,
        apps: BTreeMap::new(),
        days: BTreeMap::new(),
    };
    save_to(path, &empty)?;
    Ok(next_seq)
}

/// Clears the default `%LOCALAPPDATA%\OpenTaskbar\screen-time.json` store.
pub fn clear_default_history() -> io::Result<u64> {
    clear_at(&opentaskbar_core::paths::screen_time_path())
}

/// Foreground app input passed into [`ScreenTimeTracker::on_foreground_change`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForegroundApp {
    pub exe_key: String,
    pub exe_path: String,
    pub display_name: String,
    pub icon_spec: Option<String>,
}

impl From<opentaskbar_platform::screen_time::ForegroundAppIdentity> for ForegroundApp {
    fn from(id: opentaskbar_platform::screen_time::ForegroundAppIdentity) -> Self {
        Self {
            exe_key: id.exe_key,
            exe_path: id.exe_path,
            display_name: id.display_name,
            icon_spec: id.icon_spec,
        }
    }
}

#[derive(Default, Debug)]
struct Suspension {
    locked: bool,
    display_off: bool,
    suspended: bool,
}

/// Event-driven, batched foreground Screen Time tracker.
#[derive(Debug)]
pub struct ScreenTimeTracker {
    storage_path: PathBuf,
    store: ScreenTimeStore,
    active_app: Option<ForegroundApp>,
    last_mono: Option<Instant>,
    last_date: Option<CivilDate>,
    frac_ms: u64,
    suspension: Suspension,
    paused_idle: bool,
    prev_idle_ms: u64,
    // A shell-initiated focus change does not confirm user activity. Keep the
    // original app and date for each pending interval until input resumes.
    pending_idle: Vec<(CivilDate, String, u64)>,
    dirty: bool,
    dirty_since: Option<Instant>,
    last_flush: Option<Instant>,
    /// Incremented whenever the store contents change.
    revision: u64,
    /// Incremented only when the dock pill's visible summary (today's minute
    /// bucket, top-3 app keys, or date) changes so GPU chip surfaces stay cached.
    pill_revision: u64,
    cached_pill_date: Option<CivilDate>,
    cached_pill_bucket: u64,
    cached_pill_top3: [String; 3],
}

/// Self-contained snapshot written outside the tracker mutex.
pub struct PendingScreenTimeFlush {
    pub storage_path: PathBuf,
    pub today: Option<CivilDate>,
    pub store: ScreenTimeStore,
}

/// Writes a snapshot captured by [`ScreenTimeTracker::take_due_flush`] under
/// the cross-process settings write lock, honoring any newer `reset_seq` on disk.
pub fn write_pending_flush(pending: &PendingScreenTimeFlush) -> io::Result<bool> {
    let _lock = opentaskbar_core::settings::lock_settings_write(&pending.storage_path)?;
    if let Ok(disk) = load_from(&pending.storage_path)
        && disk.reset_seq > pending.store.reset_seq
    {
        return Ok(false);
    }
    save_to(&pending.storage_path, &pending.store)?;
    Ok(true)
}

/// Submits a background flush on the shared telemetry worker pool.
pub fn schedule_background_flush(
    pending: PendingScreenTimeFlush,
    on_complete: impl FnOnce(io::Result<bool>) + Send + 'static,
) -> io::Result<()> {
    crate::telemetry::worker_pool::submit(Box::new(move || {
        on_complete(write_pending_flush(&pending));
    }))
}

impl ScreenTimeTracker {
    /// Opens (or initializes) a tracker backed by `storage_path`, pruning entries
    /// older than 7 days relative to `today`.
    pub fn open_at(storage_path: PathBuf, today: CivilDate) -> Self {
        let mut store = match load_from(&storage_path) {
            Ok(store) => store,
            Err(err) => {
                opentaskbar_core::log::warn(format!(
                    "Screen time: starting fresh after unreadable store: {err}"
                ));
                ScreenTimeStore::default()
            }
        };
        let pruned = store.prune_to_window(today);
        let mut tracker = Self {
            storage_path,
            store,
            active_app: None,
            last_mono: None,
            last_date: Some(today),
            frac_ms: 0,
            suspension: Suspension::default(),
            paused_idle: false,
            prev_idle_ms: 0,
            pending_idle: Vec::new(),
            dirty: pruned,
            dirty_since: pruned.then(Instant::now),
            last_flush: None,
            revision: 1,
            pill_revision: 1,
            cached_pill_date: None,
            cached_pill_bucket: 0,
            cached_pill_top3: [String::new(), String::new(), String::new()],
        };
        tracker.refresh_pill_fingerprint(today);
        tracker
    }

    /// Creates an in-memory tracker with no disk path (used by isolated Preview Studio).
    #[must_use]
    pub fn in_memory(mut store: ScreenTimeStore, today: CivilDate) -> Self {
        let _ = store.prune_to_window(today);
        let mut tracker = Self {
            storage_path: PathBuf::new(),
            store,
            active_app: None,
            last_mono: None,
            last_date: Some(today),
            frac_ms: 0,
            suspension: Suspension::default(),
            paused_idle: false,
            prev_idle_ms: 0,
            pending_idle: Vec::new(),
            dirty: false,
            dirty_since: None,
            last_flush: None,
            revision: 1,
            pill_revision: 1,
            cached_pill_date: None,
            cached_pill_bucket: 0,
            cached_pill_top3: [String::new(), String::new(), String::new()],
        };
        tracker.refresh_pill_fingerprint(today);
        tracker
    }

    /// Opens the default `%LOCALAPPDATA%\OpenTaskbar\screen-time.json` tracker.
    pub fn open_default() -> Self {
        let (today, _) = local_now();
        Self::open_at(opentaskbar_core::paths::screen_time_path(), today)
    }

    #[must_use]
    pub fn store(&self) -> &ScreenTimeStore {
        &self.store
    }

    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.suspension.locked
            || self.suspension.display_off
            || self.suspension.suspended
            || self.paused_idle
    }

    #[must_use]
    pub fn session_started(&self) -> bool {
        self.active_app.is_some() || !self.pending_idle.is_empty() || self.dirty
    }

    #[must_use]
    pub fn active_app_key(&self) -> Option<&str> {
        self.active_app.as_ref().map(|app| app.exe_key.as_str())
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn pill_revision(&self) -> u64 {
        self.pill_revision
    }

    /// Records a foreground window switch from `EVENT_SYSTEM_FOREGROUND`.
    /// Call [`Self::take_due_flush`] after releasing any tracker mutex so disk
    /// writes run off the UI thread.
    pub fn on_foreground_change(
        &mut self,
        app: Option<ForegroundApp>,
        mono: Instant,
        date: CivilDate,
        secs_since_midnight: u32,
        idle_ms: u64,
    ) {
        self.advance_to(mono, date, secs_since_midnight, idle_ms);
        self.active_app = app;
    }

    /// Updates active accounting on an existing dock tick without polling foreground
    /// windows. Returns `true` when the dock pill's visible summary changed.
    /// Call [`Self::take_due_flush`] after releasing any tracker mutex so disk
    /// writes run off the UI thread.
    pub fn observe_activity(
        &mut self,
        mono: Instant,
        date: CivilDate,
        secs_since_midnight: u32,
        idle_ms: u64,
    ) -> bool {
        let prev_pill = self.pill_revision;
        self.advance_to(mono, date, secs_since_midnight, idle_ms);
        self.pill_revision != prev_pill
    }

    /// Snapshots pending dirty state when the batched flush interval elapsed,
    /// clearing the dirty bit optimistically so callers can write to disk after
    /// dropping the tracker lock.
    #[must_use]
    pub fn take_due_flush(&mut self, mono: Instant) -> Option<PendingScreenTimeFlush> {
        if !self.dirty {
            return None;
        }
        let anchor = self.dirty_since.or(self.last_flush);
        let due = anchor.is_some_and(|at| mono.saturating_duration_since(at) >= FLUSH_INTERVAL);
        if !due {
            return None;
        }
        if let Some(today) = self.last_date {
            self.store.prune_to_window(today);
        }
        let snapshot = self.store.clone();
        self.dirty = false;
        self.dirty_since = None;
        self.last_flush = Some(mono);
        Some(PendingScreenTimeFlush {
            storage_path: self.storage_path.clone(),
            today: self.last_date,
            store: snapshot,
        })
    }

    /// Marks the tracker dirty again after an off-lock background flush failed.
    pub fn note_flush_failed(&mut self, mono: Instant) {
        self.dirty = true;
        self.dirty_since = Some(mono);
    }

    /// Handles session lock / unlock (`WM_WTSSESSION_CHANGE`). Flushes on lock.
    pub fn set_locked(
        &mut self,
        locked: bool,
        mono: Instant,
        date: CivilDate,
        secs_since_midnight: u32,
        idle_ms: u64,
    ) {
        if self.suspension.locked == locked {
            return;
        }
        if locked {
            self.advance_to(mono, date, secs_since_midnight, idle_ms);
            self.suspension.locked = true;
            self.pending_idle.clear();
            self.last_mono = Some(mono);
            self.last_date = Some(date);
            let _ = self.flush_now(mono);
        } else {
            self.suspension.locked = false;
            self.paused_idle = false;
            self.pending_idle.clear();
            self.prev_idle_ms = 0;
            self.last_mono = Some(mono);
            self.last_date = Some(date);
            if self.store.prune_to_window(date) {
                self.mark_dirty(mono);
                self.bump_revision(date);
            }
        }
    }

    /// Handles display power transitions (`GUID_SESSION_DISPLAY_STATUS`). Flushes on off.
    pub fn set_display_off(
        &mut self,
        display_off: bool,
        mono: Instant,
        date: CivilDate,
        secs_since_midnight: u32,
        idle_ms: u64,
    ) {
        if self.suspension.display_off == display_off {
            return;
        }
        if display_off {
            self.advance_to(mono, date, secs_since_midnight, idle_ms);
            self.suspension.display_off = true;
            self.pending_idle.clear();
            self.last_mono = Some(mono);
            self.last_date = Some(date);
            let _ = self.flush_now(mono);
        } else {
            self.suspension.display_off = false;
            self.paused_idle = false;
            self.pending_idle.clear();
            self.prev_idle_ms = 0;
            self.last_mono = Some(mono);
            self.last_date = Some(date);
            if self.store.prune_to_window(date) {
                self.mark_dirty(mono);
                self.bump_revision(date);
            }
        }
    }

    /// Handles `PBT_APMSUSPEND`: commits active time, pauses, and flushes to disk.
    pub fn on_suspend(
        &mut self,
        mono: Instant,
        date: CivilDate,
        secs_since_midnight: u32,
        idle_ms: u64,
    ) {
        self.advance_to(mono, date, secs_since_midnight, idle_ms);
        self.suspension.suspended = true;
        self.pending_idle.clear();
        self.last_mono = Some(mono);
        self.last_date = Some(date);
        let _ = self.flush_now(mono);
    }

    /// Handles `PBT_APMRESUMESUSPEND` / `PBT_APMRESUMEAUTOMATIC`: re-anchors clock
    /// without counting suspended duration.
    pub fn on_resume(&mut self, mono: Instant, date: CivilDate) {
        self.suspension.suspended = false;
        self.paused_idle = false;
        self.pending_idle.clear();
        self.prev_idle_ms = 0;
        self.last_mono = Some(mono);
        self.last_date = Some(date);
        if self.store.prune_to_window(date) {
            self.mark_dirty(mono);
            self.bump_revision(date);
        }
    }

    /// Handles `WM_TIMECHANGE` (manual clock adjustment, NTP step, or DST transition).
    /// Monotonic elapsed seconds remain accurate; wall-clock anchor updates cleanly.
    pub fn on_clock_change(
        &mut self,
        mono: Instant,
        date: CivilDate,
        secs_since_midnight: u32,
        idle_ms: u64,
    ) {
        self.advance_to(mono, date, secs_since_midnight, idle_ms);
        self.last_mono = Some(mono);
        self.last_date = Some(date);
        if self.store.prune_to_window(date) {
            self.mark_dirty(mono);
            self.bump_revision(date);
        }
    }

    /// Persists pending changes to disk if dirty. No-op when clean.
    ///
    /// A "Clear history" issued by the Settings process bumps `reset_seq` on disk;
    /// when it is newer than ours the unflushed in-memory data predates the clear
    /// and is dropped instead of overwriting the cleared file.
    pub fn flush_now(&mut self, mono: Instant) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let _lock = opentaskbar_core::settings::lock_settings_write(&self.storage_path)?;
        if let Some(today) = self.last_date
            && self.sync_external_clear(mono, today)
        {
            return Ok(());
        }
        if let Some(today) = self.last_date {
            self.store.prune_to_window(today);
        }
        save_to(&self.storage_path, &self.store)?;
        self.dirty = false;
        self.dirty_since = None;
        self.last_flush = Some(mono);
        Ok(())
    }

    /// Checks whether another process (Settings) cleared history and resets
    /// in-memory data if `reset_seq` on disk advanced.
    pub fn sync_external_clear(&mut self, mono: Instant, today: CivilDate) -> bool {
        let Ok(disk) = load_from(&self.storage_path) else {
            return false;
        };
        if disk.reset_seq <= self.store.reset_seq {
            return false;
        }
        self.store = disk;
        self.store.prune_to_window(today);
        self.pending_idle.clear();
        self.frac_ms = 0;
        self.last_mono = Some(mono);
        self.last_date = Some(today);
        self.dirty = false;
        self.dirty_since = None;
        self.last_flush = Some(mono);
        self.bump_revision(today);
        true
    }

    fn mark_dirty(&mut self, mono: Instant) {
        if !self.dirty {
            self.dirty = true;
            self.dirty_since = Some(mono);
        }
    }

    fn advance_to(
        &mut self,
        mono: Instant,
        date: CivilDate,
        secs_since_midnight: u32,
        idle_ms: u64,
    ) {
        let prev_date = self.last_date.replace(date).unwrap_or(date);
        if prev_date != date {
            self.bump_revision(date);
        }
        let Some(prev_mono) = self.last_mono.replace(mono) else {
            self.prev_idle_ms = idle_ms;
            self.refresh_pill_fingerprint(date);
            if self.store.prune_to_window(date) {
                self.mark_dirty(mono);
                self.bump_revision(date);
            }
            return;
        };

        if self.suspension.locked || self.suspension.display_off || self.suspension.suspended {
            self.prev_idle_ms = idle_ms;
            if prev_date != date && self.store.prune_to_window(date) {
                self.mark_dirty(mono);
                self.bump_revision(date);
            }
            return;
        }

        if self.paused_idle {
            if idle_ms < IDLE_THRESHOLD_MS {
                // User returned from idle; resume counting from `mono` forward.
                self.paused_idle = false;
                self.pending_idle.clear();
                self.frac_ms = 0;
            }
            self.prev_idle_ms = idle_ms;
            if prev_date != date && self.store.prune_to_window(date) {
                self.mark_dirty(mono);
                self.bump_revision(date);
            }
            return;
        }

        let elapsed_ms = mono.saturating_duration_since(prev_mono).as_millis() as u64;
        // Input timestamps and Instant use different clocks. Allow for tick granularity.
        let input_resumed =
            idle_ms.saturating_add(32) < self.prev_idle_ms.saturating_add(elapsed_ms);
        if input_resumed {
            // New keyboard/mouse input confirmed any previously tentative non-idle span.
            self.pending_idle.clear();
        }

        if idle_ms >= IDLE_THRESHOLD_MS {
            // Crossed idle threshold: roll back any unconfirmed tail already credited
            // since the last input, and only credit active ms that preceded the idle start.
            let mut changed = false;

            for (day, key, seconds) in self.pending_idle.drain(..) {
                changed |= self.store.subtract_seconds(day, &key, seconds) > 0;
            }
            if self.active_app.is_some() {
                let active_ms = elapsed_ms.saturating_sub(idle_ms);
                if active_ms > 0 {
                    let secs = self.consume_whole_secs(active_ms);
                    if secs > 0 {
                        let end =
                            u64::from(secs_since_midnight).saturating_sub(idle_ms / 1000) as u32;
                        self.credit_span(prev_date, date, end, secs, false);
                        changed = true;
                    }
                }
            }
            self.paused_idle = true;
            self.frac_ms = 0;
            self.prev_idle_ms = idle_ms;
            if self.store.prune_to_window(date) {
                changed = true;
            }
            if changed {
                self.mark_dirty(mono);
                self.bump_revision(date);
            }
            return;
        }

        self.prev_idle_ms = idle_ms;
        let mut changed = false;
        if self.active_app.is_some() && elapsed_ms > 0 {
            let secs = self.consume_whole_secs(elapsed_ms);
            if secs > 0 {
                // If no input arrived during this step, remember these seconds as
                // tentative so a subsequent idle crossing can subtract the idle tail.

                let tail = (idle_ms / 1000).min(secs);
                let confirmed = secs - tail;
                let before_tail = u64::from(secs_since_midnight).saturating_sub(tail) as u32;
                self.credit_span(prev_date, date, before_tail, confirmed, false);
                self.credit_span(prev_date, date, secs_since_midnight, tail, true);
                changed = true;
            }
        }
        if prev_date != date && self.store.prune_to_window(date) {
            changed = true;
        }
        if changed {
            self.mark_dirty(mono);
            self.bump_revision(date);
        }
    }

    fn consume_whole_secs(&mut self, delta_ms: u64) -> u64 {
        let total = self.frac_ms.saturating_add(delta_ms);
        self.frac_ms = total % 1_000;
        total / 1_000
    }

    fn credit_span(
        &mut self,
        start_date: CivilDate,
        end_date: CivilDate,
        end_secs_since_midnight: u32,
        secs: u64,
        tentative: bool,
    ) {
        if secs == 0 {
            return;
        }
        let Some(app) = &self.active_app else {
            return;
        };
        let key = &app.exe_key;
        if !self.store.apps.contains_key(key) {
            self.store.apps.insert(
                key.clone(),
                StoredAppMeta {
                    p: app.exe_path.clone(),
                    n: app.display_name.clone(),
                    i: app.icon_spec.clone(),
                },
            );
        }
        let mut credit = |date, seconds| {
            if seconds == 0 {
                return;
            }
            self.store.add_seconds(date, key, seconds);
            if tentative {
                if let Some((last_date, last_key, amount)) = self.pending_idle.last_mut()
                    && *last_date == date
                    && last_key == key
                {
                    *amount += seconds;
                } else {
                    self.pending_idle.push((date, key.clone(), seconds));
                }
            }
        };
        // Split ordinary midnights. A larger wall-clock jump never creates extra time.
        let before = if start_date != end_date && end_date == start_date.next_day() {
            secs.saturating_sub(u64::from(end_secs_since_midnight))
        } else {
            0
        };
        credit(start_date, before);
        credit(end_date, secs - before);
    }

    fn bump_revision(&mut self, today: CivilDate) {
        self.revision = self.revision.wrapping_add(1).max(1);
        self.refresh_pill_fingerprint(today);
    }

    /// Minute-level bucket for the dock pill: `0` -> 0, `1..59` -> 1 (`< 1m`),
    /// `60+` -> `1 + secs / 60`.
    fn pill_minute_bucket(total_secs: u64) -> u64 {
        if total_secs == 0 {
            0
        } else if total_secs < 60 {
            1
        } else {
            1 + total_secs / 60
        }
    }

    fn refresh_pill_fingerprint(&mut self, today: CivilDate) {
        let bucket = Self::pill_minute_bucket(self.store.day_total_secs(today));
        // Allocation-free top-3 scan over borrowed keys; owned strings are only
        // cloned when the visible ranking actually changed.
        let mut top: [Option<(&str, u64)>; 3] = [None; 3];
        if let Some(day) = self.store.days.get(&today) {
            for (key, &secs) in day {
                if secs == 0 {
                    continue;
                }
                let candidate = (key.as_str(), secs);
                for slot in 0..3 {
                    let better =
                        top[slot].is_none_or(|(k, s)| secs > s || (secs == s && candidate.0 < k));
                    if better {
                        top[slot..].rotate_right(1);
                        top[slot] = Some(candidate);
                        break;
                    }
                }
            }
        }
        let same_ranking = self
            .cached_pill_top3
            .iter()
            .zip(top.iter())
            .all(|(cached, new)| new.map_or(cached.is_empty(), |(key, _)| cached == key));
        if self.cached_pill_date == Some(today) && self.cached_pill_bucket == bucket && same_ranking
        {
            return;
        }
        for (cached, new) in self.cached_pill_top3.iter_mut().zip(top.iter()) {
            cached.clear();
            if let Some((key, _)) = new {
                cached.push_str(key);
            }
        }
        self.cached_pill_date = Some(today);
        self.cached_pill_bucket = bucket;
        self.pill_revision = self.pill_revision.wrapping_add(1).max(1);
    }
}

impl Drop for ScreenTimeTracker {
    fn drop(&mut self) {
        if self.dirty {
            let _ = self.flush_now(Instant::now());
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/screen_time_tests.rs"]
mod tests;
