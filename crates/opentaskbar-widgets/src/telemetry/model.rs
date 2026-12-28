#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or)]
use crate::telemetry::*;
use opentaskbar_core::i18n::StrTranslationExt as _;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const SPARKLINE_CAPACITY: usize = 60;
pub const HTTP_USER_AGENT: &str = "OpenTaskbar/1.0";
pub const HTTPS_PORT: u16 = 443;
pub const HTTP_MAX_BODY_BYTES: usize = 1024 * 1024;
/// DNS / connect / send / receive budgets: short for weather, generous for AI full payloads.
pub const HTTP_TIMEOUTS_FAST: (i32, i32, i32, i32) = (4_000, 4_000, 5_000, 6_000);
pub const HTTP_TIMEOUTS_AI: (i32, i32, i32, i32) = (15_000, 15_000, 15_000, 15_000);

/// Submits `work` to the shared worker pool, keeping the caller's background
/// marking (fire-and-forget workers).
///
/// The per-job `name` is only used by callers that inject their own spawner in
/// tests: pooled threads share a fixed name, and the pool bounds how many run.
pub fn spawn_named(name: String, work: Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()> {
    let _ = name;
    worker_pool::submit(Box::new(opentaskbar_platform::connectivity::inherit(work)))
}

/// Seconds since the Unix epoch (0 if the system clock predates the epoch).
pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// Milliseconds since the Unix epoch (0 if the system clock predates the epoch).
pub fn unix_now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(u128::from(u64::MAX)) as u64
        })
}

/// Milliseconds since the Unix epoch as `i64` (saturates at `i64::MAX`).
pub fn unix_now_millis_i64() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Seconds since the Unix epoch as `i64` (saturates at `i64::MAX`).
pub fn unix_now_secs_i64() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Loads a JSON cache file bounded by `max_bytes` (metadata pre-check plus
/// content check) and parses it with the caller's parser/validator.
pub(crate) fn load_json_cache<T>(
    path: &std::path::Path,
    max_bytes: usize,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Option<T> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > max_bytes as u64 {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    if raw.len() > max_bytes {
        return None;
    }
    parse(&raw)
}

/// Serializes `value` and writes it atomically (see [`atomic_write_file`]).
pub(crate) fn store_json_cache<T: serde::Serialize>(path: &std::path::Path, value: &T) -> bool {
    let Ok(raw) = serde_json::to_string(value) else {
        return false;
    };
    atomic_write_file(path, raw.as_bytes())
}

/// Writes atomically: temp sibling, flush + sync, close, replace; the temp
/// sibling is removed after a failed replace.
pub(crate) fn atomic_write_file(path: &std::path::Path, bytes: &[u8]) -> bool {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        use std::io::Write;
        let _ = std::fs::remove_file(&tmp);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        opentaskbar_core::settings::replace_file_with_retry(&tmp, path)
    };
    if write().is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

/// Catalog caches whose load state lockstep with [`SymbolCatalogStatus`].
pub(crate) trait CatalogStatusState {
    fn catalog_status_mut(&mut self) -> &mut SymbolCatalogStatus;
}

/// Runs one catalog fetch on a named worker thread: `apply` stores a fetched value
/// (`true` = applied, leaving the status it set; `false` or no value marks `Failed`).
pub(crate) fn ensure_catalog_worker<S, V, F, A>(
    lock: &'static Mutex<S>,
    thread_name: &str,
    fetch: F,
    apply: A,
) where
    S: CatalogStatusState + Send + 'static,
    V: Send + 'static,
    F: FnOnce() -> Option<V> + Send + 'static,
    A: FnOnce(&'static Mutex<S>, V) -> bool + Send + 'static,
{
    if spawn_named(
        thread_name.to_owned(),
        Box::new(move || {
            let applied = fetch().is_some_and(|value| apply(lock, value));
            if !applied {
                let mut guard = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                *guard.catalog_status_mut() = SymbolCatalogStatus::Failed;
            }
        }),
    )
    .is_err()
    {
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard.catalog_status_mut() = SymbolCatalogStatus::Failed;
    }
}

/// Persisted symbol catalogs are reused for a day before the provider is queried again.
pub(crate) const CATALOG_CACHE_TTL: Duration = Duration::from_hours(24);

pub(crate) fn catalog_cache_path(name: &str) -> std::path::PathBuf {
    opentaskbar_core::paths::shared_app_data_dir()
        .join("rust-cache")
        .join(name)
}

/// Loads a persisted catalog when it is younger than [`CATALOG_CACHE_TTL`].
pub(crate) fn load_fresh_catalog<T: serde::de::DeserializeOwned>(
    path: &std::path::Path,
    max_bytes: usize,
) -> Option<T> {
    load_catalog_within(path, max_bytes, CATALOG_CACHE_TTL)
}

fn load_catalog_within<T: serde::de::DeserializeOwned>(
    path: &std::path::Path,
    max_bytes: usize,
    ttl: Duration,
) -> Option<T> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let age = SystemTime::now()
        .duration_since(modified)
        .unwrap_or_default();
    if age >= ttl {
        return None;
    }
    load_json_cache(path, max_bytes, |raw| serde_json::from_str(raw).ok())
}

/// Persists a catalog for the next process; failures are ignored like other caches.
pub(crate) fn store_catalog<T: serde::Serialize>(path: &std::path::Path, value: &T) {
    let _ = store_json_cache(path, value);
}

#[cfg(test)]
mod catalog_cache_tests {
    use super::{load_catalog_within, store_catalog};
    use std::time::Duration;

    #[test]
    fn catalogs_round_trip_and_expire_by_age() {
        let directory = std::env::temp_dir().join(format!(
            "opentaskbar-catalog-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        let path = directory.join("catalog.json");
        let codes = vec!["USD".to_owned(), "EUR".to_owned()];
        store_catalog(&path, &codes);
        assert_eq!(
            load_catalog_within::<Vec<String>>(&path, 1024, Duration::from_secs(60)),
            Some(codes.clone())
        );
        // No TTL left: the persisted catalog is treated as stale.
        assert_eq!(
            load_catalog_within::<Vec<String>>(&path, 1024, Duration::ZERO),
            None
        );
        // Oversized or foreign content is rejected.
        assert_eq!(
            load_catalog_within::<Vec<String>>(&path, 4, Duration::from_secs(60)),
            None
        );
        let _ = std::fs::remove_dir_all(directory);
    }
}
/// `LOCALE_IFIRSTDAYOFWEEK`: 0 = Monday .. 6 = Sunday.
pub const LOCALE_IFIRSTDAYOFWEEK: u32 = 0x0000_100C;
pub const LOCALE_USER_DEFAULT: u32 = 0x0400;

/// Native `TIME_ZONE_INFORMATION` (the `Win32_System_Time` feature is not enabled in this crate).
#[repr(C)]
pub struct WinTimeZoneInformation {
    pub(crate) bias: i32,
    pub(crate) standard_name: [u16; 32],
    pub(crate) standard_date: SYSTEMTIME,
    pub(crate) standard_bias: i32,
    pub(crate) daylight_name: [u16; 32],
    pub(crate) daylight_date: SYSTEMTIME,
    pub(crate) daylight_bias: i32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetTimeZoneInformation(info: *mut WinTimeZoneInformation) -> u32;
}

/// Standard/daylight display name for the current timezone (`TimeZoneInfo` parity).
pub fn timezone_display_name() -> String {
    let mut info: WinTimeZoneInformation = unsafe { std::mem::zeroed() };
    let id = unsafe { GetTimeZoneInformation(&mut info) };
    let name = if id == 2 {
        info.daylight_name
    } else {
        info.standard_name
    };
    let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    let value = String::from_utf16_lossy(&name[..len]).trim().to_owned();
    if value.is_empty() {
        loc::t(loc::Key::TimeZoneLocal).to_owned()
    } else {
        value
    }
}

/// Culture's first day of week, `0 = Sunday .. 6 = Saturday` (`FirstDayOfWeek`).
///
/// Queries Windows NLS for the **active OpenTaskbar locale** via `locale_info_native`
/// (never `LOCALE_USER_DEFAULT`) and caches the result per `locale_generation()` in a
/// single `AtomicU64` (`(gen << 8) | day`).
pub fn first_day_of_week() -> u32 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CACHE: AtomicU64 = AtomicU64::new(0);
    let locale_gen = u64::from(loc::locale_generation());
    let cached = CACHE.load(Ordering::Acquire);
    if cached != 0 && (cached >> 8) == locale_gen {
        return (cached & 0xFF) as u32;
    }
    let day =
        opentaskbar_core::l10n_format::locale_info_native(loc::language(), LOCALE_IFIRSTDAYOFWEEK)
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map_or(0, |raw| {
                // Win32 reports Monday = 0; .NET DayOfWeek reports Sunday = 0.
                (raw + 1) % 7
            });
    CACHE.store((locale_gen << 8) | u64::from(day), Ordering::Release);
    day
}

// PKEY_Device_FriendlyName = {a45c254e-df1c-4efd-8020-67d146a850e0}, pid 14

pub fn ft_to_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

/// Fixed-capacity ring buffer storing `[0.0, 1.0]` telemetry samples (matching `MetricRingBuffer`).
///
/// The samples live behind an `Arc<Mutex<_>>` so sampler clones handed to several dock
/// runtimes share one history instead of recording duplicate readings.
#[derive(Clone, Debug)]
pub struct MetricHistory {
    samples: Arc<Mutex<VecDeque<f32>>>,
}

impl Default for MetricHistory {
    fn default() -> Self {
        Self {
            samples: Arc::new(Mutex::new(VecDeque::with_capacity(SPARKLINE_CAPACITY))),
        }
    }
}

impl MetricHistory {
    pub fn push(&mut self, value: f32) {
        let mut samples = self
            .samples
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if samples.len() >= SPARKLINE_CAPACITY {
            samples.pop_front();
        }
        samples.push_back(value.clamp(0.0, 1.0));
    }

    /// Runs `f` on the samples under one short lock, without copying them:
    /// the ring is made contiguous in place (a no-op unless it wrapped).
    pub fn with_samples<R>(&self, f: impl FnOnce(&[f32]) -> R) -> R {
        let mut samples = self
            .samples
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        samples.make_contiguous();
        f(samples.as_slices().0)
    }

    pub fn as_vec(&self) -> Vec<f32> {
        self.with_samples(<[f32]>::to_vec)
    }

    pub fn clear(&mut self) {
        self.samples
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

/// Raw CPU counters and the last published reading. Shared by every clone of one
/// [`SystemStatsSampler`] so two docks never sample (or push history) twice.
#[derive(Default)]
struct StatsSampleCore {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    last: Option<(Instant, u32, u32)>,
    /// Last GPU history point, so a second dock does not record the same reading twice.
    last_gpu: Option<(Instant, f32)>,
}

/// Raw CPU counters of one read, taken before the shared lock is acquired.
#[derive(Clone, Copy, Default)]
struct CpuTimes {
    idle: u64,
    kernel: u64,
    user: u64,
}

/// `GetSystemTimes` without touching the sampler state.
fn read_cpu_times() -> Option<CpuTimes> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut idle, mut kernel, mut user) = (zero, zero, zero);
    (unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0).then(|| CpuTimes {
        idle: ft_to_u64(idle),
        kernel: ft_to_u64(kernel),
        user: ft_to_u64(user),
    })
}

impl StatsSampleCore {
    /// Busy percentage since the previous reading, updating the baseline.
    fn cpu_percent(&mut self, times: CpuTimes) -> u32 {
        let pct = if self.prev_kernel != 0 || self.prev_user != 0 {
            let total = times
                .kernel
                .saturating_sub(self.prev_kernel)
                .saturating_add(times.user.saturating_sub(self.prev_user));
            if total > 0 {
                let busy = total.saturating_sub(times.idle.saturating_sub(self.prev_idle));
                ((busy.saturating_mul(100)) / total).min(100) as u32
            } else {
                0
            }
        } else {
            0
        };
        (self.prev_idle, self.prev_kernel, self.prev_user) = (times.idle, times.kernel, times.user);
        pct
    }
}

/// Minimum spacing between two real CPU samples; clones read the last value in between.
/// One second matches the widget poll cadence, so two docks ticking with a phase
/// offset still record at most one history point per second.
const STATS_SAMPLE_MIN_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct SystemStatsSampler {
    core: Arc<Mutex<StatsSampleCore>>,
    pub cpu_history: MetricHistory,
    pub ram_history: MetricHistory,
    /// Real GPU utilisation history (60 samples), matching `SystemStatsWidget.gpuSparkline`.
    pub gpu_history: MetricHistory,
}

impl Clone for SystemStatsSampler {
    fn clone(&self) -> Self {
        Self {
            core: Arc::clone(&self.core),
            cpu_history: self.cpu_history.clone(),
            ram_history: self.ram_history.clone(),
            gpu_history: self.gpu_history.clone(),
        }
    }
}

impl SystemStatsSampler {
    /// The last published reading, under one short lock.
    fn last_reading(&self) -> Option<(Instant, u32, u32)> {
        self.core
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last
    }

    pub fn sample(&mut self) -> (u32, u32) {
        let now = Instant::now();
        // A clone that ticked within the interval reuses the reading.
        if let Some((at, cpu, ram)) = self.last_reading()
            && now.duration_since(at) < STATS_SAMPLE_MIN_INTERVAL
        {
            return (cpu, ram);
        }
        // Read the Win32 counters before taking the lock the clones share.
        let cpu_times = read_cpu_times();
        let ram = sample_ram_info().0;
        let mut core = self
            .core
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Another dock may have sampled while the counters were read.
        if let Some((at, cpu, ram)) = core.last
            && now.duration_since(at) < STATS_SAMPLE_MIN_INTERVAL
        {
            return (cpu, ram);
        }
        let cpu = cpu_times.map_or(0, |times| core.cpu_percent(times));
        core.last = Some((now, cpu, ram));
        drop(core);
        self.cpu_history.push(cpu as f32 / 100.0);
        self.ram_history.push(ram as f32 / 100.0);
        (cpu, ram)
    }

    /// Records one GPU utilisation history point unless a dock already recorded
    /// the same reading within the last second (the GPU probe itself is cached
    /// process-wide, so both docks see the same value).
    pub fn push_gpu_history(&mut self, value: f32) {
        let mut core = self
            .core
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        if let Some((at, last)) = core.last_gpu
            && now.duration_since(at) < Duration::from_secs(1)
            && (last - value).abs() < f32::EPSILON
        {
            return;
        }
        core.last_gpu = Some((now, value));
        drop(core);
        self.gpu_history.push(value);
    }

    /// Drops every history sample and the CPU baseline (widget disabled).
    pub fn reset(&mut self) {
        *self
            .core
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = StatsSampleCore::default();
        self.cpu_history.clear();
        self.ram_history.clear();
        self.gpu_history.clear();
    }
}

pub fn sample_ram_info() -> (u32, f32, f32) {
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
        let total = mem.ullTotalPhys as f64 / 1_073_741_824.0;
        let used = (total - mem.ullAvailPhys as f64 / 1_073_741_824.0).max(0.0);
        (mem.dwMemoryLoad.min(100), used as f32, total as f32)
    } else {
        (0, 0.0, 0.0)
    }
}

/// One aggregated top process entry (retains executable path so the flyout can draw its real icon).
#[derive(Clone, Debug)]
pub struct TopProcess {
    pub name: String,
    pub exe_path: Option<String>,
    pub bytes: u64,
    /// Total kernel + user CPU time of every merged process, in 100 ns units.
    pub cpu_time: u64,
    /// GPU utilization percent summed over the merged processes and capped at
    /// 100; `None` when GPU sampling was unavailable for this sweep.
    pub gpu_percent: Option<f32>,
}

/// Processes ranked by CPU share between two [`sample_processes`] snapshots:
/// `(index into current, percent of total machine CPU)`, busiest first.
///
/// Times are cumulative per name, so a name absent from `previous` (newly
/// started) and a name whose total fell (a helper exited) are skipped instead
/// of reporting a bogus spike. `elapsed` is wall time in 100 ns units.
pub fn rank_processes_by_cpu<S: std::hash::BuildHasher>(
    previous: &HashMap<String, u64, S>,
    current: &[TopProcess],
    elapsed: u64,
    logical_cpus: u32,
    limit: usize,
) -> Vec<(usize, f32)> {
    let capacity = elapsed as f64 * f64::from(logical_cpus.max(1));
    if capacity <= 0.0 {
        return Vec::new();
    }
    let mut ranked: Vec<(usize, f32)> = current
        .iter()
        .enumerate()
        .filter_map(|(index, process)| {
            let before = *previous.get(&process.name)?;
            let used = process.cpu_time.checked_sub(before)?;
            let percent = (used as f64 / capacity * 100.0).clamp(0.0, 100.0) as f32;
            (percent > 0.0).then_some((index, percent))
        })
        .collect();
    // Both the table and the compact card break ties by display name.
    ranked.sort_unstable_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| current[a.0].name.cmp(&current[b.0].name))
    });
    ranked.truncate(limit);
    ranked
}

/// Display name of a process image: its file name without the `.exe` extension.
fn process_name_slice(path: &str) -> &str {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .trim_end_matches(".exe")
        .trim_end_matches(".EXE")
}

pub fn process_name_from_path(path: &str) -> String {
    process_name_slice(path).to_owned()
}

/// Full image path of process `pid`, when this user may query it.
pub fn process_image_path(pid: u32) -> Option<String> {
    let mut path = [0u16; 260];
    let mut len = path.len() as u32;
    // SAFETY: the handle, if any, is closed before returning; `path` holds `len` units.
    let queried = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let queried = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &raw mut len) != 0;
        CloseHandle(process);
        queried
    };
    (queried && len > 0).then(|| String::from_utf16_lossy(&path[..len as usize]))
}

/// The application process `pid` belongs to for per-application network
/// traffic. The kernel and processes this user cannot query count as System.
pub fn identify_traffic_process(pid: u32) -> AppIdentity {
    match process_image_path(pid).filter(|_| pid > 4) {
        Some(path) => AppIdentity {
            name: process_name_from_path(&path),
            exe_path: Some(path),
        },
        None => AppIdentity {
            name: loc::t(loc::Key::NetworkSystemTraffic).to_owned(),
            exe_path: None,
        },
    }
}

/// Every queryable real process, merged by executable name, with its memory and
/// cumulative CPU time.
pub fn sample_processes() -> Vec<TopProcess> {
    sample_processes_with_gpu(None::<&HashMap<u32, f32>>)
}

/// [`sample_processes`] with per-process GPU utilization: `gpu` maps process
/// IDs to percent, as returned by [`crate::telemetry::sample_gpu_per_process`]. Names that own
/// several processes sum their shares (capped at 100); a process missing from
/// the map counts as zero while the map itself exists, and every entry stays
/// `None` when GPU sampling failed entirely.
pub fn sample_processes_with_gpu<S: std::hash::BuildHasher>(
    gpu: Option<&HashMap<u32, f32, S>>,
) -> Vec<TopProcess> {
    let mut pids = [0u32; 1024];
    let mut needed = 0u32;
    if unsafe {
        EnumProcesses(
            pids.as_mut_ptr(),
            (pids.len() * size_of::<u32>()) as u32,
            &mut needed,
        )
    } == 0
    {
        return Vec::new();
    }
    let count = (needed as usize / size_of::<u32>()).min(pids.len());
    // Merge helpers as we enumerate them so duplicate paths are dropped immediately.
    let mut merged: HashMap<String, (Option<String>, u64, u64, Option<f32>)> = HashMap::new();
    let mut path_buf = [0u16; 260];
    let filetime = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    for &pid in &pids[..count] {
        if pid <= 4 {
            continue;
        }
        let gpu_percent = gpu.map(|gpu| gpu.get(&pid).copied().unwrap_or(0.0));
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid);
            if h.is_null() {
                continue;
            }
            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let got_mem = GetProcessMemoryInfo(h, &mut pmc, pmc.cb) != 0;
            if !got_mem {
                let _ = CloseHandle(h);
                continue;
            }
            let mut len = path_buf.len() as u32;
            let got_name =
                QueryFullProcessImageNameW(h, 0, path_buf.as_mut_ptr(), &mut len) != 0 && len > 0;
            if !got_name {
                let _ = CloseHandle(h);
                continue;
            }
            let zero = FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            };
            let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
            let cpu_time =
                if GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) != 0 {
                    filetime(kernel).saturating_add(filetime(user))
                } else {
                    0
                };
            let _ = CloseHandle(h);
            let full = String::from_utf16_lossy(&path_buf[..len as usize]);
            let name = process_name_slice(&full);
            if !name.is_empty() {
                let entry = if let Some(existing) = merged.get_mut(name) {
                    existing
                } else {
                    merged.entry(name.to_owned()).or_insert((None, 0, 0, None))
                };
                if entry.0.is_none() && !full.is_empty() {
                    entry.0 = Some(full);
                }
                entry.1 += pmc.WorkingSetSize as u64;
                entry.2 = entry.2.saturating_add(cpu_time);
                entry.3 = match (entry.3, gpu_percent) {
                    (Some(total), Some(share)) => Some((total + share).min(100.0)),
                    (total, share) => total.or(share),
                };
            }
        }
    }
    merged
        .into_iter()
        .map(
            |(name, (exe_path, bytes, cpu_time, gpu_percent))| TopProcess {
                name,
                exe_path,
                bytes,
                cpu_time,
                gpu_percent,
            },
        )
        .collect()
}

// --- GPU Usage & Temperature (PDH + optional NVIDIA NVML) ---

#[derive(Clone, Debug)]
pub struct LocalClockInfo {
    pub time_hm: String,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub short_date: String,
    pub weekday_short: String,
    pub full_date: String,
    pub tz_label: String,
    /// Standard/daylight timezone display name from `GetTimeZoneInformation`.
    pub tz_name: String,
    /// Culture first day of week (`0 = Sunday`).
    pub first_day_of_week: u32,
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

pub fn month_key(month: u32) -> &'static str {
    match month {
        1 => "MonthJanuary",
        2 => "MonthFebruary",
        3 => "MonthMarch",
        4 => "MonthApril",
        5 => "MonthMay",
        6 => "MonthJune",
        7 => "MonthJuly",
        8 => "MonthAugust",
        9 => "MonthSeptember",
        10 => "MonthOctober",
        11 => "MonthNovember",
        _ => "MonthDecember",
    }
}

/// Localized full month name (1-based).
pub fn month_name(month: u32) -> String {
    loc::t(month_key(month)).to_owned()
}

/// Localized month and day, optionally using an abbreviated month name.
pub fn format_month_day(culture: &str, month: u32, day: u32, short_month: bool) -> String {
    let month = loc::t(month_key(month).locale(culture));
    let month_owned;
    let month = if short_month {
        month_owned = short_name(month.to_owned());
        month_owned.as_str()
    } else {
        month
    };
    loc::t(
        loc::Key::CalendarMonthDayFormat
            .locale(culture)
            .args(&[&day.to_string(), month]),
    )
}

pub fn format_month_year(culture: &str, year: i32, month: u32) -> String {
    loc::t(
        loc::Key::CalendarMonthYearFormat
            .locale(culture)
            .args(&[loc::t(month_key(month).locale(culture)), &year.to_string()]),
    )
}

pub fn format_long_date(culture: &str, year: i32, month: u32, day: u32) -> String {
    loc::t(loc::Key::CalendarLongDateFormat.locale(culture).args(&[
        &day.to_string(),
        loc::t(month_key(month).locale(culture)),
        &year.to_string(),
    ]))
}

pub fn format_full_date(culture: &str, year: i32, month: u32, day: u32, weekday: &str) -> String {
    let date = format_long_date(culture, year, month, day);
    loc::t(
        loc::Key::CalendarFullDateFormat
            .locale(culture)
            .args(&[weekday, &date]),
    )
}

pub fn format_short_date_with_weekday(culture: &str, date: &str, weekday: &str) -> String {
    loc::t(
        loc::Key::ClockDayAndShortDateFormat
            .locale(culture)
            .args(&[weekday, date]),
    )
}

/// Localized month/day and short weekday. `zh-TW` adds 星期 to the short form; `zh-CN` omits it.
pub fn format_month_day_weekday(culture: &str, month: u32, day: u32, weekday: &str) -> String {
    loc::t(loc::Key::ClockMonthDayWeekdayFormat.locale(culture).args(&[
        &month.to_string(),
        &day.to_string(),
        weekday,
    ]))
}

/// Localized weekday name. `index` is 0 = Sunday .. 6 = Saturday (Win32 convention).
pub fn weekday_name(index: u32) -> String {
    match index {
        0 => loc::t(loc::Key::WeekdaySunday),
        1 => loc::t(loc::Key::WeekdayMonday),
        2 => loc::t(loc::Key::WeekdayTuesday),
        3 => loc::t(loc::Key::WeekdayWednesday),
        4 => loc::t(loc::Key::WeekdayThursday),
        5 => loc::t(loc::Key::WeekdayFriday),
        _ => loc::t(loc::Key::WeekdaySaturday),
    }
    .to_owned()
}

pub fn short_name(full: String) -> String {
    if opentaskbar_core::text::grapheme_count(&full) <= 3 {
        full
    } else {
        opentaskbar_core::text::truncate_graphemes(&full, 3).to_owned()
    }
}

/// Locale-aware short weekday label (`0 = Sunday .. 6 = Saturday`).
/// Avoids Turkish 3-char collisions (`Pazar`/`Pazartesi` -> `Paz`/`Pzt`, `Cuma`/`Cumartesi` -> `Cum`/`Cmt`).
pub fn weekday_short_name(index: u32) -> String {
    loc::weekday_short(loc::language(), index)
}

/// Returns `(year, month, day)` -> days in that Gregorian month.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Sakamoto's algorithm: returns `0 = Sunday .. 6 = Saturday` for any Gregorian date.
pub fn weekday_of(year: i32, month: u32, day: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let m = (month as usize).clamp(1, 12) - 1;
    ((y + y / 4 - y / 100 + y / 400 + T[m] + day as i32).rem_euclid(7)) as u32
}

/// Leading blank cells before day 1 in a calendar laid out from the culture's
/// first day of week. Both arguments use the .NET `DayOfWeek` convention
/// (`0 = Sunday .. 6 = Saturday`) returned by [`first_day_of_week`] and
/// [`weekday_of`]. This is the formula the flyout uses for its grid; sharing it
/// keeps click hit-testing aligned with the painted cells.
pub fn calendar_leading_blanks(first_day_of_week: u32, weekday_of_first: u32) -> u32 {
    (weekday_of_first + 7 - first_day_of_week % 7) % 7
}

/// Shared calendar month geometry: leading blanks, month length, and painted
/// week rows (5 or 6) for a month laid out from the culture's first weekday.
/// Painters enumerate cells through [`CalendarGridInfo::cell_date`] and hit
/// tests invert through [`CalendarGridInfo::day_at`], so both stay aligned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarGridInfo {
    pub leading_blanks: u32,
    pub days_in_month: u32,
    pub week_rows: u32,
}

impl CalendarGridInfo {
    #[must_use]
    pub fn new(year: i32, month: u32, first_day_of_week: u32) -> Self {
        let leading_blanks = calendar_leading_blanks(first_day_of_week, weekday_of(year, month, 1));
        let days_in_month = days_in_month(year, month);
        let week_rows = (leading_blanks + days_in_month).div_ceil(7).clamp(5, 6);
        Self {
            leading_blanks,
            days_in_month,
            week_rows,
        }
    }

    /// Date painted in `cell` (`0..42`, row-major): adjacent-month days wrap
    /// into the previous/next month. The flag marks in-month cells.
    #[must_use]
    pub fn cell_date(&self, year: i32, month: u32, cell: i32) -> ((i32, u32, u32), bool) {
        let d_idx = cell - self.leading_blanks as i32 + 1;
        if d_idx < 1 {
            let (prev_y, prev_m) = if month == 1 {
                (year - 1, 12)
            } else {
                (year, month - 1)
            };
            let prev_days = days_in_month(prev_y, prev_m) as i32;
            ((prev_y, prev_m, (prev_days + d_idx) as u32), false)
        } else if d_idx > self.days_in_month as i32 {
            let (next_y, next_m) = if month == 12 {
                (year + 1, 1)
            } else {
                (year, month + 1)
            };
            (
                (next_y, next_m, (d_idx - self.days_in_month as i32) as u32),
                false,
            )
        } else {
            ((year, month, d_idx as u32), true)
        }
    }

    /// In-month day at (`row`, `col`), or `None` for blank/out-of-month cells.
    #[must_use]
    pub fn day_at(&self, row: i32, col: i32) -> Option<u32> {
        let d_idx = row * 7 + col - self.leading_blanks as i32 + 1;
        (d_idx >= 1 && d_idx <= self.days_in_month as i32).then_some(d_idx as u32)
    }
}

pub fn local_minutes_of_day() -> u32 {
    local_seconds_of_day() / 60
}

pub fn local_seconds_of_day() -> u32 {
    let mut time = SYSTEMTIME::default();
    // SAFETY: GetLocalTime initializes the writable SYSTEMTIME on the stack.
    unsafe { GetLocalTime(&mut time) };
    (u32::from(time.wHour) * 60 + u32::from(time.wMinute)) * 60 + u32::from(time.wSecond)
}

/// Pure wall-clock formatting from an explicit Unix UTC timestamp and local
/// offset (minutes east of UTC), performing no OS clock or timezone syscalls.
#[must_use]
pub fn local_clock_info_at(
    utc_unix_secs: i64,
    local_offset_mins: i32,
    first_day_of_week: u32,
) -> LocalClockInfo {
    let local_secs = utc_unix_secs.saturating_add(i64::from(local_offset_mins) * 60);
    let local_days = local_secs.div_euclid(86_400);
    let secs_of_day = local_secs.rem_euclid(86_400) as u32;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    let (y64, m64, d64) = opentaskbar_core::civil_from_days(local_days);
    let year = y64 as i32;
    let month = m64 as u32;
    let day = d64 as u32;
    let dow = (local_days + 4).rem_euclid(7) as u32;
    let dow_s = weekday_short_name(dow);
    let dow_f = weekday_name(dow);
    let culture = loc::language();
    let sign = if local_offset_mins < 0 { "-" } else { "+" };
    let abs_m = local_offset_mins.abs();
    let tz_label = if abs_m % 60 == 0 {
        format!("UTC{sign}{}", abs_m / 60)
    } else {
        format!("UTC{sign}{}:{:02}", abs_m / 60, abs_m % 60)
    };
    LocalClockInfo {
        time_hm: format!("{hour:02}:{minute:02}"),
        hour,
        minute,
        second,
        short_date: format_month_day(culture, month, day, true),
        weekday_short: dow_s,
        full_date: format_full_date(culture, year, month, day, &dow_f),
        tz_label: tz_label.clone(),
        tz_name: tz_label,
        first_day_of_week: first_day_of_week % 7,
        year,
        month,
        day,
    }
}

pub fn local_clock_info() -> LocalClockInfo {
    let mut lt: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut ut: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        GetLocalTime(&mut lt);
        GetSystemTime(&mut ut);
    }
    let dow_s = weekday_short_name(u32::from(lt.wDayOfWeek));
    let dow_f = weekday_name(u32::from(lt.wDayOfWeek));
    let culture = loc::language();
    let year = i32::from(lt.wYear);
    let month = u32::from(lt.wMonth);
    let day = u32::from(lt.wDay);

    // Derive UTC offset directly from `GetLocalTime` vs `GetSystemTime`.
    let l_mins = i32::from(lt.wHour) * 60 + i32::from(lt.wMinute);
    let u_mins = i32::from(ut.wHour) * 60 + i32::from(ut.wMinute);
    let mut diff = l_mins - u_mins;
    if diff > 720 {
        diff -= 1440;
    } else if diff < -720 {
        diff += 1440;
    }
    let sign = if diff < 0 { "-" } else { "+" };
    let abs_m = diff.abs();
    let tz_label = if abs_m % 60 == 0 {
        format!("UTC{sign}{}", abs_m / 60)
    } else {
        format!("UTC{sign}{}:{:02}", abs_m / 60, abs_m % 60)
    };

    LocalClockInfo {
        time_hm: format!("{:02}:{:02}", lt.wHour, lt.wMinute),
        hour: u32::from(lt.wHour),
        minute: u32::from(lt.wMinute),
        second: u32::from(lt.wSecond),
        short_date: format_month_day(culture, month, day, true),
        weekday_short: dow_s,
        full_date: format_full_date(culture, year, month, day, &dow_f),
        tz_label,
        tz_name: timezone_display_name(),
        first_day_of_week: first_day_of_week(),
        year,
        month,
        day,
    }
}

/// Applies `Clock24Hour`, `ClockShowSeconds`, `DateStyle` and `DateFormat`
/// to the dock chip text. Returns `(time, date)`.
pub fn format_clock(info: &LocalClockInfo, settings: &DockSettings) -> (String, String) {
    let time = if settings.clock_24_hour {
        if settings.clock_show_seconds {
            format!("{:02}:{:02}:{:02}", info.hour, info.minute, info.second)
        } else {
            info.time_hm.clone()
        }
    } else {
        let hour_12 = match info.hour % 12 {
            0 => 12,
            value => value,
        };
        let suffix = if info.hour < 12 {
            loc::t(loc::Key::ClockAm)
        } else {
            loc::t(loc::Key::ClockPm)
        };
        if settings.clock_show_seconds {
            format!("{hour_12}:{:02}:{:02} {suffix}", info.minute, info.second)
        } else {
            format!("{hour_12}:{:02} {suffix}", info.minute)
        }
    };
    let date = match settings.date_style {
        ClockDateStyle::Hidden => String::new(),
        ClockDateStyle::ShortDateOnly => info.short_date.clone(),
        ClockDateStyle::DayAndShortDate | ClockDateStyle::Unknown => {
            format_short_date_with_weekday(loc::language(), &info.short_date, &info.weekday_short)
        }
        ClockDateStyle::NumericDate => {
            format_date_parts(info.year, info.month, info.day, settings.date_format)
        }
        ClockDateStyle::MonthDayWeekday => {
            format_month_day_weekday(loc::language(), info.month, info.day, &info.weekday_short)
        }
    };
    (time, date)
}

pub fn format_date_parts(year: i32, month: u32, day: u32, format: ClockDateFormat) -> String {
    match format {
        ClockDateFormat::DdMmYyyy => format!("{day:02}/{month:02}/{year:04}"),
        ClockDateFormat::DdMmYy => format!("{day:02}/{month:02}/{:02}", year % 100),
        ClockDateFormat::MmDdYyyy => format!("{month:02}/{day:02}/{year:04}"),
        ClockDateFormat::YyyyMmDd => format!("{year:04}-{month:02}-{day:02}"),
        ClockDateFormat::DdMmYyyyDots => format!("{day:02}.{month:02}.{year:04}"),
        ClockDateFormat::System | ClockDateFormat::Unknown => {
            let lang = loc::language();
            let native = (1..=i32::from(u16::MAX))
                .contains(&year)
                .then(|| {
                    opentaskbar_core::l10n_format::format_date_native(
                        lang,
                        year as u16,
                        month as u16,
                        day as u16,
                        false,
                    )
                })
                .flatten();
            native.unwrap_or_else(|| {
                opentaskbar_core::l10n_format::format_date_numeric(lang, year, month, day)
            })
        }
    }
}

/// Formatted uptime keyed by whole uptime minutes: the days/hours/minutes string only
/// changes at minute boundaries, so 1 Hz callers reuse the cached allocation instead of
/// re-running `loc::t_fmt` (3+ fresh `String`s) every second.
static UPTIME_STRING_CACHE: Mutex<Option<(u64, String)>> = Mutex::new(None);

pub fn system_uptime_string() -> String {
    let mut out = String::new();
    update_system_uptime_string(&mut out);
    out
}

/// Updates `out` in place from the minute-granularity uptime cache, returning
/// `true` only when `out` changed. Avoids a `String` allocation on 59 of 60
/// one-second Stats polls.
pub fn update_system_uptime_string(out: &mut String) -> bool {
    let uptime_minutes = unsafe { GetTickCount64() } / 60_000;
    let mut cache = UPTIME_STRING_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((cached_minutes, cached)) = cache.as_ref()
        && *cached_minutes == uptime_minutes
    {
        if out.as_str() == cached.as_str() {
            return false;
        }
        out.clone_from(cached);
        return true;
    }
    let formatted = format_system_uptime(uptime_minutes);
    let changed = out.as_str() != formatted.as_str();
    if changed {
        out.clone_from(&formatted);
    }
    *cache = Some((uptime_minutes, formatted));
    changed
}

/// `d`/`h`/`m` labels for whole uptime minutes (`secs / 60`); mathematically identical to
/// deriving them from raw seconds because each component is constant within a minute.
pub(crate) fn format_system_uptime(uptime_minutes: u64) -> String {
    let (d, h, m) = (
        uptime_minutes / 1440,
        (uptime_minutes % 1440) / 60,
        uptime_minutes % 60,
    );
    if d > 0 {
        loc::t(loc::Key::StatsUptimeDaysFormat.args(&[
            &d.to_string(),
            &h.to_string(),
            &m.to_string(),
        ]))
    } else if h > 0 {
        loc::t(loc::Key::StatsUptimeHoursFormat.args(&[&h.to_string(), &m.to_string()]))
    } else {
        loc::t(loc::Key::StatsUptimeMinutesFormat.args(&[&m.to_string()]))
    }
}

pub static RECYCLE_BIN_FULL: AtomicBool = AtomicBool::new(false);
pub static RECYCLE_BIN_QUERYING: AtomicBool = AtomicBool::new(false);
/// `GetTickCount64()` ms of the last completed bin query; `0` = never queried.
static RECYCLE_BIN_LAST_QUERY_MS: AtomicU64 = AtomicU64::new(0);
/// Cached bin state is reused for this long. Hover-driven `refresh_widgets` calls hit this
/// up to 8 Hz; without the TTL every call spawned a fresh `opentaskbar-bin-query` thread.
const RECYCLE_BIN_QUERY_TTL_MS: u64 = 5_000;

/// Pure TTL gate (unit-tested): `true` when no usable cached answer exists or it is older
/// than [`RECYCLE_BIN_QUERY_TTL_MS`], i.e. a fresh `SHQueryRecycleBinW` is due.
pub(crate) fn recycle_bin_query_due(last_query_ms: u64, now_ms: u64) -> bool {
    last_query_ms == 0 || now_ms.saturating_sub(last_query_ms) >= RECYCLE_BIN_QUERY_TTL_MS
}

fn query_recycle_bin_os() -> (bool, u64) {
    let mut info: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHQUERYRBINFO>() as u32;
    let full =
        unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) == 0 && info.i64NumItems > 0 };
    let completed_ms = unsafe { GetTickCount64() }.max(1);
    (full, completed_ms)
}

pub(crate) fn complete_recycle_bin_query(
    full_flag: &AtomicBool,
    querying: &AtomicBool,
    last_query_ms: &AtomicU64,
    full: bool,
    completed_ms: u64,
) {
    full_flag.store(full, Ordering::Release);
    last_query_ms.store(completed_ms.max(1), Ordering::Release);
    querying.store(false, Ordering::Release);
}

/// Non-blocking Recycle Bin check: returns cached state immediately and refreshes on a
/// background thread so slow/sleeping drives never stall dock startup or UI frames.
/// A completed query is cached for [`RECYCLE_BIN_QUERY_TTL_MS`]; within the TTL the cached
/// bool is returned without spawning any thread.
pub fn is_recycle_bin_non_empty() -> bool {
    let now_ms = unsafe { GetTickCount64() };
    is_recycle_bin_non_empty_with(
        now_ms,
        &RECYCLE_BIN_FULL,
        &RECYCLE_BIN_QUERYING,
        &RECYCLE_BIN_LAST_QUERY_MS,
        query_recycle_bin_os,
        spawn_named,
    )
}

pub(crate) fn is_recycle_bin_non_empty_with<Q, S>(
    now_ms: u64,
    full_flag: &'static AtomicBool,
    querying: &'static AtomicBool,
    last_query_ms: &'static AtomicU64,
    query_os: Q,
    spawn: S,
) -> bool
where
    Q: FnOnce() -> (bool, u64) + Send + 'static,
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    if !recycle_bin_query_due(last_query_ms.load(Ordering::Acquire), now_ms) {
        return full_flag.load(Ordering::Acquire);
    }
    if !querying.swap(true, Ordering::AcqRel) {
        // Re-check TTL after acquiring the in-flight gate so a concurrent caller that
        // observed an older `last_query_ms` before another worker finished does not
        // spawn a redundant background query.
        if !recycle_bin_query_due(last_query_ms.load(Ordering::Acquire), now_ms) {
            querying.store(false, Ordering::Release);
            return full_flag.load(Ordering::Acquire);
        }
        let spawned = spawn(
            "opentaskbar-bin-query".into(),
            Box::new(move || {
                let (full, completed_ms) = query_os();
                complete_recycle_bin_query(full_flag, querying, last_query_ms, full, completed_ms);
            }),
        )
        .is_ok();
        if !spawned {
            // Stamp the TTL before clearing `querying` so hover-driven ticks wait for
            // `RECYCLE_BIN_QUERY_TTL_MS` instead of retrying spawn on every frame.
            last_query_ms.store(now_ms.max(1), Ordering::Release);
            querying.store(false, Ordering::Release);
        }
    }
    full_flag.load(Ordering::Acquire)
}

/// One menu click permanently clears the bins of every drive, so the shell's own
/// confirmation stays enabled here. Only callers that already asked may suppress it.
pub(crate) const EMPTY_BIN_MENU_FLAGS: u32 = SHERB_NOPROGRESSUI | SHERB_NOSOUND;

pub fn empty_recycle_bin(owner_hwnd: usize, refresh_message: u32) {
    let _ = std::thread::Builder::new()
        .name("opentaskbar-empty-bin".into())
        .spawn(move || unsafe {
            let result =
                SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), EMPTY_BIN_MENU_FLAGS);
            if result == 0 {
                RECYCLE_BIN_FULL.store(false, Ordering::Release);
            }
            RECYCLE_BIN_LAST_QUERY_MS.store(0, Ordering::Release);
            // The owner may have been destroyed; PostMessageW then fails harmlessly.
            PostMessageW(owner_hwnd as _, refresh_message, 0, 0);
        });
}

// --- Core Audio (Output & Microphone Input) ---

#[derive(Clone, Copy, Debug)]
pub struct BatteryInfo {
    pub has_battery: bool,
    pub percent: u32,
    pub on_ac: bool,
    pub charging: bool,
    /// None when the system cannot report a valid saver flag.
    pub saver_enabled: Option<bool>,
    pub life_secs: Option<u32>,
}

/// Pure decision behind [`sample_battery`]. A battery exists when the system
/// reports one (flag bit 128 clear), even when the firmware leaves the charge
/// unknown (`BatteryLifePercent == 255`); rejecting that case used to hide the
/// Battery widget on laptops whose firmware does not report a level. The
/// percent only carries through for a real 0-100 reading, so an unknown charge
/// never renders as `255%`.
fn battery_presence(battery_flag: u8, life_percent: u8) -> (bool, u32) {
    let present = (battery_flag & 128) == 0;
    let known = life_percent <= 100;
    let has_battery = present && (known || life_percent == 255);
    let percent = if !has_battery {
        100
    } else if known {
        u32::from(life_percent)
    } else {
        0
    };
    (has_battery, percent)
}

pub fn sample_battery() -> BatteryInfo {
    let mut st: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut st) } == 0 {
        return BatteryInfo {
            has_battery: false,
            percent: 100,
            on_ac: true,
            charging: false,
            saver_enabled: None,
            life_secs: None,
        };
    }
    let (has_battery, percent) = battery_presence(st.BatteryFlag, st.BatteryLifePercent);
    BatteryInfo {
        has_battery,
        percent,
        on_ac: st.ACLineStatus == 1,
        charging: (st.BatteryFlag & 8) != 0,
        saver_enabled: match st.SystemStatusFlag {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        life_secs: (st.BatteryLifeTime != u32::MAX).then_some(st.BatteryLifeTime),
    }
}

#[derive(Clone, Debug)]
pub struct DriveSpace {
    pub letter: char,
    pub free_gb: f64,
    pub total_gb: f64,
}

/// Culture-aware fixed-point rendering using the active locale's Windows NLS
/// decimal separator (`LOCALE_SDECIMAL`), cached per `locale_generation()`.
pub fn culture_number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    let sep = cached_decimal_separator();
    if sep == '.' {
        text
    } else {
        text.replace('.', &sep.to_string())
    }
}

fn cached_decimal_separator() -> char {
    use std::sync::atomic::{AtomicU64, Ordering};
    // Packs `(gen << 32) | (scalar as u32)`.
    static CACHE: AtomicU64 = AtomicU64::new(0);
    let locale_gen = u64::from(loc::locale_generation());
    let cached = CACHE.load(Ordering::Acquire);
    if cached != 0
        && (cached >> 32) == locale_gen
        && let Some(ch) = char::from_u32(cached as u32)
    {
        return ch;
    }
    let ch = opentaskbar_core::l10n_format::locale_info_native(
        loc::language(),
        windows::Win32::Globalization::LOCALE_SDECIMAL,
    )
    .and_then(|s| s.chars().next())
    .unwrap_or_else(|| {
        let language = loc::language();
        if language.eq_ignore_ascii_case("en-US") || language.eq_ignore_ascii_case("en-GB") {
            '.'
        } else {
            ','
        }
    });
    CACHE.store((locale_gen << 32) | u64::from(ch as u32), Ordering::Release);
    ch
}

impl DriveSpace {
    /// Formats `"213 / 476 GB"` or `"1.2 / 1.8 TB"` matching `StorageWidget.FormatCapacityPair`.
    /// The reference TB cutoff is 972.8 GiB (= 0.95 TiB), not 972.0 GiB.
    pub fn format_capacity_pair(&self) -> String {
        if self.total_gb >= 972.8 {
            format!(
                "{} / {} TB",
                culture_number(self.free_gb / 1024.0, 1),
                culture_number(self.total_gb / 1024.0, 1)
            )
        } else {
            format!(
                "{} / {} GB",
                culture_number(self.free_gb, 0),
                culture_number(self.total_gb, 0)
            )
        }
    }
}

/// `DRIVE_REMOTE` from the Win32 drive-type enumeration.
pub(super) const DRIVE_TYPE_REMOTE: u32 = 4;

/// Drive letters present in the `GetLogicalDrives` bitmask that are worth
/// querying for free space, in drive order. The type probe runs first because
/// `GetDiskFreeSpaceExW` on a disconnected network share can block the shared
/// drive worker for the whole SMB timeout.
pub(super) fn sampleable_drive_letters(mask: u32, drive_type: impl Fn(char) -> u32) -> Vec<char> {
    (0..26u32)
        .filter(|i| (mask & (1 << i)) != 0)
        .map(|i| (b'A' + i as u8) as char)
        .filter(|&letter| drive_type(letter) != DRIVE_TYPE_REMOTE)
        .collect()
}

pub fn sample_drives() -> Vec<DriveSpace> {
    let mask = unsafe { GetLogicalDrives() };
    sampleable_drive_letters(mask, |letter| {
        let root = [letter as u16, u16::from(b':'), u16::from(b'\\'), 0];
        unsafe { GetDriveTypeW(root.as_ptr()) }
    })
    .into_iter()
    .filter_map(|letter| {
        let root: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) };
        (ok != 0 && total > 0).then_some(DriveSpace {
            letter,
            free_gb: avail as f64 / 1_073_741_824.0,
            total_gb: total as f64 / 1_073_741_824.0,
        })
    })
    .collect()
}

// --- Keyboard Layout ---

pub fn hkl_iso_code(hkl: isize) -> String {
    let lcid = (hkl as u32) & 0xffff;
    let mut buf = [0u16; 16];
    let len = unsafe {
        GetLocaleInfoW(
            lcid,
            LOCALE_SISO639LANGNAME,
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    if len > 1 {
        String::from_utf16_lossy(&buf[..(len - 1) as usize]).to_uppercase()
    } else {
        format!("{lcid:04X}")
    }
}

pub fn hkl_display_name(hkl: isize) -> String {
    let lcid = (hkl as u32) & 0xffff;
    let mut buf = [0u16; 96];
    let mut len = unsafe {
        GetLocaleInfoW(
            lcid,
            LOCALE_SLOCALIZEDDISPLAYNAME,
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    if len > 1 {
        if len as usize > buf.len() {
            // The name needs more than the fixed buffer: GetLocaleInfoW returned
            // the required size (including the NUL) instead of filling `buf`, so
            // re-query into an exact buffer rather than slicing out of bounds.
            let mut exact = vec![0u16; len as usize];
            len = unsafe {
                GetLocaleInfoW(lcid, LOCALE_SLOCALIZEDDISPLAYNAME, exact.as_mut_ptr(), len)
            };
            if len > 1 && (len as usize) <= exact.len() {
                return String::from_utf16_lossy(&exact[..(len - 1) as usize]);
            }
            return hkl_iso_code(hkl);
        }
        String::from_utf16_lossy(&buf[..(len - 1) as usize])
    } else {
        hkl_iso_code(hkl)
    }
}

pub fn active_keyboard_hkl(target_hwnd: Option<usize>) -> isize {
    unsafe {
        let hwnd = target_hwnd
            .filter(|&h| h != 0)
            .map(|h| h as _)
            .unwrap_or_else(|| GetForegroundWindow());
        let tid = if !hwnd.is_null() {
            GetWindowThreadProcessId(hwnd, std::ptr::null_mut())
        } else {
            0
        };
        GetKeyboardLayout(tid) as isize
    }
}

pub fn active_keyboard_code() -> String {
    active_keyboard_code_with_previous("")
}

/// Like [`active_keyboard_code`], keeping the previous Japanese IME
/// conversion-mode symbol when the mode cannot be read this sample.
///
/// The IME window is briefly unreadable around focus changes; falling back
/// to the language code there makes the chip flicker `あ` -> `JA` -> `あ`.
/// Only a previous conversion-mode symbol is kept: a language switch is
/// still reflected on the next sample, and a readable symbol always wins.
pub fn active_keyboard_code_with_previous(previous: &str) -> String {
    let code = hkl_iso_code(active_keyboard_hkl(None));
    // Japanese IME: show the conversion mode like the Windows taskbar
    // (\u{3042}/\u{30a2}/\u{ff71}/\u{ff21}/A) instead of the language code.
    let symbol = if code == "JA" {
        japanese_ime_symbol()
    } else {
        None
    };
    resolve_keyboard_code(&code, symbol, previous)
}

/// Whether `code` is one of the Japanese IME conversion-mode glyphs shown on
/// the keyboard chip (`あ`, `ア`, `ｱ`, `Ａ`, `A`).
pub fn is_japanese_ime_symbol(code: &str) -> bool {
    matches!(
        code,
        "\u{3042}" | "\u{30a2}" | "\u{ff71}" | "\u{ff21}" | "A"
    )
}

/// Whether `code` represents a Japanese layout (ISO `"JA"` or one of its
/// IME conversion-mode glyphs).
pub fn is_japanese_keyboard_code(code: &str) -> bool {
    code == "JA" || is_japanese_ime_symbol(code)
}

/// Resolves the ISO language code used for layout metadata lookups (display
/// name, tooltips, active row matching) when the chip badge shows a Japanese
/// IME conversion-mode symbol.
pub fn keyboard_layout_lookup_code(code: &str) -> &str {
    if is_japanese_ime_symbol(code) {
        "JA"
    } else {
        code
    }
}

pub(crate) fn resolve_keyboard_code(
    code: &str,
    ime_symbol: Option<&str>,
    previous: &str,
) -> String {
    if code != "JA" {
        return code.to_owned();
    }
    if let Some(symbol) = ime_symbol {
        return symbol.to_owned();
    }
    if is_japanese_ime_symbol(previous) {
        return previous.to_owned();
    }
    "JA".to_owned()
}

type ImmGetDefaultImeWndFn = unsafe extern "system" fn(*mut c_void) -> *mut c_void;

/// Resolves and caches `ImmGetDefaultIMEWnd` from System32 `imm32.dll`.
/// The module intentionally stays loaded for the process lifetime once resolved.
fn imm_get_default_ime_wnd() -> Option<ImmGetDefaultImeWndFn> {
    static FUNC: OnceLock<Option<ImmGetDefaultImeWndFn>> = OnceLock::new();
    *FUNC.get_or_init(|| {
        const DLL: [u16; 10] = [
            b'i' as u16,
            b'm' as u16,
            b'm' as u16,
            b'3' as u16,
            b'2' as u16,
            b'.' as u16,
            b'd' as u16,
            b'l' as u16,
            b'l' as u16,
            0,
        ];
        // SAFETY: `LoadLibraryExW` with `LOAD_LIBRARY_SEARCH_SYSTEM32` loads only
        // the OS-provided `imm32.dll`; a null handle means it is unavailable.
        let module = unsafe {
            LoadLibraryExW(
                DLL.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return None;
        }
        // SAFETY: `module` was returned by `LoadLibraryExW` above and the symbol
        // name is NUL-terminated.
        let proc = unsafe { GetProcAddress(module, c"ImmGetDefaultIMEWnd".as_ptr().cast()) };
        let Some(proc) = proc else {
            // SAFETY: balances `LoadLibraryExW` above; no pointer into `module` escaped.
            unsafe {
                let _ = FreeLibrary(module);
            }
            return None;
        };
        // SAFETY: `ImmGetDefaultIMEWnd` has signature `HWND (HWND)` using the
        // system calling convention, and `module` stays loaded for the process.
        Some(unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, ImmGetDefaultImeWndFn>(proc)
        })
    })
}

/// Conversion-mode symbol of the focused (or foreground) window's Japanese IME,
/// or `None` when it cannot be read (no IME window, hung app, UIPI).
fn japanese_ime_symbol() -> Option<&'static str> {
    const WM_IME_CONTROL: u32 = 0x0283;
    const IMC_GETOPENSTATUS: usize = 0x0005;
    const IMC_GETCONVERSIONMODE: usize = 0x0001;
    const IME_CMODE_NATIVE: isize = 0x0001;
    const IME_CMODE_KATAKANA: isize = 0x0002;
    const IME_CMODE_FULLSHAPE: isize = 0x0008;
    const IME_QUERY_TIMEOUT_MS: u32 = 20;

    let get_ime_wnd = imm_get_default_ime_wnd()?;
    // SAFETY: `GetForegroundWindow`, `GetWindowThreadProcessId`, `GetGUIThreadInfo`,
    // `ImmGetDefaultIMEWnd`, and `SendMessageTimeoutW` operate on OS window handles;
    // `gui.cbSize` is initialized before calling `GetGUIThreadInfo`.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return None;
        }
        // The conversion mode (katakana/fullshape) lives on the focused
        // window's input context; querying the top-level window's default
        // IME window can return a stale mode until reactivation. Pick one
        // IME window (focused if it has one, else foreground) so a hung app
        // is never queried across multiple windows on the UI thread.
        let thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let focus = if thread != 0 && GetGUIThreadInfo(thread, &raw mut gui) != 0 {
            gui.hwndFocus
        } else {
            std::ptr::null_mut()
        };
        let ime_wnd = if !focus.is_null() {
            let wnd = get_ime_wnd(focus.cast());
            if wnd.is_null() {
                get_ime_wnd(fg.cast())
            } else {
                wnd
            }
        } else {
            get_ime_wnd(fg.cast())
        };
        if ime_wnd.is_null() {
            return None;
        }
        let query = |command: usize| -> Option<isize> {
            let mut result: usize = 0;
            let sent = SendMessageTimeoutW(
                ime_wnd.cast(),
                WM_IME_CONTROL,
                command,
                0,
                SMTO_ABORTIFHUNG,
                IME_QUERY_TIMEOUT_MS,
                &mut result,
            );
            (sent != 0).then_some(result as isize)
        };
        // Bail immediately if the first query fails or times out instead of
        // sending a second blocking message to a busy window.
        let open = query(IMC_GETOPENSTATUS)?;
        if open == 0 {
            return Some("A");
        }
        let mode = query(IMC_GETCONVERSIONMODE)?;
        let native = mode & IME_CMODE_NATIVE != 0;
        let katakana = mode & IME_CMODE_KATAKANA != 0;
        let fullshape = mode & IME_CMODE_FULLSHAPE != 0;
        Some(match (native, katakana, fullshape) {
            (true, true, true) => "\u{30a2}",
            (true, true, false) => "\u{ff71}",
            (true, false, _) => "\u{3042}",
            (false, _, true) => "\u{ff21}",
            (false, _, false) => "A",
        })
    }
}

/// Returns `(hkl, short_code, localized_display_name)` matching `KeyboardLayoutWidget`.
pub fn installed_keyboard_layouts() -> Vec<(isize, String, String)> {
    let mut list = [std::ptr::null_mut(); 16];
    let count = unsafe { GetKeyboardLayoutList(list.len() as i32, list.as_mut_ptr()) };
    if count <= 0 {
        return Vec::new();
    }
    list[..count as usize]
        .iter()
        .map(|&h| {
            let hkl = h as isize;
            (hkl, hkl_iso_code(hkl), hkl_display_name(hkl))
        })
        .collect()
}

/// Posts `WM_INPUTLANGCHANGEREQUEST` to one target window only. Deliberately does **not** call
/// `ActivateKeyboardLayout`: that would change the layout of the whole calling process (our dock)
/// instead of the external foreground app the user is typing in.
pub fn activate_keyboard_layout_for(hwnd: usize, hkl: isize) {
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(hwnd as _, WM_INPUTLANGCHANGEREQUEST, 0, hkl);
        }
    }
}

pub fn activate_keyboard_layout(hkl: isize) {
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.is_null() {
            activate_keyboard_layout_for(fg as usize, hkl);
        }
    }
}

pub fn cycle_keyboard_layout(forward: bool, target_hwnd: Option<usize>) -> Option<String> {
    let layouts = installed_keyboard_layouts();
    if layouts.len() < 2 {
        return None;
    }
    let active_hkl = active_keyboard_hkl(target_hwnd);
    let idx = layouts
        .iter()
        .position(|(hkl, _, _)| *hkl == active_hkl)
        .or_else(|| {
            let code = hkl_iso_code(active_hkl);
            layouts.iter().position(|(_, c, _)| c == &code)
        })
        .unwrap_or(0);
    let next = if forward {
        (idx + 1) % layouts.len()
    } else {
        (idx + layouts.len() - 1) % layouts.len()
    };
    let (hkl, ref code, _) = layouts[next];
    match target_hwnd {
        Some(hwnd) => activate_keyboard_layout_for(hwnd, hkl),
        None => activate_keyboard_layout(hkl),
    }
    Some(code.clone())
}

// --- Day Progress ---

/// Full breakdown rendered inside the Day Progress flyout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayProgressDetail {
    pub day_ratio: f32,
    pub week_ratio: f32,
    pub month_ratio: f32,
    pub year_ratio: f32,
    pub elapsed_hours: u32,
    pub elapsed_mins: u32,
    pub remaining_hours: u32,
    pub remaining_mins: u32,
    pub week_day_index: u32,
    pub day_of_month: u32,
    pub days_in_month: u32,
    pub day_of_year: u32,
    pub days_in_year: u32,
}

impl DayProgressDetail {
    pub const fn week_remaining_days(&self) -> u32 {
        7u32.saturating_sub(self.week_day_index)
    }

    pub const fn month_remaining_days(&self) -> u32 {
        self.days_in_month.saturating_sub(self.day_of_month)
    }

    pub const fn year_remaining_days(&self) -> u32 {
        self.days_in_year.saturating_sub(self.day_of_year)
    }
}

/// Pure Day / Week / Month / Year progress computation for exact calendar dates.
pub fn day_progress_detail_for(
    year: i32,
    month: u32,
    day: u32,
    day_of_week: u32,
    hour: u32,
    minute: u32,
    first_dow: u32,
) -> DayProgressDetail {
    let clamped_month = month.clamp(1, 12);
    let dim = days_in_month(year, clamped_month).max(1);
    let clamped_day = day.clamp(1, dim);
    let elapsed_total_mins = hour.min(23) * 60 + minute.min(59);
    let remaining_total_mins = 1440u32.saturating_sub(elapsed_total_mins);
    let day_ratio = (elapsed_total_mins as f32 / 1440.0).clamp(0.0, 1.0);
    let dow_offset = (day_of_week % 7 + 7 - first_dow % 7) % 7;
    let week_ratio = ((dow_offset as f32 + day_ratio) / 7.0).clamp(0.0, 1.0);
    let month_ratio = (((clamped_day - 1) as f32 + day_ratio) / dim as f32).clamp(0.0, 1.0);
    let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let diy = if is_leap { 366 } else { 365 };
    let prior_days: u32 = (1..clamped_month).map(|m| days_in_month(year, m)).sum();
    let day_idx = prior_days.saturating_add(clamped_day.saturating_sub(1));
    let year_ratio = ((day_idx as f32 + day_ratio) / diy as f32).clamp(0.0, 1.0);
    DayProgressDetail {
        day_ratio,
        week_ratio,
        month_ratio,
        year_ratio,
        elapsed_hours: elapsed_total_mins / 60,
        elapsed_mins: elapsed_total_mins % 60,
        remaining_hours: remaining_total_mins / 60,
        remaining_mins: remaining_total_mins % 60,
        week_day_index: dow_offset + 1,
        day_of_month: clamped_day,
        days_in_month: dim,
        day_of_year: day_idx + 1,
        days_in_year: diy,
    }
}

/// Pure Day / Week / Month / Year progress from an explicit UTC timestamp and
/// local offset (minutes east of UTC), performing no OS clock syscalls.
#[must_use]
pub fn day_progress_detail_at(
    utc_unix_secs: i64,
    local_offset_mins: i32,
    first_dow: u32,
) -> DayProgressDetail {
    let local_secs = utc_unix_secs.saturating_add(i64::from(local_offset_mins) * 60);
    let local_days = local_secs.div_euclid(86_400);
    let secs_of_day = local_secs.rem_euclid(86_400) as u32;
    let (y64, m64, d64) = opentaskbar_core::civil_from_days(local_days);
    let dow = (local_days + 4).rem_euclid(7) as u32;
    day_progress_detail_for(
        y64 as i32,
        m64 as u32,
        d64 as u32,
        dow,
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        first_dow % 7,
    )
}

pub fn day_progress_detail() -> DayProgressDetail {
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        GetLocalTime(&mut st);
    }
    day_progress_detail_for(
        i32::from(st.wYear),
        u32::from(st.wMonth),
        u32::from(st.wDay),
        u32::from(st.wDayOfWeek),
        u32::from(st.wHour),
        u32::from(st.wMinute),
        first_day_of_week(),
    )
}

/// Pure helper computing `(day, week, year, remaining_hours)` for exact calendar dates
/// including leap years and culture `first_day_of_week`.
pub fn day_progress_for(
    year: i32,
    month: u32,
    day: u32,
    day_of_week: u32,
    hour: u32,
    minute: u32,
    first_dow: u32,
) -> (f32, f32, f32, u32) {
    let detail = day_progress_detail_for(year, month, day, day_of_week, hour, minute, first_dow);
    (
        detail.day_ratio,
        detail.week_ratio,
        detail.year_ratio,
        detail.remaining_hours,
    )
}

pub fn day_progress_metrics() -> (f32, f32, f32, u32) {
    let detail = day_progress_detail();
    (
        detail.day_ratio,
        detail.week_ratio,
        detail.year_ratio,
        detail.remaining_hours,
    )
}

#[cfg(test)]
mod battery_presence_tests {
    use super::battery_presence;

    const NO_BATTERY_FLAG: u8 = 128; // bit 7 set: no system battery.
    const BATTERY_FLAG: u8 = 2; // bit 1: discharging, a battery is present.

    #[test]
    fn a_known_charge_reports_the_battery_and_its_level() {
        let (has_battery, percent) = battery_presence(BATTERY_FLAG, 64);
        assert!(has_battery);
        assert_eq!(percent, 64);
    }

    #[test]
    fn an_unknown_charge_still_counts_as_a_battery() {
        // Regression: firmware reporting 255 (unknown) used to classify the
        // laptop as battery-less, so the Battery widget could not be installed.
        let (has_battery, percent) = battery_presence(BATTERY_FLAG, 255);
        assert!(has_battery, "an unknown charge is still a battery");
        assert_eq!(percent, 0, "an unknown level must not render as 255%");
    }

    #[test]
    fn a_desktop_with_no_battery_is_rejected() {
        let (has_battery, percent) = battery_presence(NO_BATTERY_FLAG, 255);
        assert!(!has_battery);
        assert_eq!(percent, 100);
    }

    #[test]
    fn a_full_charge_is_accepted() {
        let (has_battery, percent) = battery_presence(BATTERY_FLAG, 100);
        assert!(has_battery);
        assert_eq!(percent, 100);
    }
}

#[cfg(test)]
mod keyboard_locale_tests {
    use super::{hkl_display_name, hkl_iso_code};

    #[test]
    fn locale_names_never_panic_across_the_lcid_range() {
        // Regression: GetLocaleInfoW returns the required size (including the
        // NUL) when the fixed buffer is too small, which used to slice `buf` out
        // of bounds. Sweep LCIDs, including invalid ones, so no name can panic.
        for lcid in [
            0x0409u32,
            0x041F,
            0x0425,
            0x001F,
            0x10409,
            0xFFFF,
            0xDEAD,
            u32::from(u16::MAX),
        ] {
            let hkl = lcid as isize;
            let _ = hkl_display_name(hkl);
            let _ = hkl_iso_code(hkl);
        }
    }

    #[test]
    fn a_known_locale_renders_its_iso_code_and_display_name() {
        // en-US (0x0409): the ISO 639 code uppercased, plus a non-empty name.
        assert_eq!(hkl_iso_code(0x0409), "EN");
        assert_ne!(hkl_display_name(0x0409), "");
    }

    #[test]
    fn an_unknown_locale_falls_back_to_the_hex_code() {
        // An LCID with no locale info falls back to the zero-padded hex code.
        assert_eq!(hkl_iso_code(0xDEAD), "DEAD");
    }
}
