//! Local-only per-device wireless battery history, bounded atomic JSON
//! persistence (`%LOCALAPPDATA%\OpenTaskbar\wireless-battery-history.json`),
//! earbud component grouping, and measured-discharge-only forecasting.
//!
//! Privacy contract:
//! - Everything stays on this PC; nothing is ever transmitted.
//! - Device identifiers are hashed with SHA-256 (`"dev:<32-hex>"`) before
//!   entering the store or any log message, so serial numbers and Bluetooth
//!   addresses are never written to disk in clear text.
//! - Storage is strictly bounded in device count, sample count, age, and bytes.
//! - Disk writes are batched (at most once per [`FLUSH_INTERVAL`] while dirty,
//!   plus an explicit flush on shutdown), never once per poll.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::telemetry::{BluetoothBatteryDevice, BluetoothDeviceKind, canonical_bt_id};

/// On-disk schema version.
pub const STORE_VERSION: u32 = 1;
/// Hard cap on the history file size accepted on load (256 KiB).
pub const MAX_STORE_BYTES: u64 = 256 * 1024;
/// Maximum number of distinct device series retained in the store.
pub const MAX_DEVICES: usize = 32;
/// Maximum number of samples retained per device series.
pub const MAX_SAMPLES_PER_DEVICE: usize = 192;
/// Maximum sample age retained in history (48 hours).
pub const SAMPLE_RETENTION_SECS: u64 = 48 * 3_600;
/// Maximum inactivity age before an unseen device series is evicted (7 days).
pub const DEVICE_RETENTION_SECS: u64 = 7 * 24 * 3_600;
/// Minimum interval between steady-state samples when level and charging state
/// are unchanged (5 minutes), keeping history compact across 30 s polls.
pub const MIN_STEADY_SAMPLE_INTERVAL_SECS: u64 = 5 * 60;
/// Minimum interval between batched disk flushes while dirty (5 minutes).
pub const FLUSH_INTERVAL: Duration = Duration::from_mins(5);
/// Elapsed time between consecutive samples treated as an off/disconnected gap
/// (45 minutes). Buckets inside a gap stay empty (`None`) rather than bridged.
pub const GAP_THRESHOLD_SECS: u64 = 45 * 60;
/// Half-hour bucket step used by the 12-hour history and 12-hour forecast charts.
pub const CHART_STEP_SECS: u64 = 30 * 60;
/// Number of half-hour buckets covering `[-12h ..= Now]` (`25` points).
pub const CHART_BUCKETS: usize = 25;
/// Minimum measured active discharging duration required before emitting an
/// estimate or forecast (30 minutes).
pub const MIN_FORECAST_DURATION_SECS: u64 = 30 * 60;
/// Minimum net percentage drop required in the post-charge discharging segment.
pub const MIN_FORECAST_DROP_PCT: u8 = 3;
/// Minimum sample count required in the post-charge discharging segment.
pub const MIN_FORECAST_SAMPLES: usize = 3;
/// Maximum projected remaining time shown (10 days); flatter slopes are treated
/// as insufficient discharge signal rather than fabricated multi-week numbers.
pub const MAX_FORECAST_HOURS: f32 = 240.0;

const FLAG_CHARGING: u8 = 1 << 0;
const FLAG_COARSE: u8 = 1 << 1;
const HASH_DOMAIN: &[u8] = b"opentaskbar-wb-v1:";

fn is_false(value: &bool) -> bool {
    !*value
}

/// Returns current wall-clock Unix seconds.
#[must_use]
pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Minimal FIPS 180-4 SHA-256 over `input` (zero external dependencies).
#[must_use]
fn sha256_bytes(input: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((input.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Normalizes a raw platform device id using the repo's physical-identity rule
/// and hashes it into an opaque `"dev:<32-hex>"` storage key so raw serial
/// numbers, VID/PID paths, and Bluetooth MAC addresses are never written to
/// disk or logs in clear text.
#[must_use]
pub fn opaque_history_key(raw_device_id: &str) -> String {
    let physical = opentaskbar_platform::wireless_battery::physical_key(raw_device_id);
    let mut material = Vec::with_capacity(HASH_DOMAIN.len() + physical.len());
    material.extend_from_slice(HASH_DOMAIN);
    material.extend_from_slice(physical.as_bytes());
    let digest = sha256_bytes(&material);
    let mut out = String::with_capacity(4 + 32);
    out.push_str("dev:");
    for byte in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// One measured battery observation stored for a device series.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatterySample {
    pub unix_secs: u64,
    pub percent: u8,
    pub charging: bool,
    pub coarse: bool,
}

impl BatterySample {
    #[must_use]
    pub const fn new(unix_secs: u64, percent: u8, charging: bool, coarse: bool) -> Self {
        Self {
            unix_secs,
            percent: if percent > 100 { 100 } else { percent },
            charging,
            coarse,
        }
    }

    #[must_use]
    const fn to_tuple(self) -> [u64; 3] {
        let mut flags = 0u8;
        if self.charging {
            flags |= FLAG_CHARGING;
        }
        if self.coarse {
            flags |= FLAG_COARSE;
        }
        [self.unix_secs, self.percent as u64, flags as u64]
    }

    #[must_use]
    fn from_tuple(raw: [u64; 3]) -> Option<Self> {
        let percent = u8::try_from(raw[1]).ok()?;
        if percent > 100 {
            return None;
        }
        let flags = raw[2] as u8;
        Some(Self {
            unix_secs: raw[0],
            percent,
            charging: flags & FLAG_CHARGING != 0,
            coarse: flags & FLAG_COARSE != 0,
        })
    }
}

/// Persisted per-device sample ring buffer (keyed by [`opaque_history_key`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredDeviceHistory {
    pub last_seen: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub coarse: bool,
    /// Compact `[unix_secs, percent, flags]` entries sorted chronologically.
    #[serde(default)]
    pub samples: Vec<[u64; 3]>,
}

impl StoredDeviceHistory {
    #[must_use]
    pub fn decoded_samples(&self) -> Vec<BatterySample> {
        self.samples
            .iter()
            .copied()
            .filter_map(BatterySample::from_tuple)
            .collect()
    }
}

/// Compact on-disk store (`%LOCALAPPDATA%\OpenTaskbar\wireless-battery-history.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WirelessBatteryHistoryStore {
    pub v: u32,
    pub devices: BTreeMap<String, StoredDeviceHistory>,
}

impl Default for WirelessBatteryHistoryStore {
    fn default() -> Self {
        Self {
            v: STORE_VERSION,
            devices: BTreeMap::new(),
        }
    }
}

impl WirelessBatteryHistoryStore {
    /// Records one live battery sample for `raw_device_id`. Returns `true` when
    /// the stored series changed (so callers can mark the store dirty without
    /// writing on every poll).
    pub fn record_sample(
        &mut self,
        raw_device_id: &str,
        unix_secs: u64,
        percent: u8,
        charging: bool,
        coarse: bool,
    ) -> bool {
        if raw_device_id.trim().is_empty() {
            return false;
        }
        let key = opaque_history_key(raw_device_id);
        self.record_sample_by_key(
            &key,
            BatterySample::new(unix_secs, percent, charging, coarse),
        )
    }

    /// Records a sample under an already-hashed opaque key.
    pub fn record_sample_by_key(&mut self, opaque_key: &str, sample: BatterySample) -> bool {
        let entry = self.devices.entry(opaque_key.to_owned()).or_default();
        if sample.coarse {
            entry.coarse = true;
        }
        // Guard against backward clock jumps: ignore timestamps earlier than the
        // latest recorded point.
        if let Some(last_raw) = entry.samples.last().copied()
            && let Some(last) = BatterySample::from_tuple(last_raw)
        {
            if sample.unix_secs < last.unix_secs {
                return false;
            }
            let elapsed = sample.unix_secs.saturating_sub(last.unix_secs);
            if sample.percent == last.percent
                && sample.charging == last.charging
                && sample.coarse == last.coarse
                && elapsed < MIN_STEADY_SAMPLE_INTERVAL_SECS
            {
                return false;
            }
            if sample.unix_secs == last.unix_secs {
                // Same-second update replaces in place.
                if let Some(slot) = entry.samples.last_mut() {
                    *slot = sample.to_tuple();
                }
                entry.last_seen = entry.last_seen.max(sample.unix_secs);
                return true;
            }
        }
        entry.samples.push(sample.to_tuple());
        entry.last_seen = entry.last_seen.max(sample.unix_secs);
        self.prune_at(sample.unix_secs);
        true
    }

    /// Enforces retention windows and per-device/total caps relative to `now_unix`.
    /// Returns `true` when any entry or sample was removed.
    pub fn prune_at(&mut self, now_unix: u64) -> bool {
        let mut changed = false;
        let sample_cutoff = now_unix.saturating_sub(SAMPLE_RETENTION_SECS);
        let device_cutoff = now_unix.saturating_sub(DEVICE_RETENTION_SECS);

        for entry in self.devices.values_mut() {
            let before = entry.samples.len();
            entry
                .samples
                .retain(|raw| raw[0] >= sample_cutoff && raw[0] <= now_unix.saturating_add(300));
            if entry.samples.len() > MAX_SAMPLES_PER_DEVICE {
                let drop_n = entry.samples.len() - MAX_SAMPLES_PER_DEVICE;
                entry.samples.drain(..drop_n);
            }
            if entry.samples.len() != before {
                changed = true;
            }
        }

        let before_devs = self.devices.len();
        self.devices
            .retain(|_, entry| entry.last_seen >= device_cutoff && !entry.samples.is_empty());
        if self.devices.len() != before_devs {
            changed = true;
        }

        while self.devices.len() > MAX_DEVICES {
            let Some(oldest_key) = self
                .devices
                .iter()
                .min_by_key(|(_, entry)| entry.last_seen)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.devices.remove(&oldest_key);
            changed = true;
        }
        changed
    }

    /// Returns the decoded chronological samples for `raw_device_id`, if any.
    #[must_use]
    pub fn samples_for(&self, raw_device_id: &str) -> Vec<BatterySample> {
        let key = opaque_history_key(raw_device_id);
        self.devices
            .get(&key)
            .map(StoredDeviceHistory::decoded_samples)
            .unwrap_or_default()
    }

    /// Returns whether the stored history marks `raw_device_id` as a coarse-level device.
    #[must_use]
    pub fn is_coarse_hint(&self, raw_device_id: &str) -> bool {
        let key = opaque_history_key(raw_device_id);
        self.devices.get(&key).is_some_and(|entry| entry.coarse)
    }

    /// Last-seen Unix timestamp for `raw_device_id`, if recorded.
    #[must_use]
    pub fn last_seen_unix(&self, raw_device_id: &str) -> Option<u64> {
        let key = opaque_history_key(raw_device_id);
        self.devices.get(&key).map(|entry| entry.last_seen)
    }
}

/// Loads `WirelessBatteryHistoryStore` from `path`. Missing files start empty;
/// oversized or corrupt files return an error so the caller can recover safely.
pub fn load_from(path: &Path) -> io::Result<WirelessBatteryHistoryStore> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok(WirelessBatteryHistoryStore::default());
        }
        Err(err) => return Err(err),
    };
    let mut raw = String::new();
    let mut limited = file.take(MAX_STORE_BYTES + 1);
    limited.read_to_string(&mut raw)?;
    if raw.len() as u64 > MAX_STORE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "wireless battery history store exceeds maximum size",
        ));
    }
    let mut store: WirelessBatteryHistoryStore = serde_json::from_str(&raw)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    store.v = STORE_VERSION;
    Ok(store)
}

/// Atomically persists `store` as compact JSON via a sibling `.tmp` file.
pub fn save_to(path: &Path, store: &WirelessBatteryHistoryStore) -> io::Result<()> {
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

/// Batched in-memory tracker wrapping [`WirelessBatteryHistoryStore`].
#[derive(Debug)]
pub struct WirelessBatteryHistoryTracker {
    storage_path: PathBuf,
    store: WirelessBatteryHistoryStore,
    dirty: bool,
    last_flush: Option<Instant>,
    write_count: u64,
}

impl WirelessBatteryHistoryTracker {
    /// Opens (or initializes) a tracker backed by `storage_path`, pruning old
    /// samples relative to `now_unix`.
    #[must_use]
    pub fn open_at(storage_path: PathBuf, now_unix: u64) -> Self {
        let mut store = match load_from(&storage_path) {
            Ok(store) => store,
            Err(err) => {
                opentaskbar_core::log::warn(format!(
                    "Wireless battery history: starting fresh after unreadable store: {err}"
                ));
                WirelessBatteryHistoryStore::default()
            }
        };
        let pruned = store.prune_at(now_unix);
        Self {
            storage_path,
            store,
            dirty: pruned,
            last_flush: None,
            write_count: 0,
        }
    }

    /// Opens the default `%LOCALAPPDATA%\OpenTaskbar\wireless-battery-history.json`.
    #[must_use]
    pub fn open_default() -> Self {
        Self::open_at(
            opentaskbar_core::paths::wireless_battery_history_path(),
            now_unix_secs(),
        )
    }

    #[must_use]
    pub fn store(&self) -> &WirelessBatteryHistoryStore {
        &self.store
    }

    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    #[must_use]
    pub fn write_count(&self) -> u64 {
        self.write_count
    }

    /// Records a snapshot of live wireless battery rows and flushes at most
    /// once per [`FLUSH_INTERVAL`] (never writing on every poll).
    pub fn record_live_rows(
        &mut self,
        rows: &[BluetoothBatteryDevice],
        now_unix: u64,
        mono: Instant,
    ) -> bool {
        let mut changed = false;
        for row in rows {
            if !row.is_live() {
                continue;
            }
            let pct = row.percent.min(100) as u8;
            let coarse = is_coarse_source_label(&row.source_label);
            if self
                .store
                .record_sample(&row.id, now_unix, pct, row.charging, coarse)
            {
                changed = true;
            }
        }
        if changed {
            self.dirty = true;
        }
        self.maybe_flush(mono);
        changed
    }

    /// Flushes to disk only when dirty and at least [`FLUSH_INTERVAL`] has
    /// elapsed since the previous write (or the first flush after dirtiness).
    pub fn maybe_flush(&mut self, mono: Instant) -> bool {
        if !self.dirty {
            return false;
        }
        let due = self
            .last_flush
            .is_none_or(|last| mono.saturating_duration_since(last) >= FLUSH_INTERVAL);
        if !due {
            return false;
        }
        if let Err(err) = self.flush_now(mono) {
            opentaskbar_core::log::warn(format!("Wireless battery history: save failed: {err}"));
            return false;
        }
        true
    }

    /// Immediately flushes pending changes to disk.
    pub fn flush_now(&mut self, mono: Instant) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        save_to(&self.storage_path, &self.store)?;
        self.dirty = false;
        self.last_flush = Some(mono);
        self.write_count = self.write_count.saturating_add(1);
        Ok(())
    }
}

impl Drop for WirelessBatteryHistoryTracker {
    fn drop(&mut self) {
        if self.dirty {
            let _ = self.flush_now(Instant::now());
        }
    }
}

/// Returns `true` when the platform source label denotes a coarse-only provider
/// (currently `XInput`, which reports only Empty/Low/Medium/Full steps).
#[must_use]
pub fn is_coarse_source_label(source_label: &str) -> bool {
    source_label.trim().eq_ignore_ascii_case("xinput")
}

/// Builds the 25-point 12-hour measured history series (`-12h ..= Now` in 30-min
/// buckets), preserving off/disconnected gaps as `None` whenever consecutive
/// samples are separated by more than [`GAP_THRESHOLD_SECS`].
#[must_use]
pub fn build_12h_history_buckets(
    samples: &[BatterySample],
    now_unix: u64,
    coarse: bool,
) -> [Option<u8>; CHART_BUCKETS] {
    let mut buckets = [None; CHART_BUCKETS];
    if samples.is_empty() {
        return buckets;
    }
    let start_unix = now_unix.saturating_sub(12 * 3_600);
    // Keep one sample just before `start_unix` (within gap threshold) so the
    // left edge of the 12 h window starts seamlessly when the device was already on.
    let window_start = start_unix.saturating_sub(GAP_THRESHOLD_SECS);
    let recent: Vec<BatterySample> = samples
        .iter()
        .copied()
        .filter(|s| s.unix_secs >= window_start && s.unix_secs <= now_unix.saturating_add(60))
        .collect();
    if recent.is_empty() {
        return buckets;
    }

    let half_bucket = CHART_STEP_SECS / 2;
    for (i, slot) in buckets.iter_mut().enumerate() {
        let bucket_t = start_unix.saturating_add(i as u64 * CHART_STEP_SECS);
        // 1. Prefer the sample closest to `bucket_t` inside `[bucket_t - 15m, bucket_t + 15m]`.
        let mut best_in_bucket: Option<(u64, u8)> = None;
        for s in &recent {
            let dist = s.unix_secs.abs_diff(bucket_t);
            if dist <= half_bucket && best_in_bucket.is_none_or(|(best_d, _)| dist <= best_d) {
                best_in_bucket = Some((dist, s.percent));
            }
        }
        if let Some((_, pct)) = best_in_bucket {
            *slot = Some(pct);
            continue;
        }
        // 2. Otherwise interpolate between immediate neighbors ONLY when their
        //    separation is within `GAP_THRESHOLD_SECS` (never bridge off-gaps!).
        let prev = recent.iter().rfind(|s| s.unix_secs <= bucket_t);
        let next = recent.iter().find(|s| s.unix_secs >= bucket_t);
        if let (Some(a), Some(b)) = (prev, next) {
            let span = b.unix_secs.saturating_sub(a.unix_secs);
            if span > 0 && span <= GAP_THRESHOLD_SECS {
                if coarse {
                    *slot = Some(a.percent);
                } else {
                    let frac = (bucket_t - a.unix_secs) as f32 / span as f32;
                    let v =
                        f32::from(a.percent) + (f32::from(b.percent) - f32::from(a.percent)) * frac;
                    *slot = Some(v.round().clamp(0.0, 100.0) as u8);
                }
            }
        }
    }
    buckets
}

/// Reason why a discharge estimate / 12-hour forecast is intentionally withheld.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForecastUnavailableReason {
    NotEnoughHistory,
    Charging,
    Sleeping,
    Disconnected,
    CoarseLevel,
    ErraticReadings,
}

/// Result of measured-discharge-only time-left & 12-hour forecast estimation.
#[derive(Clone, Debug, PartialEq)]
pub enum ForecastOutcome {
    Ready {
        remaining_mins: u32,
        rate_pct_per_hour: f32,
        forecast_25: [Option<u8>; CHART_BUCKETS],
    },
    Unavailable(ForecastUnavailableReason),
}

impl ForecastOutcome {
    #[must_use]
    pub const fn remaining_mins(&self) -> Option<u32> {
        match self {
            Self::Ready { remaining_mins, .. } => Some(*remaining_mins),
            Self::Unavailable(_) => None,
        }
    }

    #[must_use]
    pub const fn forecast_25(&self) -> Option<[Option<u8>; CHART_BUCKETS]> {
        match self {
            Self::Ready { forecast_25, .. } => Some(*forecast_25),
            Self::Unavailable(_) => None,
        }
    }
}

/// Returns `true` when the sample values look coarse-stepped (e.g. only 20% or
/// 25% steps with no fine intermediate readings).
#[must_use]
pub fn looks_coarse_series(samples: &[BatterySample]) -> bool {
    if samples.iter().any(|s| s.coarse) {
        return true;
    }
    let mut distinct_levels: Vec<u8> = Vec::new();
    let mut min_nonzero_delta: Option<u8> = None;
    for pair in samples.windows(2) {
        let delta = pair[0].percent.abs_diff(pair[1].percent);
        if delta > 0 {
            min_nonzero_delta = Some(min_nonzero_delta.map_or(delta, |m| m.min(delta)));
        }
    }
    for s in samples {
        if !distinct_levels.contains(&s.percent) {
            distinct_levels.push(s.percent);
        }
    }
    let all_mult_25 = samples.iter().all(|s| s.percent % 25 == 0);
    let all_mult_20 = samples.iter().all(|s| s.percent % 20 == 0);
    (all_mult_25 || all_mult_20)
        && min_nonzero_delta.is_some_and(|d| d >= 20)
        && distinct_levels.len() <= 5
}

/// Computes remaining battery time and a 12-hour forecast strictly from measured
/// post-charge discharging history.
///
/// With too little data, while/after charging, while sleeping/disconnected, or
/// with a coarse or erratic level series, returns `ForecastOutcome::Unavailable`
/// and produces no number or forecast line.
#[must_use]
#[allow(clippy::fn_params_excessive_bools)]
pub fn estimate_measured_discharge(
    samples: &[BatterySample],
    now_unix: u64,
    current_pct: u8,
    is_charging: bool,
    is_sleeping: bool,
    is_disconnected: bool,
    coarse_source: bool,
) -> ForecastOutcome {
    if is_disconnected {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::Disconnected);
    }
    if is_sleeping {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::Sleeping);
    }
    if is_charging {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::Charging);
    }
    if coarse_source {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::CoarseLevel);
    }
    if current_pct == 0 {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::NotEnoughHistory);
    }

    let min_unix = now_unix.saturating_sub(12 * 3_600);
    // Collect the contiguous post-charge discharging tail within the last 12 h.
    let mut tail_rev: Vec<BatterySample> = Vec::new();
    for &sample in samples.iter().rev() {
        if sample.unix_secs > now_unix.saturating_add(60) {
            continue;
        }
        if sample.unix_secs < min_unix {
            break;
        }
        if sample.charging {
            // Never mix pre-charge or charging samples into discharge estimation.
            break;
        }
        if let Some(newer) = tail_rev.last() {
            let dt = newer.unix_secs.saturating_sub(sample.unix_secs);
            // If battery rose meaningfully while device was powered off across a
            // gap, it was charged off-PC — stop before that gap.
            if dt > GAP_THRESHOLD_SECS && newer.percent > sample.percent.saturating_add(2) {
                break;
            }
        }
        tail_rev.push(sample);
    }
    tail_rev.reverse();
    let tail = tail_rev;

    if tail.len() < MIN_FORECAST_SAMPLES {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::NotEnoughHistory);
    }
    if looks_coarse_series(&tail) {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::CoarseLevel);
    }

    // Check erratic upward jumps / bouncing levels within the active tail.
    let mut upward_sum: u32 = 0;
    let mut max_upward_jump: u8 = 0;
    let mut active_points: Vec<(f64, f64)> = Vec::with_capacity(tail.len());
    let mut active_secs: u64 = 0;
    active_points.push((0.0, f64::from(tail[0].percent)));

    for pair in tail.windows(2) {
        let prev = pair[0];
        let next = pair[1];
        if next.percent > prev.percent {
            let jump = next.percent - prev.percent;
            upward_sum = upward_sum.saturating_add(u32::from(jump));
            max_upward_jump = max_upward_jump.max(jump);
        }
        let dt = next.unix_secs.saturating_sub(prev.unix_secs);
        if dt <= GAP_THRESHOLD_SECS {
            active_secs = active_secs.saturating_add(dt);
        }
        active_points.push((active_secs as f64 / 3_600.0, f64::from(next.percent)));
    }

    if max_upward_jump >= 3 || upward_sum >= 3 {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::ErraticReadings);
    }
    if active_secs < MIN_FORECAST_DURATION_SECS {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::NotEnoughHistory);
    }
    let first_pct = tail[0].percent;
    let last_pct = tail[tail.len() - 1].percent;
    let net_drop = first_pct.saturating_sub(last_pct);
    if net_drop < MIN_FORECAST_DROP_PCT {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::NotEnoughHistory);
    }

    // Ordinary Least Squares linear regression of percent against active hours.
    let n = active_points.len() as f64;
    let mean_x = active_points.iter().map(|(x, _)| *x).sum::<f64>() / n;
    let mean_y = active_points.iter().map(|(_, y)| *y).sum::<f64>() / n;
    let mut sxx = 0.0_f64;
    let mut sxy = 0.0_f64;
    let mut syy = 0.0_f64;
    for &(x, y) in &active_points {
        let dx = x - mean_x;
        let dy = y - mean_y;
        sxx += dx * dx;
        sxy += dx * dy;
        syy += dy * dy;
    }
    if sxx <= 1e-6 || syy <= 1e-6 {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::NotEnoughHistory);
    }
    let slope = sxy / sxx; // percentage points per hour (negative when discharging)
    let intercept = mean_y - slope * mean_x;
    let drain_rate = (-slope) as f32;
    if !drain_rate.is_finite() || !(0.1..=80.0).contains(&drain_rate) {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::NotEnoughHistory);
    }

    let ss_res: f64 = active_points
        .iter()
        .map(|&(x, y)| {
            let pred = intercept + slope * x;
            let err = y - pred;
            err * err
        })
        .sum();
    let rmse = (ss_res / n).sqrt();
    let r_squared = 1.0 - (ss_res / syy);
    if rmse > 2.5 || r_squared < 0.70 {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::ErraticReadings);
    }

    let remaining_hours = f32::from(current_pct) / drain_rate;
    if !remaining_hours.is_finite()
        || remaining_hours <= 0.0
        || remaining_hours > MAX_FORECAST_HOURS
    {
        return ForecastOutcome::Unavailable(ForecastUnavailableReason::NotEnoughHistory);
    }

    let mut forecast_25 = [None; CHART_BUCKETS];
    forecast_25[0] = Some(current_pct.min(100));
    for (i, slot) in forecast_25.iter_mut().enumerate().skip(1) {
        let hours = i as f32 * 0.5;
        let projected = f32::from(current_pct) - drain_rate * hours;
        if projected <= 0.0 {
            *slot = Some(0);
            break;
        }
        *slot = Some(projected.round().clamp(0.0, 100.0) as u8);
    }

    let remaining_mins = (remaining_hours * 60.0)
        .round()
        .clamp(1.0, MAX_FORECAST_HOURS * 60.0) as u32;
    ForecastOutcome::Ready {
        remaining_mins,
        rate_pct_per_hour: drain_rate,
        forecast_25,
    }
}

/// Identifies a component slot for multi-battery earbuds (Left / Right / Case).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EarbudPartKind {
    Left,
    Right,
    Case,
}

impl EarbudPartKind {
    #[must_use]
    pub const fn sort_order(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Case => 2,
        }
    }
}

/// One grouped earbud component (e.g. Left, Right, or Case).
#[derive(Clone, Debug)]
pub struct EarbudPartReading {
    pub part: EarbudPartKind,
    pub id: String,
    pub percent: u8,
    pub charging: bool,
    pub stale: bool,
    pub connected: bool,
}

/// A physical wireless device prepared for the chip or flyout, with split
/// earbud component readings (e.g. `bt:<MAC>#1`, `#2`, `#3`) grouped into one
/// entry when present.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct GroupedWirelessDevice {
    pub id: String,
    pub name: String,
    pub kind: BluetoothDeviceKind,
    pub is_earbuds: bool,
    pub percent: u8,
    pub secondary_level: Option<u8>,
    pub source_label: String,
    pub charging: bool,
    pub stale: bool,
    pub connected: bool,
    pub coarse: bool,
    pub sampled_at: Option<Instant>,
    pub earbud_parts: Vec<EarbudPartReading>,
    /// All underlying raw platform ids merged into this group (so hiding an
    /// earbud group hides every component cleanly).
    pub member_ids: Vec<String>,
}

/// Extracts `(base_name, part)` when a platform row name carries a split-earbud
/// suffix like `"Wireless Earbuds (Left)"`, `"Hammerhead (L)"`, `"Buds - Right"`, or `"Audio (Case)"`.
#[must_use]
pub fn split_earbud_part_name(name: &str) -> Option<(String, EarbudPartKind)> {
    let trimmed = name.trim();
    let lower = trimmed.to_lowercase();
    let patterns: &[(&str, EarbudPartKind)] = &[
        ("(left)", EarbudPartKind::Left),
        ("(right)", EarbudPartKind::Right),
        ("(charging case)", EarbudPartKind::Case),
        ("(case)", EarbudPartKind::Case),
        ("(l)", EarbudPartKind::Left),
        ("(r)", EarbudPartKind::Right),
        ("(sol)", EarbudPartKind::Left),
        ("(sağ)", EarbudPartKind::Right),
        ("(sag)", EarbudPartKind::Right),
        ("(kutu)", EarbudPartKind::Case),
        (" - left", EarbudPartKind::Left),
        (" - right", EarbudPartKind::Right),
        (" - case", EarbudPartKind::Case),
        (" left", EarbudPartKind::Left),
        (" right", EarbudPartKind::Right),
        (" case", EarbudPartKind::Case),
    ];
    for &(suffix, part) in patterns {
        if lower.ends_with(suffix) && trimmed.len() > suffix.len() {
            let cut = trimmed.len() - suffix.len();
            if trimmed.is_char_boundary(cut) {
                let base = trimmed[..cut].trim().trim_end_matches('-').trim();
                if !base.is_empty() {
                    return Some((base.to_owned(), part));
                }
            }
        }
    }
    None
}

fn split_numeric_component_name(name: &str) -> Option<(String, EarbudPartKind)> {
    let trimmed = name.trim();
    for (suffix, part) in [
        ("(1)", EarbudPartKind::Left),
        ("(2)", EarbudPartKind::Right),
        ("(3)", EarbudPartKind::Case),
    ] {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            let base = prefix.trim().trim_end_matches('-').trim();
            if !base.is_empty() {
                return Some((base.to_owned(), part));
            }
        }
    }
    None
}

fn earbud_part_from_id_slot(id: &str) -> Option<EarbudPartKind> {
    let slot = id.split_once('#')?.1.trim().to_ascii_lowercase();
    match slot.as_str() {
        "1" | "l" | "left" => Some(EarbudPartKind::Left),
        "2" | "r" | "right" => Some(EarbudPartKind::Right),
        "3" | "c" | "case" => Some(EarbudPartKind::Case),
        _ => None,
    }
}

fn canonical_component_base_id(id: &str) -> String {
    let trimmed = id.trim();
    let base = trimmed.split_once('#').map_or(trimmed, |(b, _)| b.trim());
    canonical_bt_id(base).unwrap_or_else(|| base.to_owned())
}

fn base_group_key(
    device: &BluetoothBatteryDevice,
    multi_component_headphone_bases: &std::collections::HashSet<String>,
) -> Option<String> {
    if device.kind == BluetoothDeviceKind::Headphones {
        let base_id = canonical_component_base_id(&device.id).to_ascii_lowercase();
        if multi_component_headphone_bases.contains(&base_id) {
            return Some(format!("id:{base_id}"));
        }
    }
    if let Some(bt) = canonical_bt_id(&device.id)
        && split_earbud_part_name(&device.name).is_some()
    {
        return Some(format!("id:{}", bt.to_ascii_lowercase()));
    }
    if let Some((base_name, _)) = split_earbud_part_name(&device.name) {
        return Some(format!("name:{}", base_name.to_ascii_lowercase()));
    }
    None
}

/// Groups raw [`BluetoothBatteryDevice`] rows so split multi-battery earbuds
/// (Left / Right / Case under one Bluetooth address, `#<component>` id family,
/// or shared name) collapse into a single [`GroupedWirelessDevice`] while all
/// other devices remain 1:1.
#[must_use]
pub fn group_wireless_devices(devices: &[BluetoothBatteryDevice]) -> Vec<GroupedWirelessDevice> {
    let mut multi_component_headphone_bases = std::collections::HashSet::new();
    for dev in devices {
        if dev.kind == BluetoothDeviceKind::Headphones
            && dev
                .id
                .split_once('#')
                .is_some_and(|(_, suffix)| !suffix.trim().is_empty())
        {
            multi_component_headphone_bases
                .insert(canonical_component_base_id(&dev.id).to_ascii_lowercase());
        }
    }

    let mut group_counts: BTreeMap<String, usize> = BTreeMap::new();
    for dev in devices {
        if let Some(key) = base_group_key(dev, &multi_component_headphone_bases) {
            *group_counts.entry(key).or_insert(0) += 1;
        }
    }

    let mut out: Vec<GroupedWirelessDevice> = Vec::with_capacity(devices.len());
    let mut group_indices: BTreeMap<String, usize> = BTreeMap::new();

    for dev in devices {
        let coarse = is_coarse_source_label(&dev.source_label);
        if let Some(key) = base_group_key(dev, &multi_component_headphone_bases)
            && group_counts.get(&key).copied().unwrap_or(0) >= 2
        {
            let (base_name, part) = split_earbud_part_name(&dev.name)
                .or_else(|| split_numeric_component_name(&dev.name))
                .unwrap_or_else(|| {
                    (
                        dev.name.clone(),
                        earbud_part_from_id_slot(&dev.id).unwrap_or(EarbudPartKind::Left),
                    )
                });
            let part_row = EarbudPartReading {
                part,
                id: dev.id.clone(),
                percent: dev.percent.min(100) as u8,
                charging: dev.charging && dev.is_live(),
                stale: dev.stale,
                connected: dev.connected,
            };
            if let Some(&idx) = group_indices.get(&key) {
                let grouped = &mut out[idx];
                if !grouped.earbud_parts.iter().any(|p| p.part == part) {
                    grouped.earbud_parts.push(part_row);
                }
                if !grouped.member_ids.contains(&dev.id) {
                    grouped.member_ids.push(dev.id.clone());
                }
                grouped.connected |= dev.connected;
                grouped.stale &= dev.stale;
                grouped.charging |= dev.charging && dev.is_live();
                if grouped.secondary_level.is_none() {
                    grouped.secondary_level = dev.secondary_level;
                }
                // Representative earbud percentage: minimum of connected left/right
                // buds (or overall minimum when only case is connected).
                let bud_min = grouped
                    .earbud_parts
                    .iter()
                    .filter(|p| p.part != EarbudPartKind::Case && p.connected && !p.stale)
                    .map(|p| p.percent)
                    .min();
                let any_min = grouped.earbud_parts.iter().map(|p| p.percent).min();
                if let Some(min_pct) = bud_min.or(any_min) {
                    grouped.percent = min_pct;
                }
                grouped.earbud_parts.sort_by_key(|p| p.part.sort_order());
            } else {
                let canonical_id = canonical_component_base_id(&dev.id);
                group_indices.insert(key, out.len());
                out.push(GroupedWirelessDevice {
                    id: canonical_id,
                    name: base_name,
                    kind: BluetoothDeviceKind::Headphones,
                    is_earbuds: true,
                    percent: dev.percent.min(100) as u8,
                    secondary_level: dev.secondary_level,
                    source_label: dev.source_label.clone(),
                    charging: dev.charging && dev.is_live(),
                    stale: dev.stale,
                    connected: dev.connected,
                    coarse,
                    sampled_at: dev.sampled_at,
                    earbud_parts: vec![part_row],
                    member_ids: vec![dev.id.clone()],
                });
            }
            continue;
        }

        let name_lower = dev.name.to_lowercase();
        let is_earbuds = dev.kind == BluetoothDeviceKind::Headphones
            && ["earbud", "buds", "kulak içi", "kulak ici", "in-ear"]
                .iter()
                .any(|w| name_lower.contains(w));
        out.push(GroupedWirelessDevice {
            id: dev.id.clone(),
            name: dev.name.clone(),
            kind: dev.kind,
            is_earbuds,
            percent: dev.percent.min(100) as u8,
            secondary_level: dev.secondary_level,
            source_label: dev.source_label.clone(),
            charging: dev.charging && dev.is_live(),
            stale: dev.stale,
            connected: dev.connected,
            coarse,
            sampled_at: dev.sampled_at,
            earbud_parts: Vec::new(),
            member_ids: vec![dev.id.clone()],
        });
    }

    out
}

#[cfg(test)]
#[path = "../tests/unit/wireless_history_tests.rs"]
mod tests;
