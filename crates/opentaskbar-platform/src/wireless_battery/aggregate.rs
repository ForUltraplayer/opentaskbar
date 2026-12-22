// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::cast_lossless, clippy::redundant_closure_for_method_calls)]
use crate::wireless_battery::*;

/// Settings consumed by the aggregator (mirroring the corresponding `DockSettings` fields).
#[derive(Clone, Debug)]
pub struct AggregatorSettings {
    pub poll_seconds: u32,
    pub low_threshold: u32,
    pub ignored_devices: Vec<String>,
    pub aliases: HashMap<String, String>,
    pub listen_only: bool,
    pub multi_brand_enabled: bool,
    pub disabled_vendors: Vec<String>,
}

impl Default for AggregatorSettings {
    fn default() -> Self {
        Self {
            poll_seconds: 30,
            low_threshold: 20,
            ignored_devices: Vec::new(),
            aliases: HashMap::new(),
            listen_only: false,
            multi_brand_enabled: true,
            disabled_vendors: Vec::new(),
        }
    }
}

impl AggregatorSettings {
    /// `validate()` range for `WirelessBatteryPollSeconds` is 15..=300.
    pub fn poll_seconds_clamped(&self) -> u32 {
        self.poll_seconds.clamp(15, 300)
    }

    pub fn is_ignored(&self, reading: &BatteryReading) -> bool {
        Self::is_ignored_fields(&self.ignored_devices, &reading.id, &reading.name)
    }

    pub fn display_name(&self, reading: &BatteryReading) -> String {
        Self::display_name_fields(&self.aliases, &reading.id, &reading.name)
    }

    pub fn allows(&self, source: BatterySource) -> bool {
        ProbePolicy::from(self).allows_source(source)
    }

    /// Applies the same ignore / alias / listen-only / multi-brand / vendor policy to live readings.
    pub fn allows_reading(&self, reading: &WirelessReading) -> bool {
        !Self::is_ignored_fields(&self.ignored_devices, &reading.id, &reading.name)
            && self.allows(reading.source)
    }

    pub fn display_name_of(&self, reading: &WirelessReading) -> String {
        Self::display_name_fields(&self.aliases, &reading.id, &reading.name)
    }

    pub fn is_ignored_id_or_name(&self, id: &str, name: &str) -> bool {
        Self::is_ignored_fields(&self.ignored_devices, id, name)
    }

    pub fn display_name_id_or_name(&self, id: &str, name: &str) -> String {
        Self::display_name_fields(&self.aliases, id, name)
    }

    /// Full policy for one aggregated row (fresh or retained): ignore list, listen-only /
    /// multi-brand / disabled-vendor source gating and the per-VID vendor switch.
    pub(crate) fn allows_battery_reading(
        &self,
        policy: &ProbePolicy,
        reading: &BatteryReading,
    ) -> bool {
        let vid = reading
            .id
            .split(':')
            .nth(1)
            .filter(|part| part.len() == 4)
            .and_then(|vid| u16::from_str_radix(vid, 16).ok())
            .unwrap_or(0);
        !self.is_ignored(reading)
            && policy.allows_source(reading.source)
            && !policy.is_vid_disabled(vid, &reading.name)
    }

    pub(crate) fn is_ignored_fields(ignored: &[String], id: &str, name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        let id = id.to_ascii_lowercase();
        let physical = physical_key(&id);
        ignored.iter().any(|x| {
            let x = x.trim().to_ascii_lowercase();
            !x.is_empty() && (id == x || physical == physical_key(&x) || name.contains(&x))
        })
    }

    pub(crate) fn display_name_fields(
        aliases: &HashMap<String, String>,
        id: &str,
        name: &str,
    ) -> String {
        let id = id.to_ascii_lowercase();
        aliases
            .get(&id)
            .or_else(|| {
                let physical = physical_key(&id);
                aliases
                    .iter()
                    .find(|(key, _)| physical_key(key) == physical)
                    .map(|(_, alias)| alias)
            })
            .cloned()
            .unwrap_or_else(|| name.to_owned())
    }
}

impl From<&DockSettings> for AggregatorSettings {
    fn from(settings: &DockSettings) -> Self {
        Self {
            poll_seconds: settings.wireless_battery_poll_seconds.max(0) as u32,
            low_threshold: settings.wireless_battery_low_threshold.max(0) as u32,
            ignored_devices: settings.ignored_wireless_devices.clone(),
            aliases: settings
                .wireless_device_aliases
                .iter()
                .map(|(id, alias)| (id.to_ascii_lowercase(), alias.clone()))
                .collect(),
            listen_only: settings.wireless_battery_listen_only,
            multi_brand_enabled: settings.wireless_multi_brand_enabled(),
            disabled_vendors: settings.wireless_disabled_vendors(),
        }
    }
}

pub fn wall_clock_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Converts a live transport reading into the aggregator's richer type. The sample's Unix
/// time is fixed here, once; it is what gets persisted and what expiry is measured against.
pub fn to_battery_reading(item: &WirelessReading) -> BatteryReading {
    let level = item.level_percent_opt();
    let mut reading = BatteryReading::new(
        &item.id,
        &item.name,
        u32::from(level.unwrap_or(0)),
        item.is_charging,
        item.source,
    );
    reading.sampled_at = item.sampled_at;
    reading.sampled_unix =
        Some(wall_clock_secs().saturating_sub(item.sampled_at.elapsed().as_secs()));
    if level.is_none() {
        reading.level = -1;
    }
    reading.connected = item.is_connected;
    reading.stale = item.stale;
    reading.device_kind = item.device_kind;
    reading.secondary_level = item
        .secondary_level
        .map(|v| (v * 100.0).round().clamp(0.0, 100.0) as i32);
    reading
}

pub fn to_wireless_reading(item: BatteryReading) -> WirelessReading {
    let secondary_level = item
        .secondary_level
        .filter(|&v| (0..=100).contains(&v))
        .map(percent_01);
    let unknown = item.level < 0;
    let mut wireless = reading_with_meta(
        item.id,
        item.name,
        percent_01(item.level.max(0)),
        item.connected,
        item.charging,
        item.source,
        item.device_kind,
        secondary_level,
    );
    wireless.sampled_at = item.sampled_at;
    if unknown {
        // Unknown charge stays unknown (`level_percent_opt() == None`), never 0%.
        wireless.level_01 = -1.0;
    }
    wireless.stale = item.stale;
    wireless
}

pub static AGG_GATE: OnceLock<Mutex<()>> = OnceLock::new();
pub static LAST_AGGREGATE: Mutex<Option<(Instant, Vec<WirelessReading>, bool)>> = Mutex::new(None);
/// Path and exact bytes of the last successful cache writes. The aggregator is
/// rebuilt per poll, so this lives process-wide to skip identical rewrites.
/// One entry in production; tests with temporary paths add a few more.
static LAST_SAVED_CACHE: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

fn cache_write_is_unchanged(path: &std::path::Path, bytes: &str) -> bool {
    LAST_SAVED_CACHE.lock().is_ok_and(|last| {
        last.iter()
            .any(|(saved_path, saved)| saved_path == path && saved == bytes)
    })
}

fn remember_cache_write(path: &std::path::Path, bytes: String) {
    let Ok(mut last) = LAST_SAVED_CACHE.lock() else {
        return;
    };
    match last.iter_mut().find(|(saved_path, _)| saved_path == path) {
        Some(entry) => entry.1 = bytes,
        None => last.push((path.to_path_buf(), bytes)),
    }
}

#[cfg(test)]
pub fn cached_aggregate() -> Option<Vec<WirelessReading>> {
    LAST_AGGREGATE
        .lock()
        .ok()?
        .as_ref()
        .map(|(_, readings, _)| readings.clone())
}

pub fn cached_aggregate_outcome() -> Option<WirelessPollOutcome> {
    LAST_AGGREGATE
        .lock()
        .ok()?
        .as_ref()
        .map(|(_, readings, had_native_bluetooth)| WirelessPollOutcome {
            readings: readings.clone(),
            had_native_bluetooth: *had_native_bluetooth,
        })
}

/// Result of a native wireless battery poll, preserving whether native Bluetooth providers
/// observed any candidate readings before `IgnoredWirelessDevices` filtering.
pub struct WirelessPollOutcome {
    pub readings: Vec<WirelessReading>,
    pub had_native_bluetooth: bool,
}

/// Whether the Bluetooth PnP fallback is allowed under `settings` (returns
/// `false` when `"bluetooth"` / `"ble"` is in `WirelessDisabledVendors`).
pub fn allows_bluetooth_fallback(settings: &DockSettings) -> bool {
    AggregatorSettings::from(settings).allows(BatterySource::Bluetooth)
}

/// The aggregate snapshot may be reused only for a non-forced poll inside its interval.
pub fn aggregate_is_reusable(sampled_at: Instant, interval: Duration, force: bool) -> bool {
    !force && sampled_at.elapsed() < interval
}

/// Live transports + the real aggregator (outlier guard, 30-minute stale
/// retention, ignore/alias policy and the on-disk JSON cache). Enforces
/// `listen_only`, `wireless_multi_brand_enabled()`, and `wireless_disabled_vendors()`
/// BEFORE opening/writing any HID device, then merges cleanly through
/// [`WirelessBatteryAggregator`].
pub fn read_all_with_settings(settings: &DockSettings) -> Vec<WirelessReading> {
    read_all_with_settings_forced(settings, false)
}

/// Same as [`read_all_with_settings`]; `force` (manual refresh) bypasses the reuse of the
/// last aggregate inside the poll interval so the user always gets a fresh poll.
pub fn read_all_with_settings_forced(settings: &DockSettings, force: bool) -> Vec<WirelessReading> {
    read_all_with_settings_forced_outcome(settings, force).readings
}

/// Full outcome of [`read_all_with_settings_forced`] so callers know whether native
/// Bluetooth providers already observed devices before ignore-filtering.
pub fn read_all_with_settings_forced_outcome(
    settings: &DockSettings,
    force: bool,
) -> WirelessPollOutcome {
    let agg_settings = AggregatorSettings::from(settings);
    let interval = Duration::from_secs(agg_settings.poll_seconds_clamped() as u64);

    // Every source disabled (vendor policy): nothing to poll, so drop all retained readings.
    // A forced refresh still polls whatever the policy allows, so it is unaffected.
    let policy = ProbePolicy::from(&agg_settings);
    if !ALL_SOURCES
        .iter()
        .any(|source| policy.allows_source(*source))
    {
        clear_retained_readings();
        return WirelessPollOutcome {
            readings: Vec::new(),
            had_native_bluetooth: false,
        };
    }

    if let Ok(last) = LAST_AGGREGATE.lock()
        && let Some((sampled_at, readings, had_native_bluetooth)) = last.as_ref()
        && aggregate_is_reusable(*sampled_at, interval, force)
    {
        return WirelessPollOutcome {
            readings: readings.clone(),
            had_native_bluetooth: *had_native_bluetooth,
        };
    }

    let gate = AGG_GATE.get_or_init(|| Mutex::new(()));
    let Ok(_guard) = gate.try_lock() else {
        return cached_aggregate_outcome().unwrap_or(WirelessPollOutcome {
            readings: Vec::new(),
            had_native_bluetooth: false,
        });
    };
    // Another poll may have completed while this caller waited for the gate.
    if let Ok(last) = LAST_AGGREGATE.lock()
        && let Some((sampled_at, readings, had_native_bluetooth)) = last.as_ref()
        && aggregate_is_reusable(*sampled_at, interval, force)
    {
        return WirelessPollOutcome {
            readings: readings.clone(),
            had_native_bluetooth: *had_native_bluetooth,
        };
    }

    let Some(raw_fresh) = read_all_raw(&policy) else {
        return cached_aggregate_outcome().unwrap_or_else(|| WirelessPollOutcome {
            readings: cached_snapshot(),
            had_native_bluetooth: false,
        });
    };
    let had_native_bluetooth = raw_fresh.iter().any(|r| {
        !is_ignored_wired_reading(r)
            && r.level_percent_opt().is_some()
            && matches!(
                r.source,
                BatterySource::Bluetooth | BatterySource::BluetoothGatt
            )
    });
    let fresh: Vec<BatteryReading> = raw_fresh
        .iter()
        .filter(|r| !is_ignored_wired_reading(r))
        .map(to_battery_reading)
        .collect();
    let mut aggregator = WirelessBatteryAggregator::new(agg_settings);
    // The aggregator object is rebuilt per poll; the guard is not. Carry the
    // pending-drop state in and write it back so consecutive drops are detected.
    aggregator.guard = persistent_guard().clone();
    let merged = aggregator
        .merge(fresh)
        .into_iter()
        .map(to_wireless_reading)
        .collect::<Vec<_>>();
    *persistent_guard() = aggregator.guard.clone();

    if let Ok(mut last) = LAST_AGGREGATE.lock() {
        *last = Some((Instant::now(), merged.clone(), had_native_bluetooth));
    }
    WirelessPollOutcome {
        readings: merged,
        had_native_bluetooth,
    }
}

/// A previous live sample younger than this is a valid reference for the drop guard; an
/// older one (device was off / disconnected / battery swapped since) is not.
pub const DROP_GUARD_REFERENCE_SECS: u64 = 10 * 60;

pub struct WirelessBatteryAggregator {
    pub settings: AggregatorSettings,
    pub cache: HashMap<String, BatteryReading>,
    pub guard: OutlierGuard,
    pub(crate) cache_path: Option<PathBuf>,
    pub(crate) loaded: bool,
}

impl WirelessBatteryAggregator {
    pub fn new(settings: AggregatorSettings) -> Self {
        // Same file name and folder as `WirelessBatteryAggregator`.
        let cache_path = Some(
            opentaskbar_core::paths::shared_app_data_dir().join("wireless-battery-cache.json"),
        );
        Self {
            settings,
            cache: HashMap::new(),
            guard: OutlierGuard::default(),
            cache_path,
            loaded: false,
        }
    }

    pub fn with_cache_path(mut self, path: PathBuf) -> Self {
        self.cache_path = Some(path);
        self
    }

    /// reference writes JSON with `Encoding.UTF8`, which emits a BOM. other readers
    /// strip it, so the Rust reader has to tolerate both forms.
    pub(crate) fn cache_json(raw: &str) -> Option<serde_json::Value> {
        serde_json::from_str(raw.strip_prefix('\u{feff}').unwrap_or(raw)).ok()
    }

    #[cfg(test)]
    pub(crate) fn ensure_loaded(&mut self, now: Instant) {
        self.ensure_loaded_at(now, wall_clock_secs());
    }

    /// Loads the disk cache. `SampledAt` is the single authoritative sample time; the file's
    /// write time is never substituted for it (that would renew a disconnected device's age
    /// on every reload). Only the legacy snake_case format without `SampledAt` derives the
    /// sample time from `written_at - age_secs`.
    pub(crate) fn ensure_loaded_at(&mut self, now: Instant, wall_now: u64) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let Some(path) = &self.cache_path else {
            return;
        };
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        if meta.len() == 0 || meta.len() > MAX_CACHE_BYTES as u64 {
            return;
        }
        let Ok(json) = std::fs::read_to_string(path) else {
            return;
        };
        let Some(root) = Self::cache_json(&json) else {
            return;
        };
        let Some(map) = root.as_object() else {
            return;
        };
        for (key, value) in map {
            if self.cache.len() >= 64 {
                break;
            }
            let level = cache_field(value, "level", "BatteryLevel")
                .and_then(|x| x.as_i64())
                .unwrap_or(-1);
            if !(-1..=100).contains(&level) {
                continue;
            }
            let level = level as i32;
            let source_id = cache_field(value, "source", "Source")
                .and_then(|x| x.as_u64())
                .unwrap_or(0) as u8;
            let sampled = value
                .get("SampledAt")
                .and_then(|x| x.as_str())
                .and_then(reference_timestamp_secs)
                .or_else(|| {
                    let written = cache_field(value, "written_at", "WrittenAt")?.as_u64()?;
                    let age = cache_field(value, "age_secs", "AgeSecs")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0);
                    Some(written.saturating_sub(age))
                });
            let Some(sampled) = sampled else {
                continue;
            };
            // A clock moving backwards must never produce a future-dated entry.
            let sampled = sampled.min(wall_now);
            let age_secs = wall_now.saturating_sub(sampled);
            if Duration::from_secs(age_secs) > STALE_WINDOW {
                // Expired on disk: remember it so a stale re-report cannot restart its age.
                let id = cache_field(value, "id", "Id")
                    .and_then(|x| x.as_str())
                    .unwrap_or(key);
                let mut tombstones = lock_tombstones();
                if tombstones.len() < 256 {
                    tombstones.insert(physical_key(id));
                }
                drop(tombstones);
                continue;
            }
            let mut reading = BatteryReading::new(
                cache_field(value, "id", "Id")
                    .and_then(|x| x.as_str())
                    .unwrap_or(key),
                cache_field(value, "name", "Name")
                    .and_then(|x| x.as_str())
                    .unwrap_or(""),
                level.max(0) as u32,
                cache_field(value, "charging", "IsCharging")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false),
                source_from_id(source_id),
            );
            if level < 0 {
                // A cached -1 means "level unknown"; promote it to an explicit
                // override instead of presenting a false 0% reading to the UI.
                reading.level = -1;
                let override_text = cache_field(value, "level_override", "LevelOverrideText")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("-1");
                reading.level_override = Some(override_text.to_owned());
            }
            if let Some(spare) = cache_field(value, "secondary_level", "SecondaryBatteryLevel")
                .and_then(|x| x.as_i64())
                .filter(|&v| (0..=100).contains(&v))
            {
                reading.secondary_level = Some(spare as i32);
            }
            // `Instant - Duration` panics before boot + age; fall back to `now` (the Unix
            // sample time below stays authoritative for expiry either way).
            reading.sampled_at = now
                .checked_sub(Duration::from_secs(age_secs))
                .unwrap_or(now);
            reading.sampled_unix = Some(sampled);
            reading.connected = value
                .get("connected")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            reading.stale = value.get("stale").and_then(|v| v.as_bool()).unwrap_or(true);
            self.cache.insert(physical_key(&reading.id), reading);
        }
    }

    #[cfg(test)]
    pub(crate) fn save(&self, now: Instant) {
        self.save_at(now, wall_clock_secs());
    }

    pub(crate) fn save_at(&self, now: Instant, wall_now: u64) {
        let Some(path) = &self.cache_path else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut root = serde_json::Map::new();
        for (key, r) in &self.cache {
            let sampled = r
                .sampled_unix
                .unwrap_or_else(|| wall_now.saturating_sub(r.age_secs(now, wall_now)));
            // Both spellings are written: snake_case for this port's existing
            // readers, PascalCase for `WirelessDeviceReading` deserialization.
            root.insert(
                key.clone(),
                serde_json::json!({
                    "id": r.id,
                    "name": r.name,
                    "level": r.level,
                    "charging": r.charging,
                    "source": source_to_id(r.source),
                    "connected": r.connected,
                    "stale": r.stale,
                    "secondary_level": r.secondary_level,
                    "Id": r.id,
                    "Name": r.name,
                    "BatteryLevel": r.level,
                    "IsCharging": r.charging,
                    "Source": source_to_id(r.source),
                    "SampledAt": unix_secs_to_rfc3339(sampled),
                    "LevelOverrideText": r.level_override,
                    "SecondaryBatteryLevel": r.secondary_level,
                }),
            );
        }
        let json = serde_json::to_string(&serde_json::Value::Object(root)).unwrap_or_default();
        // `File.WriteAllText(..., Encoding.UTF8)` emits a UTF-8 BOM.
        let with_bom = format!("\u{feff}{json}");
        // The aggregator is rebuilt on every poll, so the comparison state is
        // process-wide. Rewriting identical content every 30 s was pure churn;
        // an unchanged document is skipped, a changed reading or a missing
        // file still writes.
        if std::fs::metadata(path).is_ok() && cache_write_is_unchanged(path, &with_bom) {
            return;
        }
        // Write to a sibling temporary file then rename: readers never observe a
        // half-written JSON document when the dock restarts mid-save.
        let temp = path.with_extension("json.tmp");
        if std::fs::write(&temp, with_bom.as_bytes()).is_err() {
            let _ = std::fs::remove_file(&temp);
            return;
        }
        if std::fs::rename(&temp, path).is_err() {
            let _ = std::fs::remove_file(&temp);
            return;
        }
        remember_cache_write(path, with_bom);
    }

    /// Merges fresh readings with the cache: outlier protection, stale retention (30 min),
    /// alias/ignore settings and disk persistence.
    pub fn merge(&mut self, fresh: Vec<BatteryReading>) -> Vec<BatteryReading> {
        self.merge_at(fresh, Instant::now(), wall_clock_secs())
    }

    pub(crate) fn merge_at(
        &mut self,
        fresh: Vec<BatteryReading>,
        now: Instant,
        wall_now: u64,
    ) -> Vec<BatteryReading> {
        self.ensure_loaded_at(now, wall_now);
        let policy = ProbePolicy::from(&self.settings);
        let settings = self.settings.clone();
        // Current ignore / vendor / source policy applies to retained entries too, and
        // every entry expires 30 minutes after its one authoritative sample time.
        let mut expired = Vec::new();
        self.cache.retain(|key, r| {
            if !settings.allows_battery_reading(&policy, r) {
                return false;
            }
            if Duration::from_secs(r.age_secs(now, wall_now)) > STALE_WINDOW {
                expired.push(key.clone());
                return false;
            }
            true
        });
        if !expired.is_empty() {
            let mut tombstones = lock_tombstones();
            for key in expired {
                if tombstones.len() < 256 {
                    tombstones.insert(key);
                }
            }
        }
        let fresh: Vec<BatteryReading> = fresh
            .into_iter()
            .filter(|r| settings.allows_battery_reading(&policy, r))
            .map(|mut r| {
                if r.sampled_unix.is_none() {
                    r.sampled_unix = Some(
                        wall_now
                            .saturating_sub(now.saturating_duration_since(r.sampled_at).as_secs()),
                    );
                }
                r
            })
            .collect();
        let mut active = HashSet::new();
        for mut r in deduplicate(fresh) {
            let key = physical_key(&r.id);
            if Duration::from_secs(r.age_secs(now, wall_now)) > STALE_WINDOW {
                continue;
            }
            if !r.is_live() {
                if r.has_live_spare() {
                    // Live base station with the headset switched off: keep the fresh spare
                    // battery reading active without fabricating a primary headset level.
                    lock_tombstones().remove(&key);
                    self.guard.pending.remove(&key);
                    r.connected = false;
                    r.charging = false;
                    r.stale = false;
                    r.level = -1;
                    active.insert(key.clone());
                    self.cache.insert(key, r);
                    continue;
                }
                // Last-known provenance (registry snapshot, unverified link): it may
                // seed an entry once, but never overwrites or renews a retained one and
                // never resurrects an expired one.
                if self.cache.contains_key(&key) || lock_tombstones().contains(&key) {
                    continue;
                }
                r.stale = true;
                r.connected = false;
                r.charging = false;
                self.guard.pending.remove(&key);
                self.cache.insert(key, r);
                continue;
            }
            lock_tombstones().remove(&key);
            // Large-drop guard: only for coarse / stack-cached sources, only against a
            // recent live sample of the same source. Verified live GATT / vendor HID drops
            // and post-disconnect or battery-swap transitions are taken as-is.
            if r.source.is_uncertain() && r.level >= 0 {
                let reference = self.cache.get(&key).filter(|p| {
                    p.is_live()
                        && p.source == r.source
                        && p.level >= 0
                        && p.age_secs(now, wall_now) <= DROP_GUARD_REFERENCE_SECS
                });
                if let Some(prev) = reference {
                    if self.guard.check(&key, prev.level, r.level).1 {
                        // Held: the previous sample (and its original sample time) stays.
                        active.insert(key);
                        continue;
                    }
                } else {
                    self.guard.pending.remove(&key);
                }
            } else {
                self.guard.pending.remove(&key);
            }
            active.insert(key.clone());
            self.cache.insert(key, r);
        }
        self.cache
            .retain(|key, r| r.source != BatterySource::XInput || active.contains(key));
        self.guard.pending.retain(|key, _| active.contains(key));
        let mut output = Vec::new();
        for (key, r) in &mut self.cache {
            if !active.contains(key) {
                r.stale = true;
                r.connected = false;
                r.charging = false;
            }
            let mut row = r.clone();
            row.name = self.settings.display_name(r);
            output.push(row);
        }
        // Deterministic source-priority ordering: freshest, charging devices
        // from the most trustworthy transports first.
        output.sort_by(|a, b| {
            a.stale
                .cmp(&b.stale)
                .then_with(|| b.charging.cmp(&a.charging))
                .then_with(|| a.source.priority().cmp(&b.source.priority()))
                .then_with(|| a.level.cmp(&b.level))
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
                .then_with(|| a.id.cmp(&b.id))
        });
        self.save_at(now, wall_now);
        output
    }
}
